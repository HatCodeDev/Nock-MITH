//! LRCLIB-based synchronized lyrics provider for Nock.
//! Zero-bloat, background thread fetch via curl.exe, parses LRC timestamps.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Clone, Debug, Default)]
pub struct LyricLine {
    pub time_s: f64,
    pub text: String,
}

#[derive(Clone, Default, Debug)]
pub struct LyricsData {
    pub title: String,
    pub artist: String,
    pub synced: Vec<LyricLine>,
    pub plain: Vec<String>,
    pub loading: bool,
    pub not_found: bool,
    pub diag: String,
}

pub enum LyricsCmd {
    Fetch { title: String, artist: String, duration_s: f64 },
}

pub struct LyricsHandle {
    pub data: Arc<Mutex<LyricsData>>,
    pub tx: Sender<LyricsCmd>,
}

pub fn start(hwnd: isize) -> LyricsHandle {
    let data = Arc::new(Mutex::new(LyricsData::default()));
    let (tx, rx) = channel();

    let d_clone = data.clone();
    std::thread::Builder::new()
        .name("lyrics".into())
        .spawn(move || run_worker(hwnd, d_clone, rx))
        .ok();

    LyricsHandle { data, tx }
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

const USER_AGENT: &str = "NockTopBar/1.0 (https://github.com/Akhilesh-Varute/Nock)";

fn body_snippet(s: &str) -> String {
    let flat: String = s.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect();
    let trimmed = flat.trim();
    if trimmed.chars().count() > 180 {
        let head: String = trimmed.chars().take(180).collect();
        format!("{head}...")
    } else {
        trimmed.to_string()
    }
}

fn exec_curl(extra_args: &[&str], url: &str) -> Result<(u16, String), String> {
    let mut cmd = Command::new("curl.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.arg("-s")
        .arg("-k")
        .arg("-L")
        .arg("--max-time")
        .arg("5")
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("-A")
        .arg(USER_AGENT);
    for a in extra_args {
        cmd.arg(a);
    }
    cmd.arg(url);

    let out = cmd.output().map_err(|e| format!("spawn err: {e}"))?;
    if !out.status.success() {
        let code = out.status.code().unwrap_or(-1);
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("exit {code} ('{}')", err.trim()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if let Some(last_nl) = text.rfind('\n') {
        let body = text[..last_nl].to_string();
        let status = text[last_nl + 1..].trim().parse::<u16>().unwrap_or(0);
        Ok((status, body))
    } else {
        Ok((0, text.to_string()))
    }
}

fn exec_powershell_http(url: &str) -> Result<String, String> {
    let safe_url = url.replace('\'', "''");
    let script = format!(
        "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
         $r = Invoke-WebRequest -Uri '{safe_url}' -UseBasicParsing -TimeoutSec 6 -Headers @{{'User-Agent'='{USER_AGENT}'}}; \
         [Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
         $r.Content"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-Command")
        .arg(script);

    let out = cmd.output().map_err(|e| format!("ps spawn err: {e}"))?;
    if !out.status.success() {
        let code = out.status.code().unwrap_or(-1);
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ps exit {code} ('{}')", body_snippet(&err)));
    }
    let body = String::from_utf8_lossy(&out.stdout).to_string();
    if body.trim().is_empty() {
        Err("ps empty body".into())
    } else {
        Ok(body)
    }
}

fn run_curl_diag(url: &str) -> (Option<String>, String) {
    let mut log = String::new();
    let attempts: [(&str, &[&str]); 2] = [
        ("std curl", &[]),
        // Fallback for Windows 10 Schannel issues: force HTTP/1.1 and disable revocation checks
        ("fallback curl", &["--http1.1", "--ssl-no-revoke"]),
    ];

    for (label, args) in attempts {
        match exec_curl(args, url) {
            Ok((status, body)) if (200..=299).contains(&status) && !body.trim().is_empty() => {
                return (Some(body), format!("{log}{label}: HTTP {status}"));
            }
            Ok((404, body)) if !body.trim().is_empty() => {
                return (Some(body), format!("{log}{label}: HTTP 404"));
            }
            Ok((status, body)) => {
                log.push_str(&format!("{label}: HTTP {status} ('{}'); ", body_snippet(&body)));
            }
            Err(e) => {
                log.push_str(&format!("{label}: {e}; "));
            }
        }
    }

    // 3. Final fallback via PowerShell/.NET TLS 1.2 (bypasses old Win10 curl.exe / Cloudflare blocks)
    match exec_powershell_http(url) {
        Ok(body) => (Some(body), format!("{log}ps: ok")),
        Err(e) => {
            log.push_str(&e);
            (None, log)
        }
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for line in lrc.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            if let Some(close) = trimmed.find(']') {
                let time_str = &trimmed[1..close];
                let text = trimmed[close + 1..].trim();
                // [mm:ss.xx]
                if let Some(colon) = time_str.find(':') {
                    let min: f64 = time_str[..colon].parse().unwrap_or(0.0);
                    let sec: f64 = time_str[colon + 1..].parse().unwrap_or(0.0);
                    let time_s = min * 60.0 + sec;
                    if !text.is_empty() {
                        lines.push(LyricLine {
                            time_s,
                            text: text.to_string(),
                        });
                    }
                }
            }
        }
    }
    lines.sort_by(|a, b| a.time_s.partial_cmp(&b.time_s).unwrap_or(std::cmp::Ordering::Equal));
    lines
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
        let mut chars = after.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    match next {
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        _ => {
                            out.push('\\');
                            out.push(next);
                        }
                    }
                }
            } else if c == '"' {
                break;
            } else {
                out.push(c);
            }
        }
        Some(out)
    } else {
        None
    }
}

fn clean_title(title: &str) -> String {
    let mut t = title.to_string();
    for pat in ["(feat.", "(ft.", "(with", "[feat.", "[ft.", "[with", "(Feat.", "(Ft.", "(With", "(Prod.", "[Prod."] {
        if let Some(idx) = t.find(pat) {
            t = t[..idx].trim().to_string();
        }
    }
    if let Some(dash) = t.find(" - ") {
        let suffix = t[dash + 3..].to_lowercase();
        if suffix.contains("remaster") || suffix.contains("live") || suffix.contains("mix") || suffix.contains("version") || suffix.contains("edit") || suffix.contains("deluxe") || suffix.contains("bonus") {
            t = t[..dash].trim().to_string();
        }
    }
    t
}

fn clean_artist(artist: &str) -> String {
    let mut a = artist.to_string();
    for sep in [",", ";", " feat.", " ft.", " & ", " and ", " · ", " • ", " / ", " x ", " X "] {
        if let Some(idx) = a.find(sep) {
            a = a[..idx].trim().to_string();
        }
    }
    a
}

fn is_not_found(body: &str) -> bool {
    body.trim().is_empty()
        || body.contains("\"statusCode\":404")
        || body.contains("\"statusCode\": 404")
        || body.contains("\"TrackNotFound\"")
}

fn fetch_lyrics(title: &str, artist: &str, dur_s: f64) -> (Option<(Vec<LyricLine>, Vec<String>)>, String) {
    let mut diag = format!("Title: '{}'\nArtist: '{}'\nDuration: {:.1}s\n", title, artist, dur_s);
    let enc_title = url_encode(title);
    let enc_artist = url_encode(artist);

    // 1. Try exact match /api/get with raw title & artist
    let get_url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        enc_title, enc_artist
    );
    let (mut json, log1) = run_curl_diag(&get_url);
    diag.push_str(&format!("[1] GET raw: {}\n", log1));

    // 2. If 404, try exact match with sanitized title and primary artist (e.g. strip " · FeaturedArtist" or "(feat. ...)")
    let cl_title = clean_title(title);
    let cl_artist = clean_artist(artist);
    if json.as_deref().map(is_not_found).unwrap_or(true) {
        if cl_title != title || cl_artist != artist {
            let enc_ct = url_encode(&cl_title);
            let enc_ca = url_encode(&cl_artist);
            let get_url2 = format!(
                "https://lrclib.net/api/get?track_name={}&artist_name={}",
                enc_ct, enc_ca
            );
            let (resp2, log2) = run_curl_diag(&get_url2);
            diag.push_str(&format!("[2] GET cleaned ('{}', '{}'): {}\n", cl_title, cl_artist, log2));
            if resp2.as_deref().map(|s| !is_not_found(s)).unwrap_or(false) {
                json = resp2;
            }
        }
    }

    // 2b. If still 404 and duration was provided, try with duration
    if dur_s > 0.0 && json.as_deref().map(is_not_found).unwrap_or(true) {
        let get_url_dur = format!(
            "https://lrclib.net/api/get?track_name={}&artist_name={}&duration={}",
            if !cl_title.is_empty() { url_encode(&cl_title) } else { enc_title },
            if !cl_artist.is_empty() { url_encode(&cl_artist) } else { enc_artist },
            dur_s.round() as u64
        );
        let (resp_dur, log_dur) = run_curl_diag(&get_url_dur);
        diag.push_str(&format!("[2b] GET with dur: {}\n", log_dur));
        if resp_dur.as_deref().map(|s| !is_not_found(s)).unwrap_or(false) {
            json = resp_dur;
        }
    }

    // 3. Fallback: Search endpoint /api/search?q=
    if json.as_deref().map(is_not_found).unwrap_or(true) {
        let q_title = if !cl_title.is_empty() { &cl_title } else { title };
        let q_artist = if !cl_artist.is_empty() { &cl_artist } else { artist };
        let search_url = format!(
            "https://lrclib.net/api/search?q={}+{}",
            url_encode(q_title), url_encode(q_artist)
        );
        let (resp_s, log_s) = run_curl_diag(&search_url);
        diag.push_str(&format!("[3] SEARCH ('{}', '{}'): {}\n", q_title, q_artist, log_s));
        json = resp_s;
    }

    let Some(body) = json else {
        return (None, diag);
    };

    if is_not_found(&body) {
        diag.push_str("LRCLIB: track not in database (404)\n");
        return (None, diag);
    }

    // If searching returned an array, find the entry with actual synced lyrics
    let synced_str = if let Some(idx) = body.find("\"syncedLyrics\":\"[").or_else(|| body.find("\"syncedLyrics\": \"[").or_else(|| body.find("\"syncedLyrics\": \""))) {
        extract_json_str(&body[idx..], "syncedLyrics").unwrap_or_default()
    } else {
        extract_json_str(&body, "syncedLyrics").unwrap_or_default()
    };
    let plain_str = extract_json_str(&body, "plainLyrics").unwrap_or_default();

    let synced = if !synced_str.trim().is_empty() {
        parse_lrc(&synced_str)
    } else {
        Vec::new()
    };

    let plain: Vec<String> = if !plain_str.trim().is_empty() {
        plain_str.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    } else {
        Vec::new()
    };

    if synced.is_empty() && plain.is_empty() {
        diag.push_str(&format!(
            "LRCLIB: response has no synced or plain lyrics (body: {})\n",
            body_snippet(&body)
        ));
        (None, diag)
    } else {
        diag.push_str(&format!("OK: {} synced lines, {} plain lines\n", synced.len(), plain.len()));
        (Some((synced, plain)), diag)
    }
}

fn run_worker(hwnd: isize, data: Arc<Mutex<LyricsData>>, rx: Receiver<LyricsCmd>) {
    while let Ok(cmd) = rx.recv() {
        match cmd {
            LyricsCmd::Fetch { title, artist, duration_s } => {
                if title.trim().is_empty() {
                    continue;
                }
                {
                    let mut d = data.lock().unwrap();
                    d.title = title.clone();
                    d.artist = artist.clone();
                    d.loading = true;
                    d.not_found = false;
                    d.synced.clear();
                    d.plain.clear();
                    d.diag.clear();
                }
                notify_ui(hwnd);

                let (res, diag_report) = fetch_lyrics(&title, &artist, duration_s);

                {
                    let mut d = data.lock().unwrap();
                    if d.title == title {
                        d.loading = false;
                        d.diag = diag_report;
                        if let Some((synced, plain)) = res {
                            d.synced = synced;
                            d.plain = plain;
                            d.not_found = false;
                        } else {
                            d.not_found = true;
                        }
                    }
                }
                notify_ui(hwnd);
            }
        }
    }
}
