//! Spotify Web API integration for Nock (OAuth 2.0 PKCE + Unified Library API).
//! Complies with the Spotify OpenAPI 3.0 specification:
//! - Authorization: OAuth 2.0 with PKCE (redirect: http://127.0.0.1:8888/callback).
//! - Minimum Scopes: user-library-read, user-library-modify, user-read-currently-playing, user-read-playback-state.
//! - Unified Library: /v1/me/library (PUT/DELETE) and /v1/me/library/contains (GET) with uris=spotify:track:{id}.
//! - Error & Status: Handles 200, 204, 401 (token refresh), 429 (rate limits with backoff).

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CREATE_NO_WINDOW: u32 = 0x08000000;
pub const CLIENT_ID: &str = "03345957567d47d4b51f8b5fcabe0c79";

/// Reads an optional `spotify_client_id = ...` from `%APPDATA%\Nock\config.ini`,
/// falling back to the built-in `CLIENT_ID` so each user/developer can isolate quota if desired.
pub fn active_client_id() -> String {
    let cfg_path = crate::store::data_dir().join("config.ini");
    if let Ok(text) = fs::read_to_string(cfg_path) {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim().eq_ignore_ascii_case("spotify_client_id") {
                    let val = v.trim();
                    if !val.is_empty() {
                        return val.to_string();
                    }
                }
            }
        }
    }
    CLIENT_ID.to_string()
}
pub const REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchTrack {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub album: String,
    pub album_uri: String,
    pub duration_s: u32,
    pub uri: String,
    pub liked: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SpotifyPlaylist {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub track_count: u32,
    pub uri: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpotifyDevice {
    pub id: String,
    pub is_active: bool,
    pub name: String,
    pub device_type: String,
    pub volume_percent: u32,
    pub supports_volume: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SpotifyAuthStatus {
    #[default]
    Disconnected,
    Authorizing,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SearchFilter {
    #[default]
    All,
    Tracks,
    Albums,
    Artists,
    Playlists,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchAlbum {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub year: String,
    pub uri: String,
    pub track_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchArtist {
    pub id: String,
    pub name: String,
    pub uri: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DetailViewKind {
    Album {
        id: String,
        name: String,
        artist: String,
        year: String,
        uri: String,
        tracks: Vec<SearchTrack>,
    },
    Artist {
        id: String,
        name: String,
        uri: String,
        top_tracks: Vec<SearchTrack>,
        albums: Vec<SearchAlbum>,
    },
    Playlist {
        id: String,
        name: String,
        owner: String,
        uri: String,
        is_liked: bool,
        tracks: Vec<SearchTrack>,
    },
}

#[derive(Default, Clone, Debug)]
pub struct SpotifyState {
    pub auth_status: SpotifyAuthStatus,
    pub authenticated: bool,
    pub liked: bool,
    pub shuffle: bool,
    pub track_id: Option<String>,
    pub track_title: String,
    pub track_artist: String,
    pub album_name: String,
    pub album_art_url: Option<String>,
    pub art_bytes: Option<Arc<Vec<u8>>>,
    pub is_playing: bool,
    pub is_remote: bool,
    pub active_device_name: String,
    pub active_device_type: String,
    pub active_device_id: String,
    pub duration_s: u32,
    pub progress_s: u32,
    pub busy: bool,
    pub search_query: String,
    pub search_filter: SearchFilter,
    pub search_results: Vec<SearchTrack>,
    pub search_albums: Vec<SearchAlbum>,
    pub search_artists: Vec<SearchArtist>,
    pub search_playlists: Vec<SpotifyPlaylist>,
    pub search_loading: bool,
    pub detail_view: Option<DetailViewKind>,
    pub detail_loading: bool,
    pub current_album_id: Option<String>,
    pub current_artist_id: Option<String>,
    pub playlists: Vec<SpotifyPlaylist>,
    pub playlists_loading: bool,
    pub playlists_fetched: bool,
    pub queue_current: Option<SearchTrack>,
    pub queue: Vec<SearchTrack>,
    pub queue_loading: bool,
    pub queue_fetched: bool,
    pub devices: Vec<SpotifyDevice>,
    pub devices_loading: bool,
    pub devices_fetched: bool,
}

#[allow(dead_code)]
pub enum SpotifyCmd {
    ToggleLike(bool),
    ToggleShuffle,
    StartAuth,
    StartAuthWithVerifier(String),
    CheckTrack { title: String, artist: String },
    Search(String),
    PlayTrack { uri: String, context_uri: Option<String> },
    PlayContext(String),
    PlayLikedSongs,
    FetchPlaylists,
    FetchQueue,
    FetchDevices,
    TransferPlayback(String),
    QueueTrack(String),
    ToggleTrackLike { id: String, liked: bool },
    FetchPlayback,
    Play,
    Pause,
    Next,
    Prev,
    Seek(u32),
    FetchAlbum(String),
    FetchArtist(String),
    FetchPlaylist { id: String, name: String, owner: String, uri: String },
    FetchLikedSongs,
}

pub struct SpotifyHandle {
    pub state: Arc<Mutex<SpotifyState>>,
    pub tx: Sender<SpotifyCmd>,
}

fn tokens_path() -> PathBuf {
    crate::store::data_dir().join("spotify.tokens")
}

#[derive(Default, Clone)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_at: u64,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_tokens() -> Option<Tokens> {
    let s = fs::read_to_string(tokens_path()).ok()?;
    let lines: Vec<&str> = s.lines().collect();
    let expected_cid = active_client_id();
    let saved_cid = lines.get(3).map(|l| l.trim()).unwrap_or("");
    if saved_cid != expected_cid {
        return None;
    }
    if lines.len() >= 3 && !lines[0].trim().is_empty() {
        Some(Tokens {
            access_token: lines[0].trim().to_string(),
            refresh_token: lines[1].trim().to_string(),
            expires_at: lines[2].trim().parse().unwrap_or(0),
        })
    } else {
        None
    }
}

fn save_tokens(t: &Tokens) {
    let content = format!(
        "{}\n{}\n{}\n{}\n",
        t.access_token,
        t.refresh_token,
        t.expires_at,
        active_client_id()
    );
    let _ = fs::write(tokens_path(), content);
}

// ------------------------------------------------------------- curl helper + circuit breaker

static RATE_LIMIT_UNTIL: AtomicU64 = AtomicU64::new(0);

fn is_rate_limited() -> bool {
    let until = RATE_LIMIT_UNTIL.load(Ordering::Relaxed);
    until > now_secs()
}

fn set_rate_limited(retry_after_s: u64) {
    let wait = retry_after_s.clamp(2, 120);
    RATE_LIMIT_UNTIL.store(now_secs() + wait, Ordering::Relaxed);
}

fn parse_retry_after(headers: &str) -> u64 {
    for line in headers.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("retry-after:") {
            if let Ok(secs) = rest.trim().parse::<u64>() {
                return secs;
            }
        }
    }
    15
}

struct ApiResponse {
    status: u16,
    body: String,
}

fn run_curl_api(args: &[&str]) -> Option<ApiResponse> {
    if is_rate_limited() {
        let rem = RATE_LIMIT_UNTIL.load(Ordering::Relaxed).saturating_sub(now_secs());
        log_like_diag(&format!("circuit_breaker active: {rem}s remaining"));
        return None;
    }
    let mut cmd = Command::new("curl.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.arg("-s").arg("-i").arg("-k").arg("-w").arg("\n%{http_code}");
    for a in args {
        cmd.arg(a);
    }
    let out = cmd.output().ok()?;
    if out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(last_newline) = text.rfind('\n') {
            let raw = &text[..last_newline];
            let code_str = text[last_newline + 1..].trim();
            let status = code_str.parse::<u16>().unwrap_or(0);

            let (headers, body) = if let Some(sep) = raw.find("\r\n\r\n") {
                (&raw[..sep], &raw[sep + 4..])
            } else if let Some(sep) = raw.find("\n\n") {
                (&raw[..sep], &raw[sep + 2..])
            } else {
                ("", raw)
            };

            if status == 429 {
                let ra = parse_retry_after(headers);
                log_like_diag(&format!("HTTP 429 received! Retry-After={ra}s body='{}'", body.trim()));
                set_rate_limited(ra);
            }

            return Some(ApiResponse {
                status,
                body: body.to_string(),
            });
        }
    }
    None
}

// Extract track id and track name from Spotify currently-playing JSON
fn extract_currently_playing_track(json: &str) -> Option<(String, String)> {
    let item_idx = json.find("\"item\"")?;
    let item_sub = &json[item_idx..];

    // Find "uri" : "spotify:track:<id>"
    let uri_pat = "spotify:track:";
    let uri_idx = item_sub.find(uri_pat)?;
    let uri_rest = &item_sub[uri_idx + uri_pat.len()..];
    let track_id: String = uri_rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    if track_id.is_empty() {
        return None;
    }

    let name = extract_json_str(item_sub, "name").unwrap_or_default();
    Some((track_id, name))
}

// Search fallback: find track item where name matches title_hint
fn extract_search_track_match(json: &str, title_hint: &str) -> Option<String> {
    let title_clean = title_hint.to_lowercase();
    let pat = "spotify:track:";
    let mut search_from = 0;
    while let Some(idx) = json[search_from..].find(pat) {
        let abs_idx = search_from + idx + pat.len();
        let track_id: String = json[abs_idx..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        // Look backwards/forwards for "name"
        let window_start = abs_idx.saturating_sub(400);
        let window_end = (abs_idx + 400).min(json.len());
        let window = &json[window_start..window_end];
        if let Some(name) = extract_json_str(window, "name") {
            let n_low = name.to_lowercase();
            if n_low.contains(&title_clean) || title_clean.contains(&n_low) {
                return Some(track_id);
            }
        }
        search_from = abs_idx;
    }
    None
}

fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let idx = json.find(&pat)?;
    let rest = &json[idx + pat.len()..];
    let col = rest.find(':')?;
    let rest = rest[col + 1..].trim_start();
    if rest.starts_with('"') {
        let after = &rest[1..];
        let mut out = String::new();
        let mut escaped = false;
        for c in after.chars() {
            if escaped {
                out.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                return Some(out);
            } else {
                out.push(c);
            }
        }
    }
    None
}

fn extract_json_bool(json: &str, key: &str) -> bool {
    let pat = format!("\"{}\"", key);
    if let Some(idx) = json.find(&pat) {
        let rest = &json[idx + pat.len()..];
        if let Some(col) = rest.find(':') {
            let val = rest[col + 1..].trim_start();
            return val.starts_with("true");
        }
    }
    false
}

fn extract_first_device_id(json: &str) -> Option<String> {
    let dev_idx = json.find("\"devices\"")?;
    let sub = &json[dev_idx..];
    let pat = "\"id\"";
    let id_idx = sub.find(pat)?;
    let rest = &sub[id_idx + pat.len()..];
    let col = rest.find(':')?;
    let rest = rest[col + 1..].trim_start();
    if rest.starts_with('"') {
        let after = &rest[1..];
        let end = after.find('"')?;
        let id = after[..end].to_string();
        if !id.is_empty() {
            return Some(id);
        }
    }
    None
}

fn extract_json_num(json: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{}\"", key);
    let idx = json.find(&pat)?;
    let rest = &json[idx + pat.len()..];
    let col = rest.find(':')?;
    let rest = rest[col + 1..].trim_start();
    let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num_str.parse().ok()
}

// ------------------------------------------------------------- PKCE crypto

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let k: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, b) in chunk.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, val) in h.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&val.to_be_bytes());
    }
    out
}

fn base64url(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        let b1 = if i + 1 < bytes.len() { bytes[i + 1] } else { 0 };
        let b2 = if i + 2 < bytes.len() { bytes[i + 2] } else { 0 };
        s.push(TABLE[(b0 >> 2) as usize] as char);
        s.push(TABLE[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < bytes.len() {
            s.push(TABLE[(((b1 & 15) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < bytes.len() {
            s.push(TABLE[(b2 & 63) as usize] as char);
        }
        i += 3;
    }
    s
}

fn generate_verifier() -> String {
    let now = now_secs();
    let pseudo = format!("{}-{}-nock-spotify-pkce-verifier-seed-key", now, std::process::id());
    let hash = sha256(pseudo.as_bytes());
    base64url(&hash)
}

// ------------------------------------------------------------- Token Management

fn force_refresh_token(tokens: &mut Option<Tokens>) -> Option<String> {
    let t = tokens.as_mut()?;
    if t.refresh_token.is_empty() {
        return None;
    }
    let body = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        t.refresh_token, active_client_id()
    );
    if let Some(resp) = run_curl_api(&[
        "-X", "POST", "https://accounts.spotify.com/api/token",
        "-H", "Content-Type: application/x-www-form-urlencoded",
        "-d", &body,
    ]) {
        if resp.status == 200 {
            if let Some(acc) = extract_json_str(&resp.body, "access_token") {
                t.access_token = acc;
                let exp = extract_json_num(&resp.body, "expires_in").unwrap_or(3600);
                t.expires_at = now_secs() + exp;
                if let Some(ref_tok) = extract_json_str(&resp.body, "refresh_token") {
                    t.refresh_token = ref_tok;
                }
                save_tokens(t);
                return Some(t.access_token.clone());
            }
        }
    }
    None
}

fn ensure_token(tokens: &mut Option<Tokens>) -> Option<String> {
    if tokens.is_none() {
        *tokens = load_tokens();
    }
    let t = tokens.as_mut()?;
    let now = now_secs();
    if now + 60 >= t.expires_at && !t.refresh_token.is_empty() {
        return force_refresh_token(tokens);
    }
    Some(t.access_token.clone())
}

// ------------------------------------------------------------- Track & Library Query

fn check_permissions(tok: &str) -> bool {
    let auth_hdr = format!("Authorization: Bearer {}", tok);
    if let Some(resp) = run_curl_api(&[
        "-X", "PUT",
        "https://api.spotify.com/v1/me/player/play",
        "-H", &auth_hdr,
        "-H", "Content-Type: application/json",
        "-d", "{}",
    ]) {
        if resp.status == 401 && resp.body.contains("Permissions missing") {
            return false;
        }
        return true;
    }
    false
}

fn parse_bool_array(body: &str) -> Vec<bool> {
    let trimmed = body.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty() {
        return Vec::new();
    }
    trimmed
        .split(',')
        .map(|val| val.trim().eq_ignore_ascii_case("true"))
        .collect()
}

/// Check whether track IDs are saved in the user's library.
/// Tries the unified `/v1/me/library/contains` endpoint first, then falls back to `/v1/me/tracks/contains`.
fn check_tracks_liked(tok: &str, ids: &[&str]) -> Option<Vec<bool>> {
    if ids.is_empty() {
        return Some(Vec::new());
    }
    let auth_hdr = format!("Authorization: Bearer {}", tok);
    let uris_param = ids.iter().map(|id| format!("spotify:track:{}", id)).collect::<Vec<_>>().join(",");
    let lib_url = format!("https://api.spotify.com/v1/me/library/contains?uris={}", uris_param);
    if let Some(resp) = run_curl_api(&[&lib_url, "-H", &auth_hdr]) {
        if resp.status == 200 {
            let parsed = parse_bool_array(&resp.body);
            if !parsed.is_empty() {
                return Some(parsed);
            }
        } else if resp.status == 429 {
            return None;
        }
    }
    let ids_param = ids.join(",");
    let trk_url = format!("https://api.spotify.com/v1/me/tracks/contains?ids={}", ids_param);
    if let Some(resp) = run_curl_api(&[&trk_url, "-H", &auth_hdr]) {
        if resp.status == 200 {
            let parsed = parse_bool_array(&resp.body);
            if !parsed.is_empty() {
                return Some(parsed);
            }
        }
    }
    None
}

fn log_like_diag(msg: &str) {
    let p = crate::store::data_dir().join("like_diag.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        use std::io::Write;
        let _ = writeln!(f, "[{}] {}", now_secs(), msg);
    }
}

/// Save or remove a track in the user's library with 401 refresh and endpoint fallbacks.
fn set_track_liked(tokens: &mut Option<Tokens>, tok: &mut String, track_id: &str, liked: bool) -> bool {
    let method = if liked { "PUT" } else { "DELETE" };
    let uri = format!("spotify:track:{}", track_id);
    let lib_url = format!("https://api.spotify.com/v1/me/library?uris={}", uri);
    let json_body = format!("{{\"uris\":[\"{}\"]}}", uri);
    let trk_url = format!("https://api.spotify.com/v1/me/tracks?ids={}", track_id);

    let mut run_with_refresh = |args: &[&str]| -> Option<ApiResponse> {
        let auth_hdr = format!("Authorization: Bearer {}", tok);
        let mut full_args = Vec::with_capacity(args.len() + 2);
        full_args.extend_from_slice(args);
        full_args.push("-H");
        full_args.push(&auth_hdr);
        let resp = run_curl_api(&full_args);
        if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
            if let Some(new_tok) = force_refresh_token(tokens) {
                *tok = new_tok;
                let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                let mut retry_args = Vec::with_capacity(args.len() + 2);
                retry_args.extend_from_slice(args);
                retry_args.push("-H");
                retry_args.push(&auth_hdr2);
                return run_curl_api(&retry_args);
            }
        }
        resp
    };

    // 1. Unified /v1/me/library?uris=... (with 429 backoff retry)
    match run_with_refresh(&["-X", method, &lib_url, "-H", "Content-Length: 0"]) {
        Some(r) if (200..=299).contains(&r.status) => {
            log_like_diag(&format!("track={track_id} liked={liked} step1(/library?uris) -> HTTP {}", r.status));
            return true;
        }
        Some(r) if r.status == 429 => {
            log_like_diag(&format!("track={track_id} liked={liked} step1(/library?uris) -> HTTP 429, retrying after 1.5s"));
            std::thread::sleep(Duration::from_millis(1500));
            if let Some(r2) = run_with_refresh(&["-X", method, &lib_url, "-H", "Content-Length: 0"]) {
                if (200..=299).contains(&r2.status) {
                    log_like_diag(&format!("track={track_id} liked={liked} step1-retry -> HTTP {}", r2.status));
                    return true;
                }
                log_like_diag(&format!("track={track_id} liked={liked} step1-retry -> HTTP {} body='{}'", r2.status, r2.body.trim()));
            }
            return false;
        }
        Some(r) if r.status == 403 => {
            log_like_diag(&format!("track={track_id} liked={liked} step1(/library?uris) -> HTTP 403 body='{}'", r.body.trim()));
            return false;
        }
        Some(r) => log_like_diag(&format!("track={track_id} liked={liked} step1(/library?uris) -> HTTP {} body='{}'", r.status, r.body.trim())),
        None => log_like_diag(&format!("track={track_id} liked={liked} step1(/library?uris) -> None")),
    }
    // 2. Unified /v1/me/library with JSON body (only if step1 got 400/404/405)
    match run_with_refresh(&["-X", method, "https://api.spotify.com/v1/me/library", "-H", "Content-Type: application/json", "-d", &json_body]) {
        Some(r) if (200..=299).contains(&r.status) => {
            log_like_diag(&format!("track={track_id} liked={liked} step2(/library json) -> HTTP {}", r.status));
            return true;
        }
        Some(r) => log_like_diag(&format!("track={track_id} liked={liked} step2(/library json) -> HTTP {} body='{}'", r.status, r.body.trim())),
        None => log_like_diag(&format!("track={track_id} liked={liked} step2(/library json) -> None")),
    }
    false
}

fn query_track_and_like(tok: &str, title_hint: &str, artist_hint: &str) -> (Option<String>, bool, bool) {
    let auth_hdr = format!("Authorization: Bearer {}", tok);
    let mut track_id = None;
    let mut shuffle = false;
    let title_clean = title_hint.trim().to_lowercase();

    // 1. Single call to /v1/me/player (returns both active track AND shuffle_state)
    if let Some(resp) = run_curl_api(&["https://api.spotify.com/v1/me/player", "-H", &auth_hdr]) {
        if resp.status == 200 {
            shuffle = resp.body.contains("\"shuffle_state\": true") || resp.body.contains("\"shuffle_state\":true");
            if let Some((id, name)) = extract_currently_playing_track(&resp.body) {
                let name_clean = name.trim().to_lowercase();
                if title_clean.is_empty() || name_clean.contains(&title_clean) || title_clean.contains(&name_clean) {
                    track_id = Some(id);
                }
            }
        }
    }

    // 2. Fallback: Search endpoint if player is paused (204) or SMTC track differs
    if track_id.is_none() && !title_clean.is_empty() && !is_rate_limited() {
        let query = format!("{} {}", title_hint, artist_hint);
        let enc_query = query.replace(' ', "%20");
        let search_url = format!("https://api.spotify.com/v1/search?q={}&type=track&limit=5", enc_query);
        if let Some(resp) = run_curl_api(&[&search_url, "-H", &auth_hdr]) {
            if resp.status == 200 {
                track_id = extract_search_track_match(&resp.body, title_hint);
            }
        }
    }

    // 3. Check if track is saved in user's library
    let is_liked = if let Some(ref id) = track_id {
        if is_rate_limited() {
            false
        } else {
            check_tracks_liked(tok, &[id.as_str()])
                .and_then(|v| v.first().copied())
                .unwrap_or(false)
        }
    } else {
        false
    };

    (track_id, is_liked, shuffle)
}

#[derive(Clone, Debug, Default)]
pub struct PlayerState {
    pub is_playing: bool,
    pub shuffle_state: bool,
    pub progress_s: u32,
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub track_id: String,
    pub track_title: String,
    pub track_artist: String,
    pub artist_id: String,
    pub album_id: String,
    pub album_name: String,
    pub album_art_url: Option<String>,
    pub duration_s: u32,
}

pub fn parse_player_state(json: &str) -> Option<PlayerState> {
    if json.trim().is_empty() {
        return None;
    }

    let is_playing = extract_json_bool(json, "is_playing");
    let shuffle_state = extract_json_bool(json, "shuffle_state");

    let progress_s = if let Some(prog_idx) = json.find("\"progress_ms\"") {
        let sub = &json[prog_idx + 13..];
        let after_col = sub.find(':').map(|c| &sub[c + 1..]).unwrap_or(sub);
        let digits: String = after_col.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().map(|ms| ms / 1000).unwrap_or(0)
    } else {
        0
    };

    let (device_id, device_name, device_type) = if let Some(dev_idx) = json.find("\"device\"") {
        let dev_sub = &json[dev_idx..];
        let end = dev_sub.find('}').map(|e| e + 1).unwrap_or(dev_sub.len());
        let chunk = &dev_sub[..end];
        let id = extract_json_str(chunk, "id").unwrap_or_default();
        let name = extract_json_str(chunk, "name").unwrap_or_default();
        let dtype = extract_json_str(chunk, "type").unwrap_or_else(|| "Device".into());
        (id, name, dtype)
    } else {
        (String::new(), String::new(), String::new())
    };

    let item_idx = json.find("\"item\"")?;
    let item_sub = &json[item_idx..];

    let uri_pat = "spotify:track:";
    let track_id = if let Some(uri_idx) = item_sub.find(uri_pat) {
        let uri_rest = &item_sub[uri_idx + uri_pat.len()..];
        uri_rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect()
    } else if let Some(id_idx) = item_sub.find("\"id\"") {
        extract_json_str(&item_sub[id_idx..], "id").unwrap_or_default()
    } else {
        String::new()
    };

    if track_id.is_empty() {
        return None;
    }

    let track_title = extract_json_str(item_sub, "name").unwrap_or_default();

    let duration_s = if let Some(dur_idx) = item_sub.find("\"duration_ms\"") {
        let dur_sub = &item_sub[dur_idx + 13..];
        let after_col = dur_sub.find(':').map(|c| &dur_sub[c + 1..]).unwrap_or(dur_sub);
        let digits: String = after_col.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().map(|ms| ms / 1000).unwrap_or(0)
    } else {
        0
    };

    let (artist_id, track_artist) = if let Some(art_idx) = item_sub.find("\"artists\"") {
        let art_sub = &item_sub[art_idx..];
        let aname = extract_json_str(art_sub, "name").unwrap_or_default();
        let aid = if let Some(u_idx) = art_sub.find("\"uri\":\"spotify:artist:") {
            let rest = &art_sub[u_idx + 22..];
            rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect()
        } else {
            extract_json_str(art_sub, "id").unwrap_or_default()
        };
        (aid, aname)
    } else {
        (String::new(), String::new())
    };

    let (album_id, album_name, album_art_url) = if let Some(alb_idx) = item_sub.find("\"album\"") {
        let alb_sub = &item_sub[alb_idx..];
        let aname = extract_json_str(alb_sub, "name").unwrap_or_default();
        let aid = if let Some(u_idx) = alb_sub.find("\"uri\":\"spotify:album:") {
            let rest = &alb_sub[u_idx + 21..];
            rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect()
        } else {
            extract_json_str(alb_sub, "id").unwrap_or_default()
        };
        let aurl = if let Some(img_idx) = alb_sub.find("\"images\"") {
            let img_sub = &alb_sub[img_idx..];
            let pat = "\"url\":";
            if let Some(u_pos) = img_sub.find(pat) {
                let rest = img_sub[u_pos + pat.len()..].trim_start();
                if rest.starts_with('"') {
                    let after = &rest[1..];
                    if let Some(end_q) = after.find('"') {
                        Some(after[..end_q].to_string())
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        (aid, aname, aurl)
    } else {
        (String::new(), String::new(), None)
    };

    Some(PlayerState {
        is_playing,
        shuffle_state,
        progress_s,
        device_id,
        device_name,
        device_type,
        track_id,
        track_title,
        track_artist,
        artist_id,
        album_id,
        album_name,
        album_art_url,
        duration_s,
    })
}

fn fetch_image_bytes(url: &str) -> Option<Vec<u8>> {
    let mut cmd = Command::new("curl.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.arg("-s").arg("-k").arg(url);
    let out = cmd.output().ok()?;
    if out.status.success() && !out.stdout.is_empty() {
        Some(out.stdout)
    } else {
        None
    }
}

fn fetch_and_update_playback(tok: &str, state: &Arc<Mutex<SpotifyState>>) -> bool {
    let auth_hdr = format!("Authorization: Bearer {}", tok);
    let Some(resp) = run_curl_api(&["https://api.spotify.com/v1/me/player", "-H", &auth_hdr]) else {
        return false;
    };

    if resp.status == 200 {
        if let Some(ps) = parse_player_state(&resp.body) {
            let is_remote = ps.device_type.to_lowercase() != "computer" || !ps.device_name.is_empty();
            let (prev_track_id, prev_liked, need_art_download, art_url) = if let Ok(st) = state.lock() {
                let need = st.album_art_url != ps.album_art_url;
                (st.track_id.clone(), st.liked, need, ps.album_art_url.clone())
            } else {
                (None, false, false, None)
            };

            let is_liked = if prev_track_id.as_deref() == Some(ps.track_id.as_str()) {
                prev_liked
            } else {
                check_tracks_liked(&tok, &[ps.track_id.as_str()])
                    .and_then(|v| v.first().copied())
                    .unwrap_or(false)
            };

            let new_art = if need_art_download {
                if let Some(ref url) = art_url {
                    fetch_image_bytes(url).map(Arc::new)
                } else {
                    None
                }
            } else {
                state.lock().ok().and_then(|st| st.art_bytes.clone())
            };

            if let Ok(mut st) = state.lock() {
                st.is_playing = ps.is_playing;
                st.shuffle = ps.shuffle_state;
                st.progress_s = ps.progress_s;
                st.duration_s = ps.duration_s;
                st.track_id = Some(ps.track_id);
                st.track_title = ps.track_title;
                st.track_artist = ps.track_artist;
                st.current_album_id = if !ps.album_id.is_empty() { Some(ps.album_id) } else { None };
                st.current_artist_id = if !ps.artist_id.is_empty() { Some(ps.artist_id) } else { None };
                st.album_name = ps.album_name;
                st.album_art_url = ps.album_art_url;
                st.active_device_id = ps.device_id;
                st.active_device_name = ps.device_name;
                st.active_device_type = ps.device_type;
                st.is_remote = is_remote;
                st.liked = is_liked;
                if need_art_download {
                    st.art_bytes = new_art;
                }
            }
            return true;
        }
    } else if resp.status == 204 {
        if let Ok(mut st) = state.lock() {
            st.is_playing = false;
        }
    }
    false
}

// ------------------------------------------------------------- Worker Thread

pub fn start(hwnd: isize) -> SpotifyHandle {
    let state = Arc::new(Mutex::new(SpotifyState::default()));
    let (tx, rx) = channel();

    if let Some(t) = load_tokens() {
        if !t.access_token.is_empty() {
            if let Ok(mut st) = state.lock() {
                st.authenticated = true;
                st.auth_status = SpotifyAuthStatus::Ready;
            }
        }
    }

    let st_clone = state.clone();
    std::thread::Builder::new()
        .name("spotify".into())
        .spawn(move || run_worker(hwnd, st_clone, rx))
        .ok();

    SpotifyHandle { state, tx }
}

fn notify_ui(hwnd: isize) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut _)),
            crate::media::WM_MEDIA,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

fn run_worker(hwnd: isize, state: Arc<Mutex<SpotifyState>>, rx: Receiver<SpotifyCmd>) {
    let mut tokens = load_tokens();
    let auth_in_progress = Arc::new(AtomicBool::new(false));

    // Initial check on launch
    if let Some(tok) = ensure_token(&mut tokens) {
        if let Ok(mut st) = state.lock() {
            st.auth_status = SpotifyAuthStatus::Ready;
            st.authenticated = true;
        }
        let _ = fetch_and_update_playback(&tok, &state);
        notify_ui(hwnd);
    } else {
        if let Ok(mut st) = state.lock() {
            st.auth_status = SpotifyAuthStatus::Disconnected;
            st.authenticated = false;
        }
        notify_ui(hwnd);
    }

    let mut last_poll = Instant::now();
    let mut track_cache: HashMap<(String, String), (String, bool)> = HashMap::new();
    let mut pending_cmd: Option<SpotifyCmd> = None;
    loop {
        let poll_dur = if let Ok(st) = state.lock() {
            if st.is_remote && st.is_playing {
                Duration::from_millis(8000)
            } else if st.is_remote {
                Duration::from_secs(15)
            } else {
                Duration::from_secs(60)
            }
        } else {
            Duration::from_secs(60)
        };

        let cmd = if let Some(c) = pending_cmd.take() {
            Some(c)
        } else {
            match rx.recv_timeout(poll_dur) {
                Ok(c) => Some(c),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let is_rem = state.lock().map(|s| s.authenticated && s.is_remote).unwrap_or(false);
                    if is_rem && !is_rate_limited() && last_poll.elapsed() >= Duration::from_millis(7500) {
                        last_poll = Instant::now();
                        Some(SpotifyCmd::FetchPlayback)
                    } else {
                        None
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        };

        let Some(cmd) = cmd else { continue };
        match cmd {
            SpotifyCmd::StartAuthWithVerifier(verifier) => {
                if auth_in_progress.load(Ordering::SeqCst) {
                    continue;
                }
                auth_in_progress.store(true, Ordering::SeqCst);
                if let Ok(mut st) = state.lock() {
                    st.auth_status = SpotifyAuthStatus::Authorizing;
                }
                notify_ui(hwnd);
                let st = state.clone();
                let aip = auth_in_progress.clone();
                std::thread::spawn(move || {
                    do_auth_flow_with_verifier(hwnd, st, verifier);
                    aip.store(false, Ordering::SeqCst);
                });
            }
            SpotifyCmd::StartAuth => {
                if auth_in_progress.load(Ordering::SeqCst) {
                    continue;
                }
                auth_in_progress.store(true, Ordering::SeqCst);
                if let Ok(mut st) = state.lock() {
                    st.auth_status = SpotifyAuthStatus::Authorizing;
                }
                notify_ui(hwnd);
                let st = state.clone();
                let aip = auth_in_progress.clone();
                std::thread::spawn(move || {
                    do_auth_flow(hwnd, st);
                    aip.store(false, Ordering::SeqCst);
                });
            }
            SpotifyCmd::ToggleLike(target_liked) => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if !auth_in_progress.load(Ordering::SeqCst) {
                        auth_in_progress.store(true, Ordering::SeqCst);
                        let st = state.clone();
                        let aip = auth_in_progress.clone();
                        std::thread::spawn(move || {
                            do_auth_flow(hwnd, st);
                            aip.store(false, Ordering::SeqCst);
                        });
                    }
                    continue;
                };

                let (mut track_id, title, artist) = {
                    let mut st = state.lock().unwrap();
                    st.busy = true;
                    (st.track_id.clone(), st.track_title.clone(), st.track_artist.clone())
                };

                // If track_id is unknown, resolve it accurately now
                if track_id.is_none() {
                    let (tid, _, _) = query_track_and_like(&tok, &title, &artist);
                    track_id = tid;
                }

                let ok = if let Some(ref id) = track_id {
                    set_track_liked(&mut tokens, &mut tok, id, target_liked)
                } else {
                    log_like_diag(&format!("ToggleLike({target_liked}) -> track_id is None (title='{title}', artist='{artist}')"));
                    false
                };

                let final_liked = if ok { target_liked } else { !target_liked };
                if let Ok(mut st) = state.lock() {
                    if let Some(ref id) = track_id {
                        st.track_id = Some(id.clone());
                        for t in st.search_results.iter_mut() {
                            if &t.id == id {
                                t.liked = final_liked;
                            }
                        }
                        if ok {
                            let key = (title.trim().to_lowercase(), artist.trim().to_lowercase());
                            track_cache.insert(key, (id.clone(), final_liked));
                        }
                    }
                    st.liked = final_liked;
                    st.busy = false;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::CheckTrack { mut title, mut artist } => {
                // Debounce rapid track skips (550ms): if user skips multiple songs quickly, only query the final one.
                let deadline = Instant::now() + Duration::from_millis(550);
                while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(rem) {
                        Ok(SpotifyCmd::CheckTrack { title: nt, artist: na }) => {
                            title = nt;
                            artist = na;
                        }
                        Ok(other) => {
                            pending_cmd = Some(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }

                let key = (title.trim().to_lowercase(), artist.trim().to_lowercase());
                if let Some((cached_id, cached_liked)) = track_cache.get(&key).cloned() {
                    if let Ok(mut st) = state.lock() {
                        st.authenticated = true;
                        st.track_id = Some(cached_id.clone());
                        st.track_title = title;
                        st.track_artist = artist;
                        st.liked = cached_liked;
                    }
                    notify_ui(hwnd);
                    continue;
                }

                if is_rate_limited() {
                    continue;
                }
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let (track_id, is_liked, shuffle) = query_track_and_like(&tok, &title, &artist);
                if let Some(ref tid) = track_id {
                    if track_cache.len() > 200 {
                        track_cache.clear();
                    }
                    track_cache.insert(key, (tid.clone(), is_liked));
                }
                if let Ok(mut st) = state.lock() {
                    st.authenticated = true;
                    st.track_id = track_id.clone();
                    st.track_title = title;
                    st.track_artist = artist;
                    st.liked = is_liked;
                    if let Some(ref tid) = track_id {
                        for t in st.search_results.iter_mut() {
                            if &t.id == tid {
                                t.liked = is_liked;
                            }
                        }
                    }
                    st.shuffle = shuffle;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::ToggleShuffle => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let cur = if let Ok(st) = state.lock() { st.shuffle } else { false };
                let target_shuffle = !cur;
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let url = format!("https://api.spotify.com/v1/me/player/shuffle?state={}", target_shuffle);
                let mut resp = run_curl_api(&[
                    "-X", "PUT",
                    &url,
                    "-H", &auth_hdr,
                    "-H", "Content-Length: 0",
                ]);
                if resp.as_ref().map(|r| r.status == 401 && !r.body.contains("Permissions missing")).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[
                            "-X", "PUT",
                            &url,
                            "-H", &auth_hdr2,
                            "-H", "Content-Length: 0",
                        ]);
                    }
                }
                if resp.as_ref().map(|r| r.status == 200 || r.status == 204).unwrap_or(false) {
                    if let Ok(mut st) = state.lock() {
                        st.shuffle = target_shuffle;
                    }
                    notify_ui(hwnd);
                }
            }
            SpotifyCmd::Search(mut query) => {
                // Debounce rapid keystrokes (450ms) so typing a query only fires 1 search request.
                let deadline = Instant::now() + Duration::from_millis(450);
                while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(rem) {
                        Ok(SpotifyCmd::Search(nq)) => query = nq,
                        Ok(other) => {
                            pending_cmd = Some(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                let trimmed = query.trim().to_string();
                if trimmed.is_empty() {
                    if let Ok(mut st) = state.lock() {
                        st.search_results.clear();
                        st.search_albums.clear();
                        st.search_artists.clear();
                        st.search_playlists.clear();
                        st.search_loading = false;
                        st.search_query.clear();
                    }
                    notify_ui(hwnd);
                    continue;
                }
                if let Ok(mut st) = state.lock() {
                    st.search_query = trimmed.clone();
                    st.search_loading = true;
                }
                notify_ui(hwnd);

                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.search_loading = false;
                    }
                    notify_ui(hwnd);
                    continue;
                };

                let enc_q = trimmed.replace(' ', "%20");
                let url = format!("https://api.spotify.com/v1/search?q={}&type=track,album,artist,playlist&limit=8", enc_q);
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[&url, "-H", &auth_hdr]);
                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[&url, "-H", &auth_hdr2]);
                    }
                }
                let (mut results, albums, artists, playlists) = if let Some(r) = resp {
                    if r.status == 200 {
                        (
                            parse_search_tracks(&r.body),
                            parse_search_albums(&r.body),
                            parse_search_artists(&r.body),
                            parse_playlists(&r.body),
                        )
                    } else {
                        (Vec::new(), Vec::new(), Vec::new(), Vec::new())
                    }
                } else {
                    (Vec::new(), Vec::new(), Vec::new(), Vec::new())
                };

                if !results.is_empty() {
                    let ids: Vec<&str> = results.iter().map(|t| t.id.as_str()).collect();
                    if let Some(flags) = check_tracks_liked(&tok, &ids) {
                        for (i, &val) in flags.iter().enumerate() {
                            if i < results.len() {
                                results[i].liked = val;
                            }
                        }
                    }
                }

                if let Ok(mut st) = state.lock() {
                    st.search_results = results;
                    st.search_albums = albums;
                    st.search_artists = artists;
                    st.search_playlists = playlists;
                    st.search_loading = false;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::PlayTrack { uri, context_uri } => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.auth_status = SpotifyAuthStatus::Disconnected;
                    }
                    notify_ui(hwnd);
                    continue;
                };

                let body = if let Some(ref ctx) = context_uri {
                    format!("{{\"context_uri\":\"{}\",\"offset\":{{\"uri\":\"{}\"}}}}", ctx, uri)
                } else {
                    format!("{{\"uris\":[\"{}\"]}}", uri)
                };

                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[
                    "-X", "PUT",
                    "https://api.spotify.com/v1/me/player/play",
                    "-H", &auth_hdr,
                    "-H", "Content-Type: application/json",
                    "-d", &body,
                ]);

                if resp.as_ref().map(|r| r.status == 401 && !r.body.contains("Permissions missing")).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[
                            "-X", "PUT",
                            "https://api.spotify.com/v1/me/player/play",
                            "-H", &auth_hdr2,
                            "-H", "Content-Type: application/json",
                            "-d", &body,
                        ]);
                    }
                }

                if !resp.as_ref().map(|r| r.status >= 200 && r.status < 300).unwrap_or(false) {
                    if let Some(dev_resp) = run_curl_api(&["https://api.spotify.com/v1/me/player/devices", "-H", &auth_hdr]) {
                        if dev_resp.status == 200 {
                            if let Some(dev_id) = extract_first_device_id(&dev_resp.body) {
                                let tf_body = format!("{{\"device_ids\":[\"{}\"],\"play\":true}}", dev_id);
                                let _ = run_curl_api(&[
                                    "-X", "PUT",
                                    "https://api.spotify.com/v1/me/player",
                                    "-H", &auth_hdr,
                                    "-H", "Content-Type: application/json",
                                    "-d", &tf_body,
                                ]);
                                let play_url = format!("https://api.spotify.com/v1/me/player/play?device_id={}", dev_id);
                                let _ = run_curl_api(&[
                                    "-X", "PUT",
                                    &play_url,
                                    "-H", &auth_hdr,
                                    "-H", "Content-Type: application/json",
                                    "-d", &body,
                                ]);
                            }
                        }
                    }
                }
            }
            SpotifyCmd::QueueTrack(uri) => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let url = format!("https://api.spotify.com/v1/me/player/queue?uri={}", uri.replace(':', "%3A"));
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let resp = run_curl_api(&[
                    "-X", "POST",
                    &url,
                    "-H", &auth_hdr,
                    "-H", "Content-Length: 0",
                ]);
                let needs_reauth = resp.as_ref().map(|r| {
                    (r.status == 401 || r.status == 403) && (r.body.contains("Permissions missing") || r.body.contains("Insufficient client scope"))
                }).unwrap_or(false);
                if needs_reauth && !auth_in_progress.load(Ordering::SeqCst) {
                    auth_in_progress.store(true, Ordering::SeqCst);
                    let st = state.clone();
                    let aip = auth_in_progress.clone();
                    std::thread::spawn(move || {
                        do_auth_flow(hwnd, st);
                        aip.store(false, Ordering::SeqCst);
                    });
                }
            }
            SpotifyCmd::ToggleTrackLike { id, liked } => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let ok = set_track_liked(&mut tokens, &mut tok, &id, liked);
                let final_liked = if ok { liked } else { !liked };
                if let Ok(mut st) = state.lock() {
                    for t in st.search_results.iter_mut() {
                        if t.id == id {
                            t.liked = final_liked;
                        }
                    }
                    if st.track_id.as_deref() == Some(&id) {
                        st.liked = final_liked;
                    }
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::PlayContext(context_uri) => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.auth_status = SpotifyAuthStatus::Disconnected;
                    }
                    notify_ui(hwnd);
                    continue;
                };

                let body = format!("{{\"context_uri\":\"{}\"}}", context_uri);
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[
                    "-X", "PUT",
                    "https://api.spotify.com/v1/me/player/play",
                    "-H", &auth_hdr,
                    "-H", "Content-Type: application/json",
                    "-d", &body,
                ]);

                if resp.as_ref().map(|r| r.status == 401 && !r.body.contains("Permissions missing")).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[
                            "-X", "PUT",
                            "https://api.spotify.com/v1/me/player/play",
                            "-H", &auth_hdr2,
                            "-H", "Content-Type: application/json",
                            "-d", &body,
                        ]);
                    }
                }

                if !resp.as_ref().map(|r| r.status >= 200 && r.status < 300).unwrap_or(false) {
                    if let Some(dev_resp) = run_curl_api(&["https://api.spotify.com/v1/me/player/devices", "-H", &auth_hdr]) {
                        if dev_resp.status == 200 {
                            if let Some(dev_id) = extract_first_device_id(&dev_resp.body) {
                                let tf_body = format!("{{\"device_ids\":[\"{}\"],\"play\":true}}", dev_id);
                                let _ = run_curl_api(&[
                                    "-X", "PUT",
                                    "https://api.spotify.com/v1/me/player",
                                    "-H", &auth_hdr,
                                    "-H", "Content-Type: application/json",
                                    "-d", &tf_body,
                                ]);
                                let play_url = format!("https://api.spotify.com/v1/me/player/play?device_id={}", dev_id);
                                let _ = run_curl_api(&[
                                    "-X", "PUT",
                                    &play_url,
                                    "-H", &auth_hdr,
                                    "-H", "Content-Type: application/json",
                                    "-d", &body,
                                ]);
                            }
                        }
                    }
                }
            }
            SpotifyCmd::PlayLikedSongs => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.auth_status = SpotifyAuthStatus::Disconnected;
                    }
                    notify_ui(hwnd);
                    continue;
                };

                let auth_hdr = format!("Authorization: Bearer {}", tok);

                // Fetch user ID to play personal collection natively
                let mut user_id = String::new();
                if let Some(me_resp) = run_curl_api(&["https://api.spotify.com/v1/me", "-H", &auth_hdr]) {
                    if me_resp.status == 200 {
                        if let Some(pos) = me_resp.body.find("\"id\":\"") {
                            let rest = &me_resp.body[pos + 6..];
                            if let Some(end) = rest.find('"') {
                                user_id = rest[..end].to_string();
                            }
                        }
                    }
                }

                let context_uri = if !user_id.is_empty() {
                    format!("spotify:user:{}:collection", user_id)
                } else {
                    "spotify:collection".to_string()
                };

                let body = format!("{{\"context_uri\":\"{}\"}}", context_uri);
                let mut play_resp = run_curl_api(&[
                    "-X", "PUT",
                    "https://api.spotify.com/v1/me/player/play",
                    "-H", &auth_hdr,
                    "-H", "Content-Type: application/json",
                    "-d", &body,
                ]);

                // If token refreshed
                if play_resp.as_ref().map(|r| r.status == 401 && !r.body.contains("Permissions missing")).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        play_resp = run_curl_api(&[
                            "-X", "PUT",
                            "https://api.spotify.com/v1/me/player/play",
                            "-H", &auth_hdr2,
                            "-H", "Content-Type: application/json",
                            "-d", &body,
                        ]);
                    }
                }

                // If Spotify was dormant, inactive, or returned non-2xx (e.g. 404/403)
                if !play_resp.as_ref().map(|r| r.status >= 200 && r.status < 300).unwrap_or(false) {
                    let cur_auth = format!("Authorization: Bearer {}", tok);
                    if let Some(dev_resp) = run_curl_api(&["https://api.spotify.com/v1/me/player/devices", "-H", &cur_auth]) {
                        if dev_resp.status == 200 {
                            if let Some(dev_id) = extract_first_device_id(&dev_resp.body) {
                                // Wake up / transfer playback to device
                                let tf_body = format!("{{\"device_ids\":[\"{}\"],\"play\":true}}", dev_id);
                                let _ = run_curl_api(&[
                                    "-X", "PUT",
                                    "https://api.spotify.com/v1/me/player",
                                    "-H", &cur_auth,
                                    "-H", "Content-Type: application/json",
                                    "-d", &tf_body,
                                ]);
                                let play_url = format!("https://api.spotify.com/v1/me/player/play?device_id={}", dev_id);
                                play_resp = run_curl_api(&[
                                    "-X", "PUT",
                                    &play_url,
                                    "-H", &cur_auth,
                                    "-H", "Content-Type: application/json",
                                    "-d", &body,
                                ]);
                            }
                        }
                    }
                }

                // Fallback: if collection context failed, fetch saved track URIs and play list
                if !play_resp.as_ref().map(|r| r.status >= 200 && r.status < 300).unwrap_or(false) {
                    let cur_auth = format!("Authorization: Bearer {}", tok);
                    let url = "https://api.spotify.com/v1/me/tracks?limit=30";
                    if let Some(r) = run_curl_api(&[url, "-H", &cur_auth]) {
                        if r.status == 200 {
                            let uris = parse_track_uris(&r.body);
                            if !uris.is_empty() {
                                let uris_json = uris.iter().map(|u| format!("\"{}\"", u)).collect::<Vec<_>>().join(",");
                                let body2 = format!("{{\"uris\":[{}]}}", uris_json);
                                let _ = run_curl_api(&[
                                    "-X", "PUT",
                                    "https://api.spotify.com/v1/me/player/play",
                                    "-H", &cur_auth,
                                    "-H", "Content-Type: application/json",
                                    "-d", &body2,
                                ]);
                            }
                        }
                    }
                }
            }
            SpotifyCmd::FetchPlaylists => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.playlists_loading = false;
                        st.auth_status = SpotifyAuthStatus::Disconnected;
                    }
                    notify_ui(hwnd);
                    continue;
                };

                if let Ok(mut st) = state.lock() {
                    st.playlists_loading = true;
                }
                notify_ui(hwnd);

                let url = "https://api.spotify.com/v1/me/playlists?limit=50";
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[url, "-H", &auth_hdr]);

                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[url, "-H", &auth_hdr2]);
                    }
                }

                let playlists = if let Some(r) = resp {
                    if r.status == 200 {
                        parse_playlists(&r.body)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                if let Ok(mut st) = state.lock() {
                    st.playlists = playlists;
                    st.playlists_loading = false;
                    st.playlists_fetched = true;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::FetchQueue => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.queue_loading = false;
                        st.auth_status = SpotifyAuthStatus::Disconnected;
                    }
                    notify_ui(hwnd);
                    continue;
                };

                if let Ok(mut st) = state.lock() {
                    st.queue_loading = true;
                }
                notify_ui(hwnd);

                let url = "https://api.spotify.com/v1/me/player/queue";
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[url, "-H", &auth_hdr]);

                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[url, "-H", &auth_hdr2]);
                    }
                }

                let (q_current, q_tracks) = if let Some(r) = resp {
                    if r.status == 200 {
                        parse_queue_response(&r.body)
                    } else {
                        (None, Vec::new())
                    }
                } else {
                    (None, Vec::new())
                };

                if let Ok(mut st) = state.lock() {
                    st.queue_current = q_current;
                    st.queue = q_tracks;
                    st.queue_loading = false;
                    st.queue_fetched = true;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::FetchDevices => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.devices_loading = false;
                        st.auth_status = SpotifyAuthStatus::Disconnected;
                    }
                    notify_ui(hwnd);
                    continue;
                };

                if let Ok(mut st) = state.lock() {
                    st.devices_loading = true;
                }
                notify_ui(hwnd);

                let url = "https://api.spotify.com/v1/me/player/devices";
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[url, "-H", &auth_hdr]);

                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[url, "-H", &auth_hdr2]);
                    }
                }

                let devs = if let Some(r) = resp {
                    if r.status == 200 {
                        parse_devices(&r.body)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                if let Ok(mut st) = state.lock() {
                    st.devices = devs;
                    st.devices_loading = false;
                    st.devices_fetched = true;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::TransferPlayback(dev_id) => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    continue;
                };

                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let body = format!("{{\"device_ids\":[\"{}\"],\"play\":true}}", dev_id);
                let mut resp = run_curl_api(&[
                    "-X", "PUT",
                    "https://api.spotify.com/v1/me/player",
                    "-H", &auth_hdr,
                    "-H", "Content-Type: application/json",
                    "-d", &body,
                ]);

                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[
                            "-X", "PUT",
                            "https://api.spotify.com/v1/me/player",
                            "-H", &auth_hdr2,
                            "-H", "Content-Type: application/json",
                            "-d", &body,
                        ]);
                    }
                }

                // Brief pause for Spotify Connect to switch the audio session
                std::thread::sleep(Duration::from_millis(400));

                let cur_auth = format!("Authorization: Bearer {}", tok);
                if let Some(dev_resp) = run_curl_api(&["https://api.spotify.com/v1/me/player/devices", "-H", &cur_auth]) {
                    if dev_resp.status == 200 {
                        let devs = parse_devices(&dev_resp.body);
                        if let Ok(mut st) = state.lock() {
                            st.devices = devs;
                        }
                    }
                }

                // Immediately pull updated playback from new device
                let _ = fetch_and_update_playback(&tok, &state);
                notify_ui(hwnd);
            }
            SpotifyCmd::FetchPlayback => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                if fetch_and_update_playback(&tok, &state) {
                    notify_ui(hwnd);
                }
            }
            SpotifyCmd::Play => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let _ = run_curl_api(&[
                    "-X", "PUT",
                    "https://api.spotify.com/v1/me/player/play",
                    "-H", &auth_hdr,
                    "-H", "Content-Length: 0",
                ]);
                if let Ok(mut st) = state.lock() {
                    st.is_playing = true;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::Pause => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let _ = run_curl_api(&[
                    "-X", "PUT",
                    "https://api.spotify.com/v1/me/player/pause",
                    "-H", &auth_hdr,
                    "-H", "Content-Length: 0",
                ]);
                if let Ok(mut st) = state.lock() {
                    st.is_playing = false;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::Next => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let _ = run_curl_api(&[
                    "-X", "POST",
                    "https://api.spotify.com/v1/me/player/next",
                    "-H", &auth_hdr,
                    "-H", "Content-Length: 0",
                ]);
                std::thread::sleep(Duration::from_millis(350));
                let _ = fetch_and_update_playback(&tok, &state);
                notify_ui(hwnd);
            }
            SpotifyCmd::Prev => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let _ = run_curl_api(&[
                    "-X", "POST",
                    "https://api.spotify.com/v1/me/player/previous",
                    "-H", &auth_hdr,
                    "-H", "Content-Length: 0",
                ]);
                std::thread::sleep(Duration::from_millis(350));
                let _ = fetch_and_update_playback(&tok, &state);
                notify_ui(hwnd);
            }
            SpotifyCmd::Seek(pos_ms) => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let url = format!("https://api.spotify.com/v1/me/player/seek?position_ms={}", pos_ms);
                let _ = run_curl_api(&[
                    "-X", "PUT",
                    &url,
                    "-H", &auth_hdr,
                    "-H", "Content-Length: 0",
                ]);
                if let Ok(mut st) = state.lock() {
                    st.progress_s = pos_ms / 1000;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::FetchAlbum(album_id) => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                if let Ok(mut st) = state.lock() {
                    st.detail_loading = true;
                }
                notify_ui(hwnd);

                let url = format!("https://api.spotify.com/v1/albums/{}", album_id);
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[&url, "-H", &auth_hdr]);
                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[&url, "-H", &auth_hdr2]);
                    }
                }

                if let Some(r) = resp {
                    if r.status == 200 {
                        let (name, artist, year, uri, mut tracks) = parse_album_details_and_tracks(&r.body);
                        if !tracks.is_empty() {
                            let uris_param = tracks.iter().map(|t| t.uri.as_str()).collect::<Vec<_>>().join(",");
                            let check_url = format!("https://api.spotify.com/v1/me/library/contains?uris={}", uris_param);
                            let check_auth = format!("Authorization: Bearer {}", tok);
                            if let Some(c_resp) = run_curl_api(&[&check_url, "-H", &check_auth]) {
                                if c_resp.status == 200 {
                                    let trimmed = c_resp.body.trim().trim_start_matches('[').trim_end_matches(']');
                                    for (i, val) in trimmed.split(',').enumerate() {
                                        if i < tracks.len() {
                                            tracks[i].liked = val.trim().eq_ignore_ascii_case("true");
                                        }
                                    }
                                }
                            }
                        }

                        if let Ok(mut st) = state.lock() {
                            st.detail_view = Some(DetailViewKind::Album {
                                id: album_id,
                                name,
                                artist,
                                year,
                                uri,
                                tracks,
                            });
                            st.detail_loading = false;
                        }
                        notify_ui(hwnd);
                        continue;
                    }
                }
                if let Ok(mut st) = state.lock() {
                    st.detail_loading = false;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::FetchArtist(artist_id) => {
                let Some(tok) = ensure_token(&mut tokens) else {
                    continue;
                };
                if let Ok(mut st) = state.lock() {
                    st.detail_loading = true;
                }
                notify_ui(hwnd);

                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let art_url = format!("https://api.spotify.com/v1/artists/{}", artist_id);
                let mut name = String::new();
                let uri = format!("spotify:artist:{}", artist_id);
                if let Some(r) = run_curl_api(&[&art_url, "-H", &auth_hdr]) {
                    if r.status == 200 {
                        name = extract_json_str(&r.body, "name").unwrap_or_default();
                    }
                }
                if name.is_empty() {
                    name = "Artista".to_string();
                }

                // Top tracks via artist search
                let enc_name = name.replace(' ', "%20");
                let search_url = format!("https://api.spotify.com/v1/search?q=artist:%22{}%22&type=track&limit=10", enc_name);
                let mut top_tracks = if let Some(r) = run_curl_api(&[&search_url, "-H", &auth_hdr]) {
                    if r.status == 200 {
                        parse_search_tracks(&r.body)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                if !top_tracks.is_empty() {
                    let uris_param = top_tracks.iter().map(|t| t.uri.as_str()).collect::<Vec<_>>().join(",");
                    let check_url = format!("https://api.spotify.com/v1/me/library/contains?uris={}", uris_param);
                    let check_auth = format!("Authorization: Bearer {}", tok);
                    if let Some(c_resp) = run_curl_api(&[&check_url, "-H", &check_auth]) {
                        if c_resp.status == 200 {
                            let trimmed = c_resp.body.trim().trim_start_matches('[').trim_end_matches(']');
                            for (i, val) in trimmed.split(',').enumerate() {
                                if i < top_tracks.len() {
                                    top_tracks[i].liked = val.trim().eq_ignore_ascii_case("true");
                                }
                            }
                        }
                    }
                }

                // Albums
                let albums_url = format!("https://api.spotify.com/v1/artists/{}/albums?limit=6", artist_id);
                let albums = if let Some(r) = run_curl_api(&[&albums_url, "-H", &auth_hdr]) {
                    if r.status == 200 {
                        parse_search_albums(&r.body)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                if let Ok(mut st) = state.lock() {
                    st.detail_view = Some(DetailViewKind::Artist {
                        id: artist_id,
                        name,
                        uri,
                        top_tracks,
                        albums,
                    });
                    st.detail_loading = false;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::FetchPlaylist { id, name, owner, uri } => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.detail_loading = false;
                    }
                    notify_ui(hwnd);
                    continue;
                };
                if let Ok(mut st) = state.lock() {
                    st.detail_loading = true;
                }
                notify_ui(hwnd);

                let url = format!("https://api.spotify.com/v1/playlists/{}/tracks?limit=50", id);
                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut resp = run_curl_api(&[&url, "-H", &auth_hdr]);
                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[&url, "-H", &auth_hdr2]);
                    }
                }
                if resp.as_ref().map(|r| r.status == 400 || r.status == 404).unwrap_or(false) {
                    let alt_url = format!("https://api.spotify.com/v1/playlists/{}/items?limit=50", id);
                    let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                    resp = run_curl_api(&[&alt_url, "-H", &auth_hdr2]);
                }

                let tracks = if let Some(r) = resp {
                    if r.status == 200 {
                        parse_tracks_with_limit(&r.body, 50)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                if let Ok(mut st) = state.lock() {
                    st.detail_view = Some(DetailViewKind::Playlist {
                        id,
                        name,
                        owner,
                        uri,
                        is_liked: false,
                        tracks,
                    });
                    st.detail_loading = false;
                }
                notify_ui(hwnd);
            }
            SpotifyCmd::FetchLikedSongs => {
                let Some(mut tok) = ensure_token(&mut tokens) else {
                    if let Ok(mut st) = state.lock() {
                        st.detail_loading = false;
                    }
                    notify_ui(hwnd);
                    continue;
                };
                if let Ok(mut st) = state.lock() {
                    st.detail_loading = true;
                }
                notify_ui(hwnd);

                let auth_hdr = format!("Authorization: Bearer {}", tok);
                let mut user_id = String::new();
                if let Some(me_resp) = run_curl_api(&["https://api.spotify.com/v1/me", "-H", &auth_hdr]) {
                    if me_resp.status == 200 {
                        if let Some(pos) = me_resp.body.find("\"id\":\"") {
                            let rest = &me_resp.body[pos + 6..];
                            if let Some(end) = rest.find('"') {
                                user_id = rest[..end].to_string();
                            }
                        }
                    }
                }
                let ctx_uri = if !user_id.is_empty() {
                    format!("spotify:user:{}:collection", user_id)
                } else {
                    String::new()
                };

                let url = "https://api.spotify.com/v1/me/tracks?limit=50";
                let mut resp = run_curl_api(&[url, "-H", &auth_hdr]);
                if resp.as_ref().map(|r| r.status == 401).unwrap_or(false) {
                    if let Some(new_tok) = force_refresh_token(&mut tokens) {
                        tok = new_tok;
                        let auth_hdr2 = format!("Authorization: Bearer {}", tok);
                        resp = run_curl_api(&[url, "-H", &auth_hdr2]);
                    }
                }

                let mut tracks = if let Some(r) = resp {
                    if r.status == 200 {
                        parse_tracks_with_limit(&r.body, 50)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                for t in &mut tracks {
                    t.liked = true;
                }

                if let Ok(mut st) = state.lock() {
                    st.detail_view = Some(DetailViewKind::Playlist {
                        id: "liked".into(),
                        name: "Canciones que te gustan".into(),
                        owner: "Tu colecci\u{00F3}n personal".into(),
                        uri: ctx_uri,
                        is_liked: true,
                        tracks,
                    });
                    st.detail_loading = false;
                }
                notify_ui(hwnd);
            }

        }
    }
}


pub fn parse_search_tracks(json_str: &str) -> Vec<SearchTrack> {
    parse_tracks_with_limit(json_str, 10)
}

pub fn parse_tracks_with_limit(json_str: &str, limit: usize) -> Vec<SearchTrack> {
    let mut tracks = Vec::new();
    let pat = "\"uri\":\"spotify:track:";
    let mut from_pos = 0;
    while let Some(pos) = json_str[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let rest = &json_str[abs_pos + pat.len()..];
        let end_q = rest.find('"').unwrap_or(0);
        let tid = rest[..end_q].to_string();
        let uri = format!("spotify:track:{}", tid);

        let item_start = json_str[..abs_pos].rfind("\"album\":{").unwrap_or(0);
        let item_chunk = &json_str[item_start..abs_pos + 100.min(json_str.len() - abs_pos)];

        let (album, album_uri) = if let Some(alb_idx) = item_chunk.find("\"album\":{") {
            let alb_sub = &item_chunk[alb_idx..];
            let name = extract_json_str(alb_sub, "name").unwrap_or_default();
            let alb_u = if let Some(u_idx) = alb_sub.find("\"uri\":\"spotify:album:") {
                let rest_u = &alb_sub[u_idx + 7..];
                if let Some(end_u) = rest_u.find('"') {
                    rest_u[..end_u].to_string()
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            (name, alb_u)
        } else {
            (String::new(), String::new())
        };

        let artist = if let Some(art_idx) = item_chunk.find("\"artists\":[") {
            extract_json_str(&item_chunk[art_idx..], "name").unwrap_or_default()
        } else {
            String::new()
        };

        let duration_s = if let Some(dur_idx) = item_chunk.find("\"duration_ms\":") {
            let num: String = item_chunk[dur_idx + 14..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            num.parse::<u32>().unwrap_or(0) / 1000
        } else {
            0
        };

        let name = if let Some(name_idx) = item_chunk.rfind("\"name\":\"") {
            extract_json_str(&item_chunk[name_idx..], "name").unwrap_or_else(|| "Unknown".into())
        } else {
            "Unknown".into()
        };

        if !tracks.iter().any(|t: &SearchTrack| t.id == tid) {
            tracks.push(SearchTrack {
                id: tid.clone(),
                name,
                artist,
                album,
                album_uri,
                duration_s,
                uri,
                liked: false,
            });
        }

        from_pos = abs_pos + pat.len() + tid.len();
        if tracks.len() >= limit {
            break;
        }
    }
    tracks
}

pub fn parse_playlists(json_str: &str) -> Vec<SpotifyPlaylist> {
    let mut playlists = Vec::new();
    let pat = "\"uri\":\"spotify:playlist:";
    let mut from_pos = 0;
    while let Some(pos) = json_str[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let rest = &json_str[abs_pos + pat.len()..];
        let end_q = rest.find('"').unwrap_or(0);
        let pid = rest[..end_q].to_string();
        let uri = format!("spotify:playlist:{}", pid);

        // Find surrounding name and owner display_name
        let chunk_start = json_str[..abs_pos].rfind('{').unwrap_or(0);
        let chunk_end = json_str[abs_pos..].find('}').map(|e| abs_pos + e).unwrap_or(json_str.len());
        let item_chunk = &json_str[chunk_start..chunk_end.min(json_str.len())];

        let name = if let Some(n_idx) = json_str[..abs_pos].rfind("\"name\":\"") {
            let sub = &json_str[n_idx..];
            extract_json_str(sub, "name").unwrap_or_else(|| "Playlist".into())
        } else {
            "Playlist".into()
        };

        let owner = if let Some(ow_idx) = item_chunk.find("\"display_name\":\"") {
            extract_json_str(&item_chunk[ow_idx..], "display_name").unwrap_or_else(|| "Spotify".into())
        } else {
            "Spotify".into()
        };

        let track_count = if let Some(tr_idx) = item_chunk.find("\"total\":") {
            let num: String = item_chunk[tr_idx + 8..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            num.parse::<u32>().unwrap_or(0)
        } else {
            0
        };

        if !pid.is_empty() && !playlists.iter().any(|p: &SpotifyPlaylist| p.id == pid) {
            playlists.push(SpotifyPlaylist {
                id: pid.clone(),
                name,
                owner,
                track_count,
                uri,
            });
        }

        from_pos = abs_pos + pat.len() + pid.len();
        if playlists.len() >= 50 {
            break;
        }
    }
    playlists
}


pub fn create_auth_url() -> (String, String) {
    let verifier = generate_verifier();
    let challenge = base64url(&sha256(verifier.as_bytes()));
    let auth_url = format!(
        "https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A8888%2Fcallback&scope=user-library-read%20user-library-modify%20user-read-currently-playing%20user-read-playback-state%20user-modify-playback-state%20playlist-read-private%20playlist-read-collaborative&code_challenge_method=S256&code_challenge={}",
        active_client_id(), challenge
    );
    (auth_url, verifier)
}

fn do_auth_flow(hwnd: isize, state: Arc<Mutex<SpotifyState>>) {
    let (auth_url, verifier) = create_auth_url();
    let mut cmd = Command::new("rundll32.exe");
    cmd.args(["url.dll,FileProtocolHandler", &auth_url]);
    let _ = cmd.spawn();
    do_auth_flow_with_verifier(hwnd, state, verifier);
}

fn do_auth_flow_with_verifier(hwnd: isize, state: Arc<Mutex<SpotifyState>>, verifier: String) {
    let mut listener = None;
    for _ in 0..15 {
        if let Ok(l) = TcpListener::bind("127.0.0.1:8888") {
            listener = Some(l);
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let Some(listener) = listener else {
        if let Ok(mut st) = state.lock() {
            st.auth_status = SpotifyAuthStatus::Disconnected;
        }
        notify_ui(hwnd);
        return;
    };

    let _ = listener.set_nonblocking(false);
    let mut accepted_stream = None;
    // Set a timeout on accepting connection
    let start_wait = std::time::Instant::now();
    while start_wait.elapsed() < Duration::from_secs(120) {
        let _ = listener.set_nonblocking(true);
        match listener.accept() {
            Ok((st, _)) => {
                accepted_stream = Some(st);
                break;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }

    let Some(mut stream) = accepted_stream else {
        if let Ok(mut st) = state.lock() {
            st.auth_status = SpotifyAuthStatus::Disconnected;
        }
        notify_ui(hwnd);
        return;
    };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);

        if let Some(code_idx) = req.find("code=") {
            let after = &req[code_idx + 5..];
            let code: String = after.chars().take_while(|c| *c != ' ' && *c != '&' && *c != '\r' && *c != '\n').collect();

            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
                <!DOCTYPE html><html><head><meta charset='utf-8'><title>Nock Conectado</title></head>\
                <body style='font-family:-apple-system,BlinkMacSystemFont,Segoe UI,Roboto,sans-serif;text-align:center;padding:60px 20px;background:#121212;color:white;'>\
                <h1 style='color:#1db954;font-size:32px;'>&#10004; &#161;Conectado con Spotify!</h1>\
                <p style='font-size:18px;color:#b3b3b3;'>Nock ya puede gestionar tus canciones favoritas.</p>\
                <p style='font-size:14px;color:#777;margin-top:30px;'>Ya pod&eacute;s cerrar esta pesta&ntilde;a.</p>\
                </body></html>";
            let _ = stream.write_all(resp.as_bytes());

            let body = format!(
                "grant_type=authorization_code&client_id={}&code={}&redirect_uri={}&code_verifier={}",
                active_client_id(), code, REDIRECT_URI, verifier
            );

            if let Some(resp) = run_curl_api(&[
                "-X", "POST", "https://accounts.spotify.com/api/token",
                "-H", "Content-Type: application/x-www-form-urlencoded",
                "-d", &body,
            ]) {
                if resp.status == 200 {
                    if let Some(acc) = extract_json_str(&resp.body, "access_token") {
                        let ref_tok = extract_json_str(&resp.body, "refresh_token").unwrap_or_default();
                        let exp = extract_json_num(&resp.body, "expires_in").unwrap_or(3600);
                        let t = Tokens {
                            access_token: acc.clone(),
                            refresh_token: ref_tok,
                            expires_at: now_secs() + exp,
                        };
                        save_tokens(&t);

                        let (title_hint, artist_hint) = if let Ok(st) = state.lock() {
                            (st.track_title.clone(), st.track_artist.clone())
                        } else {
                            (String::new(), String::new())
                        };

                        let (track_id, is_liked, shuffle) = query_track_and_like(&acc, &title_hint, &artist_hint);

                        if let Ok(mut st) = state.lock() {
                            st.auth_status = SpotifyAuthStatus::Ready;
                            st.authenticated = true;
                            st.track_id = track_id;
                            st.liked = is_liked;
                            st.shuffle = shuffle;
                        }
                        notify_ui(hwnd);
                    }
                }
            }
        }
}

pub fn parse_track_uris(json_str: &str) -> Vec<String> {
    let mut uris = Vec::new();
    let pat = "\"uri\":\"spotify:track:";
    let mut from_pos = 0;
    while let Some(pos) = json_str[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let rest = &json_str[abs_pos + pat.len()..];
        let end_q = rest.find('"').unwrap_or(0);
        let tid = &rest[..end_q];
        let uri = format!("spotify:track:{}", tid);
        if !tid.is_empty() && !uris.contains(&uri) {
            uris.push(uri);
        }
        from_pos = abs_pos + pat.len() + tid.len();
        if uris.len() >= 50 {
            break;
        }
    }
    uris
}

pub fn parse_queue_response(json_str: &str) -> (Option<SearchTrack>, Vec<SearchTrack>) {
    let cur_track = if let Some(cur_pos) = json_str.find("\"currently_playing\"") {
        let q_pos = json_str.find("\"queue\"").unwrap_or(json_str.len());
        let cur_chunk = &json_str[cur_pos..q_pos];
        parse_single_track_chunk(cur_chunk)
    } else {
        None
    };

    let mut tracks = Vec::new();
    let q_start = json_str.find("\"queue\"").unwrap_or(0);
    let rest_json = &json_str[q_start..];

    let pat = "spotify:track:";
    let mut from_pos = 0;
    while let Some(pos) = rest_json[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let rest = &rest_json[abs_pos + pat.len()..];
        let end_q = rest.find('"').unwrap_or(0);
        let tid = rest[..end_q].to_string();
        let uri = format!("spotify:track:{}", tid);

        let item_start = rest_json[..abs_pos].rfind("\"album\"").unwrap_or(0);
        let item_chunk = &rest_json[item_start..abs_pos + 150.min(rest_json.len() - abs_pos)];

        let album = if let Some(alb_idx) = item_chunk.find("\"album\"") {
            extract_json_str(&item_chunk[alb_idx..], "name").unwrap_or_default()
        } else {
            String::new()
        };

        let artist = if let Some(art_idx) = item_chunk.find("\"artists\"") {
            extract_json_str(&item_chunk[art_idx..], "name").unwrap_or_default()
        } else {
            String::new()
        };

        let name = if let Some(name_idx) = item_chunk.rfind("\"name\"") {
            extract_json_str(&item_chunk[name_idx..], "name").unwrap_or_default()
        } else {
            String::new()
        };

        let duration_s = if let Some(dur_idx) = item_chunk.find("\"duration_ms\"") {
            let dur_sub = &item_chunk[dur_idx + 13..];
            let after_col = dur_sub.find(':').map(|c| &dur_sub[c + 1..]).unwrap_or(dur_sub);
            let digits: String = after_col.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u32>().map(|ms| ms / 1000).unwrap_or(0)
        } else {
            0
        };

        if !name.is_empty() && !uri.is_empty() && !tracks.iter().any(|t: &SearchTrack| t.uri == uri) {
            tracks.push(SearchTrack {
                id: tid.clone(),
                name,
                artist,
                album,
                album_uri: String::new(),
                duration_s,
                uri,
                liked: false,
            });
        }

        from_pos = abs_pos + pat.len() + tid.len();
        if tracks.len() >= 30 {
            break;
        }
    }
    (cur_track, tracks)
}

fn parse_single_track_chunk(chunk: &str) -> Option<SearchTrack> {
    let pat = "spotify:track:";
    let pos = chunk.find(pat)?;
    let rest = &chunk[pos + pat.len()..];
    let end_q = rest.find('"').unwrap_or(0);
    let tid = rest[..end_q].to_string();
    let uri = format!("spotify:track:{}", tid);

    let album = if let Some(alb_idx) = chunk.find("\"album\"") {
        extract_json_str(&chunk[alb_idx..], "name").unwrap_or_default()
    } else {
        String::new()
    };

    let artist = if let Some(art_idx) = chunk.find("\"artists\"") {
        extract_json_str(&chunk[art_idx..], "name").unwrap_or_default()
    } else {
        String::new()
    };

    let name = if let Some(name_idx) = chunk.rfind("\"name\"") {
        extract_json_str(&chunk[name_idx..], "name").unwrap_or_default()
    } else {
        String::new()
    };

    let duration_s = if let Some(dur_idx) = chunk.find("\"duration_ms\"") {
        let dur_sub = &chunk[dur_idx + 13..];
        let after_col = dur_sub.find(':').map(|c| &dur_sub[c + 1..]).unwrap_or(dur_sub);
        let digits: String = after_col.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().map(|ms| ms / 1000).unwrap_or(0)
    } else {
        0
    };

    if !name.is_empty() && !uri.is_empty() {
        Some(SearchTrack {
            id: tid,
            name,
            artist,
            album,
            album_uri: String::new(),
            duration_s,
            uri,
            liked: false,
        })
    } else {
        None
    }
}

pub fn parse_devices(json_str: &str) -> Vec<SpotifyDevice> {
    let mut devices = Vec::new();
    let pat = "\"id\"";
    let mut from_pos = 0;
    while let Some(pos) = json_str[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let block_start = json_str[..abs_pos].rfind('{').unwrap_or(abs_pos);
        let block_end = json_str[abs_pos..].find('}').map(|e| abs_pos + e).unwrap_or(json_str.len());
        let chunk = &json_str[block_start..=block_end];

        let id = extract_json_str(chunk, "id").unwrap_or_default();
        let name = extract_json_str(chunk, "name").unwrap_or_default();
        let device_type = extract_json_str(chunk, "type").unwrap_or_else(|| "Device".to_string());
        let is_active = extract_json_bool(chunk, "is_active");
        let volume_percent = extract_json_num(chunk, "volume_percent").unwrap_or(0) as u32;
        let supports_volume = extract_json_bool(chunk, "supports_volume");

        if !id.is_empty() && !devices.iter().any(|d: &SpotifyDevice| d.id == id) {
            devices.push(SpotifyDevice {
                id,
                is_active,
                name,
                device_type,
                volume_percent,
                supports_volume,
            });
        }

        from_pos = block_end + 1;
        if from_pos >= json_str.len() {
            break;
        }
    }
    devices.sort_by(|a, b| b.is_active.cmp(&a.is_active));
    devices
}

pub fn parse_search_albums(json_str: &str) -> Vec<SearchAlbum> {
    let mut albums = Vec::new();
    let pat = "\"uri\":\"spotify:album:";
    let start_pos = json_str.find("\"albums\"").unwrap_or(0);
    let sub = &json_str[start_pos..];
    let mut from_pos = 0;
    while let Some(pos) = sub[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let rest = &sub[abs_pos + pat.len()..];
        let end_q = rest.find('"').unwrap_or(0);
        let aid = rest[..end_q].to_string();
        let uri = format!("spotify:album:{}", aid);

        let item_start = sub[..abs_pos].rfind('{').unwrap_or(0);
        let item_end = sub[abs_pos..].find('}').map(|e| abs_pos + e).unwrap_or(sub.len());
        let chunk = &sub[item_start..item_end.min(sub.len())];

        let name = extract_json_str(chunk, "name").unwrap_or_default();
        let artist = if let Some(art_idx) = chunk.find("\"artists\"") {
            extract_json_str(&chunk[art_idx..], "name").unwrap_or_default()
        } else {
            String::new()
        };
        let year = if let Some(date_idx) = chunk.find("\"release_date\"") {
            extract_json_str(&chunk[date_idx..], "release_date")
                .map(|d| d.chars().take(4).collect())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let track_count = extract_json_num(chunk, "total_tracks").unwrap_or(0) as u32;

        if !name.is_empty() && !aid.is_empty() && !albums.iter().any(|a: &SearchAlbum| a.id == aid) {
            albums.push(SearchAlbum {
                id: aid,
                name,
                artist,
                year,
                uri,
                track_count,
            });
        }

        from_pos = abs_pos + pat.len() + end_q;
        if albums.len() >= 12 {
            break;
        }
    }
    albums
}

pub fn parse_search_artists(json_str: &str) -> Vec<SearchArtist> {
    let mut artists = Vec::new();
    let pat = "\"uri\":\"spotify:artist:";
    let start_pos = json_str.find("\"artists\"").unwrap_or(0);
    let sub = &json_str[start_pos..];
    let mut from_pos = 0;
    while let Some(pos) = sub[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let rest = &sub[abs_pos + pat.len()..];
        let end_q = rest.find('"').unwrap_or(0);
        let aid = rest[..end_q].to_string();
        let uri = format!("spotify:artist:{}", aid);

        let item_start = sub[..abs_pos].rfind('{').unwrap_or(0);
        let item_end = sub[abs_pos..].find('}').map(|e| abs_pos + e).unwrap_or(sub.len());
        let chunk = &sub[item_start..item_end.min(sub.len())];

        let name = extract_json_str(chunk, "name").unwrap_or_default();

        if !name.is_empty() && !aid.is_empty() && !artists.iter().any(|a: &SearchArtist| a.id == aid) {
            artists.push(SearchArtist {
                id: aid,
                name,
                uri,
            });
        }

        from_pos = abs_pos + pat.len() + end_q;
        if artists.len() >= 12 {
            break;
        }
    }
    artists
}

pub fn parse_album_details_and_tracks(json_str: &str) -> (String, String, String, String, Vec<SearchTrack>) {
    let name = extract_json_str(json_str, "name").unwrap_or_else(|| "Álbum".into());
    let uri = if let Some(u_idx) = json_str.find("\"uri\":\"spotify:album:") {
        let rest = &json_str[u_idx + 7..];
        if let Some(end_q) = rest.find('"') {
            rest[..end_q].to_string()
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let artist = if let Some(art_idx) = json_str.find("\"artists\"") {
        extract_json_str(&json_str[art_idx..], "name").unwrap_or_default()
    } else {
        String::new()
    };
    let year = if let Some(date_idx) = json_str.find("\"release_date\"") {
        extract_json_str(&json_str[date_idx..], "release_date")
            .map(|d| d.chars().take(4).collect())
            .unwrap_or_default()
    } else {
        String::new()
    };

    let mut tracks = Vec::new();
    let pat = "\"uri\":\"spotify:track:";
    let tr_start = json_str.find("\"tracks\"").unwrap_or(0);
    let sub = &json_str[tr_start..];
    let mut from_pos = 0;
    while let Some(pos) = sub[from_pos..].find(pat) {
        let abs_pos = from_pos + pos;
        let rest = &sub[abs_pos + pat.len()..];
        let end_q = rest.find('"').unwrap_or(0);
        let tid = rest[..end_q].to_string();
        let track_uri = format!("spotify:track:{}", tid);

        let item_start = sub[..abs_pos].rfind('{').unwrap_or(0);
        let item_end = sub[abs_pos..].find('}').map(|e| abs_pos + e).unwrap_or(sub.len());
        let chunk = &sub[item_start..item_end.min(sub.len())];

        let track_name = extract_json_str(chunk, "name").unwrap_or_default();
        let track_artist = if let Some(art_idx) = chunk.find("\"artists\"") {
            extract_json_str(&chunk[art_idx..], "name").unwrap_or_else(|| artist.clone())
        } else {
            artist.clone()
        };
        let duration_s = if let Some(dur_idx) = chunk.find("\"duration_ms\"") {
            let dur_sub = &chunk[dur_idx + 13..];
            let after_col = dur_sub.find(':').map(|c| &dur_sub[c + 1..]).unwrap_or(dur_sub);
            let digits: String = after_col.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u32>().map(|ms| ms / 1000).unwrap_or(0)
        } else {
            0
        };

        if !track_name.is_empty() && !tid.is_empty() && !tracks.iter().any(|t: &SearchTrack| t.id == tid) {
            tracks.push(SearchTrack {
                id: tid,
                name: track_name,
                artist: track_artist,
                album: name.clone(),
                album_uri: uri.clone(),
                duration_s,
                uri: track_uri,
                liked: false,
            });
        }

        from_pos = abs_pos + pat.len() + end_q;
        if tracks.len() >= 50 {
            break;
        }
    }
    (name, artist, year, uri, tracks)
}
