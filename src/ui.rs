//! Immediate-mode drawing of the pill and the expanded panel. Every frame the
//! visible controls re-register themselves in `hits`, which `App` uses for
//! hover and click handling. All coordinates are logical (DPI-independent).

use crate::app::*;
use crate::gfx::*;
use crate::store::{clip_kind_of, preview, ClipKind};
use crate::sys;
use crate::media::MediaState;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

const BLACK: Color = Color(0.0, 0.0, 0.0, 1.0);
const T1: Color = Color::white(0.96);
const T2: Color = Color::white(0.62);
const T3: Color = Color::white(0.38);
const SURF: Color = Color::white(0.09);
const HOVER: Color = Color::white(0.17);

/// How far the page area sits below the top of the open panel (the tab row is above it).
pub const CONTENT_Y: f32 = 40.0;

pub fn draw(a: &App, w: f32, h: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let t = a.t_expand();
    let rad = a.col_rad() + (36.0 - a.col_rad()) * t;

    // Body. It starts above the window so the top corners are clipped away and
    // the shape hangs flush from the top edge of the screen like a notch.
    // Click squish, heartbeat and hover jiggle nudge it by a pixel or two.
    let beat = a.beat_factor();
    let inset = (a.squish * a.squish * 3.0).max(beat * 2.0);
    let body = Rect::new(inset, -rad, w - 2.0 * inset, h + rad - inset);
    // Ambient soft drop shadow (simulating depth over split-screen windows)
    if t > 0.05 {
        let shadow_a = (0.24 * t).min(0.24);
        g.fill_rrect(
            Rect::new(body.x - 4.0, body.y + 3.0, body.w + 8.0, body.h + 6.0),
            rad + 3.0,
            Color(0.0, 0.0, 0.0, shadow_a * 0.45),
        );
        g.fill_rrect(
            Rect::new(body.x - 1.5, body.y + 1.5, body.w + 3.0, body.h + 3.0),
            rad + 1.5,
            Color(0.0, 0.0, 0.0, shadow_a),
        );
    }

    // Mica Obsidian Body Gradient: rich dark depth instead of dead #000000
    let (top_col, bot_col) = if t > 0.05 {
        (
            Color(0.048, 0.056, 0.075, 1.0),
            Color(0.022, 0.026, 0.035, 1.0),
        )
    } else {
        (
            Color(0.035, 0.040, 0.054, 1.0),
            Color(0.016, 0.019, 0.028, 1.0),
        )
    };
    g.fill_linear_gradient(
        body,
        rad,
        (body.cx(), body.y),
        (body.cx(), body.y + body.h),
        top_col,
        bot_col,
    );

    // Full-notch minimalist album-art backdrop on Media tab (48x48 Gaussian-blurred & normalized)
    if t > 0.15 && a.page == Page::Media && a.mstate.has_track() {
        if let Some(bmp) = &a.art_blur {
            let fade_t = ((t - 0.15) / 0.85).clamp(0.0, 1.0);
            g.draw_bitmap_cover(bmp, body, rad, 0.56 * fade_t);
            g.fill_hgradient_rrect(
                body,
                rad,
                Color(0.03, 0.03, 0.04, 0.88 * fade_t),
                Color(0.03, 0.03, 0.04, 0.70 * fade_t),
                Color(0.03, 0.03, 0.04, 0.44 * fade_t),
            );
        }
    }

    // Dynamic Bioluminescent Ambient Radial Glow (from active Spotify/Media track)
    if a.mstate.has_track() {
        let glow_strength = (0.05 + 0.12 * t).min(0.18);
        g.fill_radial_gradient(
            (body.cx(), body.y + body.h),
            (body.w * 0.55, (body.h * 0.70).max(30.0)),
            a.accent.fade(glow_strength),
            Color(0.0, 0.0, 0.0, 0.0),
        );
    }

    // Dual-Rim Stroke: crisp top/side edge highlight
    let stroke_col = Color::white(0.10 + 0.05 * t);
    g.stroke_rrect(
        Rect::new(body.x + 0.5, -rad, body.w - 1.0, body.h - 0.5),
        rad,
        stroke_col,
        1.0,
    );

    // Accent bottom lip highlight when playing music
    if t > 0.10 && a.page == Page::Media && a.mstate.has_track() {
        let lip_w = (body.w * 0.42).min(220.0);
        let lip_r = Rect::new(body.cx() - lip_w / 2.0, body.y + body.h - 1.5, lip_w, 1.5);
        g.fill_rrect(lip_r, 1.0, a.accent.fade(0.40 * t));
    }
    if beat > 0.01 {
        g.stroke_rrect(body, rad, Color(1.0, 0.4, 0.5, 0.85 * beat), 2.5);
    }
    if a.level > 0.01 && t < 0.05 {
        // music glow: the pill's rim and fill breathe with the output level
        g.fill_rrect(body, rad, a.accent.fade(0.03 + 0.15 * a.level));
        g.stroke_rrect(body, rad, a.accent.fade(0.2 + 0.7 * a.level), 1.0 + 2.2 * a.level);
    }

    if a.alerting() && t < 0.05 {
        let pulse = 0.5 + 0.5 * (a.eq_phase * 0.9).sin();
        // important hints get their own strong colour so they read from the corner of the eye
        let (tint, base) = match a.alert_msg {
            "Meeting" => (Color(0.20, 0.45, 1.0, 1.0), 0.55),
            "Battery low" => (Color(1.0, 0.50, 0.10, 1.0), 0.55),
            "Take a break" => (Color(0.12, 0.72, 0.62, 1.0), 0.50),
            _ => (a.accent, 0.25),
        };
        g.fill_rrect(Rect::new(0.0, -rad, w, h + rad), rad, tint.fade(base + (0.95 - base) * 0.5 * pulse));
    }
    let c_alpha = (1.0 - t * 3.2).clamp(0.0, 1.0);
    let e_alpha = ((t - 0.45) / 0.55).clamp(0.0, 1.0);
    if c_alpha > 0.0 {
        draw_collapsed(a, w, c_alpha);
    }
    if e_alpha > 0.0 {
        draw_expanded(a, e_alpha, hits);
    }
    if let Some(ct) = a.confetti_t() {
        draw_confetti(a, w, h, ct);
    }
}
/// Confetti burst from the pill (or panel) after the focus timer ends: pure
/// functions of time, so there is no particle state to keep.
fn draw_confetti(a: &App, w: f32, h: f32, t: f32) {
    let g = &a.gfx;
    const COLORS: [Color; 6] = [
        Color(1.0, 0.45, 0.5, 1.0),
        Color(1.0, 0.8, 0.3, 1.0),
        Color(0.5, 0.9, 0.6, 1.0),
        Color(0.45, 0.75, 1.0, 1.0),
        Color(0.8, 0.6, 1.0, 1.0),
        Color(1.0, 1.0, 1.0, 1.0),
    ];
    let fade = (1.0 - (t - 2.4).max(0.0) / 0.6).clamp(0.0, 1.0);
    for i in 0..40u32 {
        let r = |k: u32| {
            let mut x = (i + 1).wrapping_mul(2654435761).wrapping_add(k.wrapping_mul(40503));
            x ^= x >> 15;
            x = x.wrapping_mul(2246822519);
            x ^= x >> 13;
            (x % 1000) as f32 / 1000.0
        };
        let x = w * (0.2 + 0.6 * r(1)) + (r(2) - 0.5) * 150.0 * t;
        let y = h * 0.5 - (30.0 + 80.0 * r(3)) * t + 0.5 * 220.0 * t * t;
        if y > h + 6.0 || x < -4.0 || x > w + 4.0 {
            continue;
        }
        let spin = (t * (6.0 + 8.0 * r(4)) + r(5) * 6.0).sin().abs();
        let c = COLORS[(r(6) * 6.0) as usize % 6];
        g.fill_rrect(Rect::new(x, y, 2.0 + 3.0 * spin, 4.0 - 2.0 * spin), 0.5, c.fade(fade));
    }
}


// ------------------------------------------------------------- collapsed ----

fn draw_collapsed(a: &App, w: f32, ca: f32) {
    let g = &a.gfx;
    let f = &g.fonts;
    let m = &a.mstate;
    let ch = a.col_h();
    let timer = a.timer_running();

    if a.alerting() {
        let white = Color(1.0, 1.0, 1.0, ca);
        let amber = Color(1.0, 0.72, 0.2, ca);
        let mut label = match (a.alert_msg, a.alert_start) {
            ("Meeting", Some(start)) if !a.alert_label.is_empty() => {
                let mins = (start - crate::cal::now().0 + 59).div_euclid(60);
                format!("{} {}", a.alert_label, if mins > 0 { format!("{mins}m") } else { "now".to_string() })
            }
            _ => a.alert_msg.to_string(),
        };
        let mut col = white;
        if let Some(sw) = a.alert_swatch {
            let (cx, cy) = (w / 2.0 - 52.0, ch / 2.0);
            g.fill_circle(cx, cy, 7.0, Color::white(0.35 * ca));
            g.fill_circle(cx, cy, 6.0, Color(sw.0, sw.1, sw.2, ca));
        } else if a.alert_msg == "Battery low" {
            col = amber;
            if let Some(s) = sys::battery_info().filter(|b| !b.plugged).and_then(|b| b.secs_left) {
                label = format!("Battery low {}", if s >= 3600 { format!("{}h{:02}m", s / 3600, s % 3600 / 60) } else { format!("{}m", s / 60) });
            }
            g.icon('\u{E850}', Rect::new(w / 2.0 - 66.0, 0.0, 20.0, ch), &f.icon14, amber);
        } else if a.alert_msg == "Meeting" {
            g.icon('\u{E787}', Rect::new(16.0, 0.0, 20.0, ch), &f.icon14, white);
        } else if a.alert_msg == "Look away" {
            // a drawn eye
            let (ex, ey) = (w / 2.0 - 50.0, ch / 2.0);
            g.fill_rrect(Rect::new(ex - 8.0, ey - 5.0, 16.0, 10.0), 5.0, Color(1.0, 1.0, 1.0, ca));
            g.fill_circle(ex, ey, 3.4, Color(0.25, 0.55, 0.9, ca));
            g.fill_circle(ex, ey, 1.5, Color(0.0, 0.0, 0.0, ca));
        } else if a.alert_msg == "Drink water" {
            // a drawn water drop
            let (dx, dy) = (w / 2.0 - 52.0, ch / 2.0 + 1.0);
            g.fill_circle(dx, dy + 2.0, 5.0, Color(0.45, 0.8, 1.0, ca));
            g.fill_poly(&[(dx - 4.4, dy), (dx + 4.4, dy), (dx, dy - 8.0)], Color(0.45, 0.8, 1.0, ca));
        } else {
            g.icon('\u{E916}', Rect::new(w / 2.0 - 58.0, 0.0, 20.0, ch), &f.icon14, white);
        }
        let tx = if a.alert_msg == "Meeting" { 44.0 } else if a.alert_msg == "Battery low" { w / 2.0 - 42.0 } else { w / 2.0 - 34.0 };
        g.text(&label, Rect::new(tx, 0.0, (w - tx - 14.0).max(118.0), ch), &f.body, col, Align::Left);
        return;
    }

    if let (Some(t0), false) = (a.call_since, timer) {
        let mins = t0.elapsed().as_secs() / 60;
        let (cx, cy) = (w / 2.0 - 40.0, ch / 2.0);
        g.fill_circle(cx - 12.0, cy, 3.0, Color(1.0, 0.3, 0.3, ca));
        let muted = a.mic_muted;
        let red = Color(1.0, 0.3, 0.3, ca);
        g.icon('\u{E720}', Rect::new(cx - 6.0, 0.0, 18.0, ch), &f.icon14, if muted { red } else { T1.fade(ca) });
        if muted {
            g.fill_poly(&[(cx - 4.0, cy + 7.0), (cx - 2.0, cy + 8.5), (cx + 10.0, cy - 7.0), (cx + 8.0, cy - 8.5)], red);
        }
        let txt = if a.mic_muted { "Muted".to_string() } else if mins == 0 { "Mic on".to_string() } else { format!("Mic {}m", mins) };
        g.text(&txt, Rect::new(cx + 16.0, 0.0, 80.0, ch), &f.small, T1.fade(ca), Align::Left);
        return;
    }

    if m.has_track() {
        let ar = Rect::new(8.0, (ch - 22.0) / 2.0, 22.0, 22.0);
        match &a.art {
            Some(bmp) => g.draw_bitmap(bmp, ar, 6.0, ca),
            None => {
                g.fill_rrect(ar, 6.0, Color::white(0.14 * ca));
                g.text("\u{266A}", ar, &f.small, T2.fade(ca), Align::Center);
            }
        }
        // equaliser bars on the right
        let bx = w - 10.0 - 20.0;
        draw_bars(a, bx, ch / 2.0, ca);
        let mut right = bx - 8.0;
        if timer {
            let r = Rect::new(right - 50.0, 0.0, 50.0, ch);
            g.text(
                &fmt_time(a.timer_remaining_ms() as f64 / 1000.0),
                r,
                &f.small,
                T1.fade(ca),
                Align::Right,
            );
            right -= 58.0;
        }
        let title = if m.title.is_empty() {
            "Unknown"
        } else {
            &m.title
        };
        let label = if m.artist.is_empty() {
            title.to_string()
        } else {
            format!("{}  \u{00B7}  {}", title, m.artist)
        };
        g.text(
            &label,
            Rect::new(38.0, 0.0, (right - 38.0 - 4.0).max(10.0), ch),
            &f.small,
            T1.fade(ca),
            Align::Left,
        );
    } else if timer {
        g.icon('\u{E916}', Rect::new(w / 2.0 - 36.0, 0.0, 18.0, ch), &f.icon14, T1.fade(ca));
        g.text(
            &fmt_time(a.timer_remaining_ms() as f64 / 1000.0),
            Rect::new(w / 2.0 - 14.0, 0.0, 56.0, ch),
            &f.small,
            T1.fade(ca),
            Align::Left,
        );
    } else {
        let (_, _, _, _, hh, mm, _, _) = sys::local_time();
        let label = if a.cfg.clock_24h {
            format!("{:02}:{:02}", hh, mm)
        } else {
            let (h12, ampm) = match hh {
                0 => (12, "AM"),
                1..=11 => (hh, "AM"),
                12 => (12, "PM"),
                _ => (hh - 12, "PM"),
            };
            format!("{}:{:02} {}", h12, mm, ampm)
        };
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let (_, _, day, wday, ..) = sys::local_time();
        // date | time, centred as a pair; the time is the bold part
        let (dw, tw) = (50.0, if a.cfg.clock_24h { 44.0 } else { 70.0 });
        let glance = a.glance();
        let gw = glance.as_ref().map_or(0.0, |(_, gw)| gw + 16.0);
        let x0 = (w - (dw + 15.0 + tw + gw)) / 2.0;
        g.text(&format!("{} {}", DAYS[(wday as usize).min(6)], day), Rect::new(x0, 0.0, dw, ch), &f.small, T3.fade(ca), Align::Right);
        g.fill_rrect(Rect::new(x0 + dw + 7.0, ch / 2.0 - 7.0, 1.0, 14.0), 0.5, Color::white(0.18 * ca));
        g.text(&label, Rect::new(x0 + dw + 15.0, 0.0, tw, ch), &f.menu, T1.fade(ca), Align::Left);
        if let Some((txt, gwid)) = glance {
            // optional glance: separator, then secondary-colour text (tasks get a small checkbox)
            let sx = x0 + dw + 15.0 + tw + 7.0;
            g.fill_rrect(Rect::new(sx, ch / 2.0 - 7.0, 1.0, 14.0), 0.5, Color::white(0.18 * ca));
            let mut gx = sx + 9.0;
            let kind = a.glance_kind();
            if kind == 1 {
                g.icon('\u{E73A}', Rect::new(gx, 0.0, 16.0, ch), &f.icon14, T2.fade(ca));
                gx += 19.0;
            }
            // the next meeting is dimmer than the other glances
            let gcol = if kind == 4 { Color(0.55, 0.53, 0.49, ca) } else { T2.fade(ca) };
            g.text(&txt, Rect::new(gx, 0.0, gwid, ch), &f.small, gcol, Align::Left);
        }
        if a.cycle_dots() {
            // page dots while cycling: the active page in blue, the others grey
            let active = a.cycle as usize % 4;
            for i in 0..4 {
                let c = if i == active { Color(DEFAULT_ACCENT.0, DEFAULT_ACCENT.1, DEFAULT_ACCENT.2, ca) } else { Color(0.267, 0.267, 0.267, ca) };
                g.fill_circle(w / 2.0 - 12.0 + i as f32 * 8.0, ch - 4.0, 2.0, c);
            }
        } else if a.cfg.day_line {
            let (_, _, _, _, hh, mm, _, _) = sys::local_time();
            if let Some(frac) = crate::app::day_fraction(hh, mm, a.cfg.day_start, a.cfg.day_end) {
                let (x, len, y) = (14.0, (w - 28.0).max(1.0), ch - 5.0);
                g.fill_rrect(Rect::new(x, y, len, 2.0), 1.0, Color(0.15, 0.15, 0.165, ca));
                g.fill_rrect(Rect::new(x, y, (len * frac).max(2.0), 2.0), 1.0, Color(0.55, 0.53, 0.49, ca));
            }
        }
    }

    if timer && a.cfg.idle_focus_bar {
        draw_focus_line(a, w, ch, ca);
    }
    if a.cfg.state_dot && !m.has_track() {
        draw_state_dot(a, ch, ca);
    }
    if let Some(k) = a.peek_k() {
        use crate::buddy::BuddyKind;
        if let Some(kind @ (BuddyKind::Robot | BuddyKind::Cat)) = BuddyKind::from_id(a.cfg.buddy) {
            crate::buddy::draw_peek(g, kind, w - 26.0, ch, k, a.peek_t());
        }
    }
}

/// The state glyph at the left of the idle and timer notch. Shape differs by state, not just colour.
fn draw_state_dot(a: &App, ch: f32, ca: f32) {
    let g = &a.gfx;
    let (cx, cy) = (13.0, ch / 2.0);
    let blue = Color(DEFAULT_ACCENT.0, DEFAULT_ACCENT.1, DEFAULT_ACCENT.2, ca);
    match a.dot_state() {
        DotState::Idle => g.fill_circle(cx, cy, 3.0, blue),
        DotState::Mic | DotState::MicMuted => {
            let c = if a.dot_state() == DotState::MicMuted { Color(1.0, 0.3, 0.3, ca) } else { blue };
            g.fill_circle(cx, cy, 4.2, c);
            g.fill_circle(cx, cy, 2.6, BLACK);
        }
        DotState::Battery => {
            let amber = Color(1.0, 0.72, 0.2, ca);
            g.fill_rrect(Rect::new(cx - 4.0, cy - 4.0, 8.0, 8.0), 1.8, amber);
            g.fill_rrect(Rect::new(cx - 0.55, cy - 2.6, 1.1, 3.2), 0.5, BLACK);
            g.fill_circle(cx, cy + 2.0, 0.6, BLACK);
        }
        DotState::Focus => {
            let done = focus_fraction(a.timer_total_s, a.timer_remaining_ms());
            let col = if a.break_mode { Color(0.12, 0.72, 0.62, ca) } else { blue };
            let steps = 28;
            let pt = |i: usize| {
                let ang = -std::f32::consts::FRAC_PI_2 + i as f32 / steps as f32 * std::f32::consts::TAU;
                (cx + 4.4 * ang.cos(), cy + 4.4 * ang.sin())
            };
            for i in 0..steps {
                g.line(pt(i), pt(i + 1), 1.6, Color(0.2, 0.2, 0.22, ca));
            }
            for i in 0..((done * steps as f32).round() as usize).min(steps) {
                g.line(pt(i), pt(i + 1), 1.8, col);
            }
        }
    }
}

/// How much of a timer session has passed, 0 to 1.
pub fn focus_fraction(total_s: u32, remaining_ms: i64) -> f32 {
    let total = (total_s as f32 * 1000.0).max(1.0);
    (1.0 - remaining_ms as f32 / total).clamp(0.0, 1.0)
}

/// A 2 px line along the inside bottom edge of the pill: how much of the focus session has passed.
fn draw_focus_line(a: &App, w: f32, ch: f32, ca: f32) {
    let g = &a.gfx;
    let done = focus_fraction(a.timer_total_s, a.timer_remaining_ms());
    let (x, len, y) = (14.0, (w - 28.0).max(1.0), ch - 5.0);
    g.fill_rrect(Rect::new(x, y, len, 2.0), 1.0, Color(0.15, 0.15, 0.165, ca));
    if done > 0.0 {
        // the existing blue; breaks use the teal of the break nudge
        let c = if a.break_mode { Color(0.12, 0.72, 0.62, ca) } else { Color(DEFAULT_ACCENT.0, DEFAULT_ACCENT.1, DEFAULT_ACCENT.2, ca) };
        g.fill_rrect(Rect::new(x, y, (len * done).max(2.0), 2.0), 1.0, c);
    }
}

fn draw_bars(a: &App, x: f32, cy: f32, ca: f32) {
    let g = &a.gfx;
    let playing = a.mstate.playing;
    let col = a.accent.fade(ca * if playing { 1.0 } else { 0.45 });
    for i in 0..4 {
        let hgt = if playing && a.cfg.eq_animation {
            4.0 + 10.0 * (0.5 + 0.5 * (a.eq_phase + i as f32 * 1.7).sin())
        } else if playing {
            [9.0, 13.0, 8.0, 11.0][i]
        } else {
            [5.0, 8.0, 6.0, 4.0][i]
        };
        let bx = x + i as f32 * 5.5;
        g.fill_rrect(Rect::new(bx, cy - hgt * 0.5, 3.0, hgt), 1.5, col);
    }
}

// -------------------------------------------------------------- expanded ----

fn hot(a: &App, act: Act) -> bool {
    a.hot == Some(act)
}

/// How hovered a control is, 0..1 (eases in and out instead of snapping).
fn hot_k(a: &App, act: Act) -> f32 {
    a.hover.iter().find(|(x, _)| *x == act).map_or(0.0, |(_, v)| *v)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t, a.3 + (b.3 - a.3) * t)
}

/// The hover squash of the collapsed pill, same keyframes as the website's notch:
/// wide and short, then narrow and tall, then back. `jiggle` runs 1 -> 0.
pub fn squash(jiggle: f32) -> (f32, f32) {
    let p = 1.0 - jiggle.clamp(0.0, 1.0);
    let (a, b, t) = if p < 0.3 {
        ((1.0, 1.0), (1.05, 0.92), p / 0.3)
    } else if p < 0.6 {
        ((1.05, 0.92), (0.98, 1.04), (p - 0.3) / 0.3)
    } else {
        ((0.98, 1.04), (1.0, 1.0), (p - 0.6) / 0.4)
    };
    let k = t * t * (3.0 - 2.0 * t);
    (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
}

const TAB_LABELS: [&str; 8] = [
    "Media",
    "Apps",
    "Shelf",
    "Clipboard",
    "Today",
    "Stats",
    "Controls",
    "Power",
];

/// Where each tab sits in the top row, in the same order as `PAGES`.
pub fn tab_rects() -> Vec<Rect> {
    // rough text width: narrow letters count less, so the gaps between tabs look even
    let text_w = |s: &str| -> f32 {
        s.chars().map(|c| match c { 'i' | 'l' | 't' | 'f' | 'j' | 'r' | 'I' => 3.4, 'm' | 'w' | 'M' | 'W' => 9.6, _ => 6.7 }).sum()
    };
    let widths: Vec<f32> = TAB_LABELS.iter().map(|l| text_w(l) + 16.0).collect();
    let total: f32 = widths.iter().sum();
    let (left, right) = (46.0, EXP_W - 46.0);
    let gap = ((right - left - total) / (TAB_LABELS.len() as f32 - 1.0)).clamp(2.0, 12.0);
    let used = total + gap * (TAB_LABELS.len() as f32 - 1.0);
    let mut x = left + (right - left - used) / 2.0;
    widths
        .iter()
        .map(|w| {
            let r = Rect::new(x, 8.0, *w, 28.0);
            x += w + gap;
            r
        })
        .collect()
}

fn draw_expanded(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;

    // top row: pin, labelled tabs, collapse. The pages sit below it.
    let pin = Rect::new(12.0, 8.0, 28.0, 28.0);
    hits.push(Hit { r: pin, act: Act::Pin });
    let pc = if a.pinned { a.accent } else if hot(a, Act::Pin) { T1 } else { T3 };
    g.icon('\u{E718}', pin, &f.icon14, pc.fade(ca));

    let chev = Rect::new(EXP_W - 40.0, 8.0, 28.0, 28.0);
    hits.push(Hit { r: chev, act: Act::Collapse });
    g.icon('\u{E70E}', chev, &f.icon14, (if hot(a, Act::Collapse) { T1 } else { T3 }).fade(ca));

    if a.page == Page::Controls && (a.controls_display || a.controls_sound || a.controls_network || a.controls_power) {
        let back_act = if a.controls_sound {
            Act::SoundSub(false)
        } else if a.controls_network {
            Act::NetSub(false)
        } else if a.controls_power {
            Act::PowerSub(false)
        } else {
            Act::DisplaySub(false)
        };
        let back_r = Rect::new(44.0, 10.0, 84.0, 24.0);
        hits.push(Hit { r: back_r, act: back_act });
        g.fill_rrect(back_r, 12.0, Color::white(if hot(a, back_act) { 0.16 } else { 0.08 } * ca));
        g.text("\u{2039} Controls", back_r, &f.tiny, T1.fade(ca), Align::Center);

        let sub_title = if a.controls_sound {
            let pct = (a.volume * 100.0).round() as u32;
            format!("Sound  \u{00B7}  {}%", pct)
        } else if a.controls_network {
            let conn = sys::WIFI.lock().ok().and_then(|w| w.connected.clone());
            match conn {
                Some(s) => format!("Network  \u{00B7}  {}", s),
                None if a.radios.wifi.unwrap_or(false) => "Network  \u{00B7}  Wi-Fi".to_string(),
                None => "Network  \u{00B7}  Desconectado".to_string(),
            }
        } else if a.controls_power {
            if let Some(b) = sys::battery_info() {
                format!("Power & Battery  \u{00B7}  {}%", b.percent)
            } else {
                "Power & Battery  \u{00B7}  CA".to_string()
            }
        } else if a.disp_info.width > 0 {
            format!("Display  \u{00B7}  {}x{}", a.disp_info.width, a.disp_info.height)
        } else {
            "Display".to_string()
        };
        g.text(&sub_title, Rect::new(138.0, 10.0, 280.0, 24.0), &f.small, T1.fade(ca), Align::Left);

        let adv_idx = if a.controls_sound { 1 } else if a.controls_network { 2 } else if a.controls_power { 3 } else { 0 };
        let adv_act = Act::OpenSettings(adv_idx);
        let adv_r = Rect::new(EXP_W - 130.0, 10.0, 84.0, 24.0);
        hits.push(Hit { r: adv_r, act: adv_act });
        g.fill_rrect(adv_r, 12.0, Color::white(if hot(a, adv_act) { 0.14 } else { 0.06 } * ca));
        g.text("\u{2699} Avanzado", adv_r, &f.tiny, T2.fade(ca), Align::Center);
    } else {
        // the active-tab highlight slides from tab to tab; each label takes the accent
        // colour in proportion to how much of the highlight is behind it
        let rects = tab_rects();
        let pill = Rect::new(a.tab_x, 8.0, a.tab_w, 28.0);
        g.fill_rrect(pill, 14.0, a.accent.fade(0.20 * ca));
        for (i, p) in PAGES.iter().enumerate() {
            let r = rects[i];
            let act = Act::Tab(*p);
            hits.push(Hit { r, act });
            let k = hot_k(a, act);
            if a.page != *p {
                g.fill_rrect(r, 14.0, Color::white(0.07 * k * ca));
            }
            let covered = ((pill.x + pill.w).min(r.x + r.w) - pill.x.max(r.x)).max(0.0) / r.w;
            let col = mix(mix(T3, T2, k), a.accent, covered);
            g.text(TAB_LABELS[i], r, &f.small, col.fade(ca), Align::Center);
        }
    }

    // the page itself, moved below the tab row; its hit boxes move with it
    let start = hits.len();
    let draw_page = |p: Page, ca: f32, hits: &mut Vec<Hit>| match p {
        Page::Media => page_media(a, ca, hits),
        Page::Controls => page_controls(a, ca, hits),
        Page::Clipboard => page_clipboard(a, ca, hits),
        Page::Apps => page_apps(a, ca, hits),
        Page::Shelf => page_shelf(a, ca, hits),
        Page::Tasks => page_tasks(a, ca, hits),
        Page::Stats => page_stats(a, ca),
        Page::Power => page_power(a, ca, hits),
        Page::Game => {
            let (ox, oy) = ((EXP_W - crate::game::W) / 2.0, 14.0);
            if a.hub.is_playing() {
                hits.push(Hit { r: Rect::new(ox, oy, crate::game::W, crate::game::H), act: Act::GameClick });
                a.hub.draw(g, ox, oy, ca);
                let r = Rect::new(ox + crate::game::W / 2.0 - 36.0, oy + 3.0, 72.0, 18.0);
                hits.push(Hit { r, act: Act::GameBack });
                g.fill_rrect(r, 9.0, (if hot(a, Act::GameBack) { HOVER } else { Color(0.0, 0.0, 0.0, 0.35) }).fade(ca));
                g.text("\u{2039} Games", r, &f.tiny, T1.fade(ca), Align::Center);
            } else {
                let hot_tile = (0..4).find(|i| hot(a, Act::GamePick(*i)));
                a.hub.draw_hub(g, ox, oy, ca, hot_tile);
                for (i, r) in crate::games::Hub::tiles(ox, oy).iter().enumerate() {
                    hits.push(Hit { r: *r, act: Act::GamePick(i) });
                }
            }
        }
    };
    if a.page_t < 1.0 {
        // cross-fade: the old page drifts up and fades out (not clickable), the new one rises in
        let k = 1.0 - (1.0 - a.page_t).powi(3);
        let mut gone = Vec::new();
        g.shifted(0.0, CONTENT_Y - 6.0 * k, || draw_page(a.prev_page, ca * (1.0 - k), &mut gone));
        g.shifted(0.0, CONTENT_Y + 8.0 * (1.0 - k), || draw_page(a.page, ca * k, hits));
    } else {
        g.shifted(0.0, CONTENT_Y, || draw_page(a.page, ca, hits));
    }
    for h in &mut hits[start..] {
        h.r.y += CONTENT_Y;
    }
}

// ----------------------------------------------------------------- media ----

fn page_media(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let loading = a.skip_loading();
    let m = loading.map_or(&a.mstate, |s| &s.snap);
    let art = loading.map_or(&a.art, |s| &s.art);

    draw_lyrics_view(a, ca, hits, m, art, loading);
}



// -------------------------------------------------------------- controls ----

/// One rounded tile: round icon, title, small state line. `on` fills it with the accent.
#[allow(clippy::too_many_arguments)]
fn tile(a: &App, ca: f32, hits: &mut Vec<Hit>, r: Rect, act: Act, glyph: char, title: &str, sub: &str, on: bool) {
    let g = &a.gfx;
    let f = &g.fonts;
    hits.push(Hit { r, act });
    let hovered = hot(a, act);
    let bg = if on { a.accent } else if hovered { HOVER } else { SURF };
    g.fill_rrect(r, 18.0, bg.fade(ca));
    if on && hovered {
        g.fill_rrect(r, 18.0, Color::white(0.10 * ca));
    }
    let ic = Rect::new(r.x + 12.0, r.y + (r.h - 34.0) / 2.0, 34.0, 34.0);
    let tint = match glyph { '\u{E722}' => Color(0.98, 0.45, 0.55, 1.0), '\u{E7F4}' => C_MEM, '\u{E767}' => C_UP, '\u{E774}' => C_CPU, '\u{E83F}' => C_BAT, _ => T1 };
    g.fill_circle(ic.cx(), ic.cy(), 17.0, (if on { Color(0.0, 0.0, 0.0, 0.14) } else { tint.fade(0.16) }).fade(ca));
    g.icon(glyph, ic, &f.icon14, (if on { BLACK } else { tint }).fade(ca));
    let (tc, sc) = if on { (BLACK, Color(0.0, 0.0, 0.0, 0.65)) } else { (T1, T3) };
    // title and state line stacked, centred beside the icon
    let ty = r.y + (r.h - 44.0) / 2.0;
    g.text(title, Rect::new(r.x + 56.0, ty, r.w - 64.0, 22.0), &f.body, tc.fade(ca), Align::Left);
    g.text(sub, Rect::new(r.x + 56.0, ty + 24.0, r.w - 64.0, 18.0), &f.tiny, sc.fade(ca), Align::Left);
}

fn page_controls(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    if a.controls_display {
        page_controls_display(a, ca, hits);
        return;
    }
    if a.controls_sound {
        page_controls_sound(a, ca, hits);
        return;
    }
    if a.controls_network {
        page_controls_network(a, ca, hits);
        return;
    }
    if a.controls_power {
        page_controls_power(a, ca, hits);
        return;
    }
    // Wi-Fi, Bluetooth, sound and brightness live in the top bar and Windows' own
    // quick settings, so this page is shortcuts to the screenshot tool and the
    // Settings pages people actually go looking for.
    let (w, h, gap) = (270.0, 54.0, 12.0);
    let (x0, y0) = (24.0, 6.0);
    let at = |col: f32, row: f32| Rect::new(x0 + col * (w + gap), y0 + row * (h + 8.0), w, h);
    tile(a, ca, hits, at(0.0, 0.0), Act::Quick(2), '\u{E722}', "Screenshot", "Snip a region", false);
    tile(a, ca, hits, at(1.0, 0.0), Act::DisplaySub(true), '\u{E7F4}', "Display", "Brillo, luz nocturna, Hz, monitores", false);
    tile(a, ca, hits, at(0.0, 1.0), Act::SoundSub(true), '\u{E767}', "Sound", "Perilla, salidas, mic, mixer de apps", false);
    tile(a, ca, hits, at(1.0, 1.0), Act::NetSub(true), '\u{E774}', "Network", "Latencia, IP, redes Wi-Fi", false);
    tile(a, ca, hits, at(0.0, 2.0), Act::PowerSub(true), '\u{E83F}', "Power & battery", "Bater\u{00ED}a, plan de energ\u{00ED}a, tiempos", false);
    tile(a, ca, hits, at(1.0, 2.0), Act::OpenSettings(4), '\u{E713}', "All settings", "Open Windows Settings", false);
}

fn page_controls_power(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    let batt = sys::battery_info();
    let pct = batt.as_ref().map(|b| b.percent as u32).unwrap_or(100);
    let charging = batt.as_ref().map(|b| b.charging).unwrap_or(false);
    let plugged = batt.as_ref().map(|b| b.plugged).unwrap_or(true);

    let tank_col = if charging || plugged {
        Color(0.22, 0.74, 0.97, 1.0)
    } else if pct <= 20 {
        Color(0.98, 0.38, 0.45, 1.0)
    } else if pct <= 45 {
        Color(0.98, 0.72, 0.22, 1.0)
    } else {
        Color(0.20, 0.84, 0.60, 1.0)
    };
    let amber = Color(0.98, 0.74, 0.22, 1.0);

    // Ambient energy glow
    g.fill_radial_gradient(
        (145.0, 110.0),
        (210.0, 130.0),
        tank_col.fade(0.18 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );
    g.fill_radial_gradient(
        (450.0, 95.0),
        (190.0, 120.0),
        amber.fade(0.12 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );

    // Left Card: Vertical Liquid Battery Tank (Propuesta 2)
    let left_r = Rect::new(24.0, 10.0, 266.0, 166.0);
    g.fill_rrect(left_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(left_r, 12.0, Color::white(0.10 * ca), 1.0);

    // 0-100 scale ticks
    for (idx, lbl) in [(0, "100-"), (1, "60-"), (2, "20-"), (3, "0-")] {
        let ty = left_r.y + 22.0 + idx as f32 * 36.0;
        g.text(lbl, Rect::new(left_r.x + 8.0, ty, 28.0, 14.0), &f.tiny, Color::white(0.32 * ca), Align::Right);
    }

    // Battery cap + vertical tank
    let tank_x = left_r.x + 44.0;
    let tank_y = left_r.y + 24.0;
    let tank_w = 50.0;
    let tank_h = 120.0;
    g.fill_rrect(Rect::new(tank_x + 15.0, tank_y - 5.0, 20.0, 5.0), 2.5, Color::white(0.28 * ca));
    let tank_r = Rect::new(tank_x, tank_y, tank_w, tank_h);
    g.fill_rrect(tank_r, 10.0, Color(0.03, 0.04, 0.06, 0.85 * ca));
    g.stroke_rrect(tank_r, 10.0, Color::white(0.22 * ca), 1.5);

    let frac = (pct as f32 / 100.0).clamp(0.06, 1.0);
    let fill_h = (tank_h - 6.0) * frac;
    let fill_r = Rect::new(tank_x + 3.0, tank_y + tank_h - 3.0 - fill_h, tank_w - 6.0, fill_h);
    g.fill_linear_gradient(
        fill_r,
        7.0,
        (fill_r.cx(), fill_r.y),
        (fill_r.cx(), fill_r.y + fill_r.h),
        tank_col.fade(0.95 * ca),
        tank_col.fade(0.55 * ca),
    );

    // Big dot-matrix percentage + status on the right of the tank
    let info_x = tank_x + tank_w + 18.0;
    g.text("BATTERY POWER", Rect::new(info_x, left_r.y + 22.0, 140.0, 14.0), &f.tiny, tank_col.fade(0.80 * ca), Align::Left);
    let pct_str = format!("{}", pct);
    let (dr, ds) = if pct_str.len() >= 3 { (1.35, 3.1) } else { (1.7, 4.0) };
    g.draw_dot_digits(&pct_str, Rect::new(info_x, left_r.y + 44.0, 72.0, 40.0), dr, ds, Color::white(0.98 * ca));
    g.text("%", Rect::new(info_x + 76.0, left_r.y + 58.0, 20.0, 20.0), &f.body, T2.fade(ca), Align::Left);

    let state_lbl = if charging {
        "\u{26A1} Cargando"
    } else if plugged {
        "\u{26A1} Conectado (CA)"
    } else {
        "En bater\u{00ED}a"
    };
    g.text(state_lbl, Rect::new(info_x, left_r.y + 98.0, 140.0, 16.0), &f.small, T1.fade(ca), Align::Left);
    let time_lbl = match batt.and_then(|b| b.secs_left) {
        Some(s) if s > 0 => {
            let h = s / 3600;
            let m = (s % 3600) / 60;
            if h > 0 { format!("{}h {}m rest.", h, m) } else { format!("{}m rest.", m) }
        }
        _ if plugged => "Energ\u{00ED}a externa".to_string(),
        _ => "Calculando...".to_string(),
    };
    g.text(&time_lbl, Rect::new(info_x, left_r.y + 118.0, 140.0, 14.0), &f.tiny, T2.fade(ca), Align::Left);

    // Right Card: Energy Control Circular Modes + Pantalla/Suspender Selects (Propuesta 3)
    let right_r = Rect::new(302.0, 10.0, 274.0, 166.0);
    g.fill_rrect(right_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(right_r, 12.0, Color::white(0.10 * ca), 1.0);
    g.text("ENERGY CONTROL", Rect::new(right_r.x + 12.0, right_r.y + 12.0, 160.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);

    let plans: [(u8, char, &str); 3] = [
        (0, '\u{E8BE}', "Ahorro"),
        (1, '\u{E706}', "Normal"),
        (2, '\u{E945}', "Max"),
    ];
    let circle_y = right_r.y + 56.0;
    for (i, (pid, glyph, label)) in plans.iter().enumerate() {
        let cx = right_r.x + 48.0 + i as f32 * 88.0;
        let cr = Rect::new(cx - 24.0, circle_y - 24.0, 48.0, 62.0);
        let act = Act::PowerSetPlan(*pid);
        hits.push(Hit { r: cr, act });
        let selected = a.power_plan == *pid;
        let h_on = hot(a, act);

        let circ_r = Rect::new(cx - 19.0, circle_y - 19.0, 38.0, 38.0);
        g.fill_rrect(
            circ_r,
            19.0,
            if selected { amber.fade(0.18 * ca) } else { Color::white((if h_on { 0.12 } else { 0.05 }) * ca) },
        );
        g.stroke_rrect(
            circ_r,
            19.0,
            if selected { amber.fade(0.85 * ca) } else { Color::white(0.10 * ca) },
            if selected { 1.6 } else { 1.0 },
        );
        g.icon(*glyph, circ_r, &f.icon18, if selected { amber.fade(ca) } else { T2.fade(ca) });
        g.text(
            label,
            Rect::new(cx - 32.0, circle_y + 23.0, 64.0, 14.0),
            &f.tiny,
            if selected { amber.fade(ca) } else { T2.fade(ca) },
            Align::Center,
        );
    }

    // Bottom 2 select tiles: Pantalla & Suspender
    let fmt_min = |m: u32| -> String {
        if m == 0 { "Nunca \u{25BE}".to_string() } else { format!("{}m \u{25BE}", m) }
    };
    let scr_tile = Rect::new(right_r.x + 12.0, right_r.y + 106.0, 121.0, 48.0);
    let slp_tile = Rect::new(right_r.x + 141.0, right_r.y + 106.0, 121.0, 48.0);
    for (kind, tr, title, val) in [
        (0u8, scr_tile, "Pantalla", fmt_min(a.power_screen_min)),
        (1u8, slp_tile, "Suspender", fmt_min(a.power_sleep_min)),
    ] {
        let act = Act::PowerToggleDropdown(kind);
        let open = a.power_dropdown == Some(kind);
        hits.push(Hit { r: tr, act });
        g.fill_rrect(tr, 8.0, Color::white((if open || hot(a, act) { 0.12 } else { 0.05 }) * ca));
        g.stroke_rrect(tr, 8.0, if open { amber.fade(0.55 * ca) } else { Color::white(0.08 * ca) }, 1.0);
        g.text(title, Rect::new(tr.x + 9.0, tr.y + 7.0, tr.w - 18.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
        g.text(&val, Rect::new(tr.x + 9.0, tr.y + 23.0, tr.w - 18.0, 18.0), &f.small, T1.fade(ca), Align::Left);
    }

    // Dropdown overlay for Pantalla / Suspender timeouts
    if let Some(kind) = a.power_dropdown {
        let opts: [u32; 5] = [1, 5, 15, 30, 0];
        let anchor = if kind == 0 { scr_tile } else { slp_tile };
        let cur_val = if kind == 0 { a.power_screen_min } else { a.power_sleep_min };
        let row_h = 24.0;
        let menu_w = 121.0;
        let menu_h = opts.len() as f32 * row_h + 8.0;
        let menu_r = Rect::new(anchor.x, (anchor.y - menu_h - 4.0).max(4.0), menu_w, menu_h);
        g.fill_rrect(menu_r, 10.0, Color(0.08, 0.09, 0.12, 0.97 * ca));
        g.stroke_rrect(menu_r, 10.0, Color::white(0.16 * ca), 1.0);
        for (i, &m) in opts.iter().enumerate() {
            let rr = Rect::new(menu_r.x + 4.0, menu_r.y + 4.0 + i as f32 * row_h, menu_w - 8.0, row_h);
            let act = if kind == 0 { Act::PowerSetScreenMin(m) } else { Act::PowerSetSleepMin(m) };
            let selected = cur_val == m;
            hits.push(Hit { r: rr, act });
            if selected || hot(a, act) {
                g.fill_rrect(rr, 6.0, Color::white((if selected { 0.14 } else { 0.08 }) * ca));
            }
            let lbl = if m == 0 { "Nunca".to_string() } else { format!("{} min", m) };
            g.text(&lbl, Rect::new(rr.x + 8.0, rr.y, rr.w - 24.0, rr.h), &f.tiny, if selected { Color::white(ca) } else { T2.fade(ca) }, Align::Left);
            if selected {
                g.text("\u{25CF}", Rect::new(rr.x + rr.w - 18.0, rr.y, 12.0, rr.h), &f.tiny, amber.fade(ca), Align::Center);
            }
        }
    }
}

fn page_controls_network(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    let em = Color(0.20, 0.84, 0.60, 1.0);
    let sky = Color(0.22, 0.74, 0.97, 1.0);

    // Ambient network glow
    g.fill_radial_gradient(
        (160.0, 95.0),
        (220.0, 130.0),
        sky.fade(0.16 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );
    g.fill_radial_gradient(
        (450.0, 95.0),
        (200.0, 120.0),
        em.fade(0.13 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );

    // Left Card: Live Latency Monitor + 8-Bar Pulse + Wi-Fi Toggle & Copyable IP
    let left_r = Rect::new(24.0, 10.0, 266.0, 166.0);
    g.fill_rrect(left_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(left_r, 12.0, Color::white(0.10 * ca), 1.0);

    let (ping_ms, ping_hist) = sys::NET_PING
        .lock()
        .map(|p| (p.0, p.1.clone()))
        .unwrap_or((None, Vec::new()));

    g.text("Ping en vivo", Rect::new(left_r.x + 14.0, left_r.y + 12.0, 140.0, 18.0), &f.body, T1.fade(ca), Align::Left);
    let ping_sub = match ping_ms {
        Some(ms) if ms < 60 => "1.1.1.1 \u{00B7} Estable",
        Some(_) => "1.1.1.1 \u{00B7} Lento",
        None => "Sin respuesta",
    };
    g.text(ping_sub, Rect::new(left_r.x + 14.0, left_r.y + 31.0, 140.0, 14.0), &f.tiny, T2.fade(ca), Align::Left);

    if let Some(ms) = ping_ms {
        let ms_str = format!("{}", ms.min(999));
        let (dr, ds) = if ms_str.len() >= 3 { (1.1, 2.5) } else { (1.35, 3.2) };
        g.draw_dot_digits(&ms_str, Rect::new(left_r.x + left_r.w - 78.0, left_r.y + 12.0, 44.0, 28.0), dr, ds, sky.fade(ca));
        g.text("ms", Rect::new(left_r.x + left_r.w - 34.0, left_r.y + 22.0, 22.0, 14.0), &f.tiny, T2.fade(ca), Align::Left);
    } else {
        g.text("-- ms", Rect::new(left_r.x + left_r.w - 64.0, left_r.y + 16.0, 50.0, 18.0), &f.small, T3.fade(ca), Align::Right);
    }

    // 8-bar latency pulse graph
    let bar_x0 = left_r.x + 14.0;
    let bar_y_bot = left_r.y + 98.0;
    let bar_w = 24.0;
    let bar_gap = 6.5;
    for i in 0..8 {
        let val = ping_hist.iter().rev().nth(7 - i).copied().unwrap_or(0);
        let frac = if val == 0 {
            0.18
        } else {
            (1.0 - (val as f32 / 180.0)).clamp(0.25, 1.0)
        };
        let bh = 38.0 * frac;
        let br = Rect::new(bar_x0 + i as f32 * (bar_w + bar_gap), bar_y_bot - bh, bar_w, bh);
        let col = if val == 0 {
            Color::white(0.08 * ca)
        } else if val < 50 {
            em.fade(0.85 * ca)
        } else if val < 110 {
            sky.fade(0.85 * ca)
        } else {
            Color(0.98, 0.72, 0.24, 0.85 * ca)
        };
        g.fill_rrect(br, 3.0, col);
    }

    // Bottom 2 tiles: Wi-Fi ON/OFF + Copyable Local IP
    let wifi_tile = Rect::new(left_r.x + 12.0, left_r.y + 114.0, 114.0, 40.0);
    let wifi_on = a.radios.wifi.unwrap_or(false);
    hits.push(Hit { r: wifi_tile, act: Act::NetToggleWifi });
    let w_hot = hot(a, Act::NetToggleWifi);
    g.fill_rrect(
        wifi_tile,
        8.0,
        if wifi_on { em.fade((if w_hot { 0.22 } else { 0.14 }) * ca) } else { Color::white((if w_hot { 0.12 } else { 0.05 }) * ca) },
    );
    g.stroke_rrect(wifi_tile, 8.0, if wifi_on { em.fade(0.45 * ca) } else { Color::white(0.08 * ca) }, 1.0);
    g.text("Wi-Fi", Rect::new(wifi_tile.x + 10.0, wifi_tile.y, 50.0, wifi_tile.h), &f.small, T1.fade(ca), Align::Left);
    g.text(
        if wifi_on { "ON" } else { "OFF" },
        Rect::new(wifi_tile.x + wifi_tile.w - 42.0, wifi_tile.y, 32.0, wifi_tile.h),
        &f.tiny,
        if wifi_on { em.fade(ca) } else { T3.fade(ca) },
        Align::Right,
    );

    let ip_tile = Rect::new(left_r.x + 134.0, left_r.y + 114.0, 120.0, 40.0);
    hits.push(Hit { r: ip_tile, act: Act::NetCopyIp });
    let ip_hot = hot(a, Act::NetCopyIp);
    g.fill_rrect(ip_tile, 8.0, Color::white((if ip_hot { 0.12 } else { 0.05 }) * ca));
    g.stroke_rrect(ip_tile, 8.0, Color::white(0.08 * ca), 1.0);
    g.text("IP Local", Rect::new(ip_tile.x + 8.0, ip_tile.y + 4.0, ip_tile.w - 16.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
    let ip_lbl = if a.net_ip.is_empty() { "..." } else { a.net_ip.as_str() };
    g.text(ip_lbl, Rect::new(ip_tile.x + 8.0, ip_tile.y + 19.0, ip_tile.w - 16.0, 16.0), &f.tiny, T1.fade(ca), Align::Left);

    // Right Card: Scrollable Wi-Fi Networks + Inline Password Entry
    let right_r = Rect::new(302.0, 10.0, 274.0, 166.0);
    g.fill_rrect(right_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(right_r, 12.0, Color::white(0.10 * ca), 1.0);

    if let Some((ref ssid, _)) = a.entry_wifi {
        // Inline Wi-Fi password input
        g.text("CONECTAR A RED", Rect::new(right_r.x + 12.0, right_r.y + 12.0, right_r.w - 24.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
        g.text(ssid, Rect::new(right_r.x + 12.0, right_r.y + 28.0, right_r.w - 24.0, 18.0), &f.body, T1.fade(ca), Align::Left);

        let box_r = Rect::new(right_r.x + 12.0, right_r.y + 58.0, right_r.w - 24.0, 34.0);
        g.fill_rrect(box_r, 8.0, Color(0.05, 0.06, 0.08, 0.90 * ca));
        g.stroke_rrect(box_r, 8.0, sky.fade(0.65 * ca), 1.0);
        let typed_len = a.entering.as_ref().map(|b| String::from_utf16_lossy(b).chars().count()).unwrap_or(0);
        let masked = if typed_len == 0 {
            "Escrib\u{00ED} la contrase\u{00F1}a...".to_string()
        } else {
            "\u{2022}".repeat(typed_len)
        };
        g.text(
            &masked,
            Rect::new(box_r.x + 10.0, box_r.y, box_r.w - 20.0, box_r.h),
            &f.small,
            if typed_len == 0 { T3.fade(ca) } else { T1.fade(ca) },
            Align::Left,
        );

        let ok_r = Rect::new(right_r.x + 12.0, right_r.y + 114.0, 120.0, 34.0);
        let cancel_r = Rect::new(right_r.x + 142.0, right_r.y + 114.0, 120.0, 34.0);
        hits.push(Hit { r: ok_r, act: Act::NetJoinCommit });
        hits.push(Hit { r: cancel_r, act: Act::NetJoinCancel });
        g.fill_rrect(ok_r, 8.0, em.fade((if hot(a, Act::NetJoinCommit) { 0.34 } else { 0.22 }) * ca));
        g.stroke_rrect(ok_r, 8.0, em.fade(0.50 * ca), 1.0);
        g.text("Conectar", ok_r, &f.small, Color::white(0.96 * ca), Align::Center);

        g.fill_rrect(cancel_r, 8.0, Color::white((if hot(a, Act::NetJoinCancel) { 0.14 } else { 0.06 }) * ca));
        g.text("Cancelar", cancel_r, &f.small, T2.fade(ca), Align::Center);
    } else {
        g.text("REDES DISPONIBLES", Rect::new(right_r.x + 12.0, right_r.y + 12.0, 150.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
        let scan_r = Rect::new(right_r.x + right_r.w - 86.0, right_r.y + 8.0, 74.0, 22.0);
        hits.push(Hit { r: scan_r, act: Act::NetScan });
        g.fill_rrect(scan_r, 6.0, Color::white(if hot(a, Act::NetScan) { 0.14 } else { 0.06 } * ca));
        g.text("\u{21BB} Escanear", scan_r, &f.tiny, sky.fade(ca), Align::Center);

        let w_guard = sys::WIFI.lock().unwrap();
        let nets = w_guard.nets.clone();
        let connected = w_guard.connected.clone();
        let busy = w_guard.busy.clone();
        drop(w_guard);

        let list_r = Rect::new(right_r.x + 8.0, right_r.y + 34.0, right_r.w - 16.0, 122.0);
        if nets.is_empty() {
            let msg = if a.radios.wifi.unwrap_or(false) { "Buscando redes..." } else { "Wi-Fi desactivado" };
            g.text(msg, list_r, &f.tiny, T3.fade(ca), Align::Center);
        } else {
            let row_h = 28.0;
            let row_gap = 2.0;
            let step = row_h + row_gap;
            let total_h = nets.len() as f32 * step;

            g.with_clip(list_r, || {
                for (i, net) in nets.iter().enumerate() {
                    let ry = list_r.y + i as f32 * step - a.net_scroll;
                    if ry + row_h < list_r.y || ry > list_r.y + list_r.h {
                        continue;
                    }
                    let is_conn = connected.as_deref() == Some(&net.ssid);
                    let rr = Rect::new(list_r.x + 2.0, ry, list_r.w - 10.0, row_h);
                    let act = Act::NetPickWifi(i);
                    let hit_top = ry.max(list_r.y);
                    let hit_bot = (ry + row_h).min(list_r.y + list_r.h);
                    if hit_bot > hit_top {
                        hits.push(Hit { r: Rect::new(rr.x, hit_top, rr.w, hit_bot - hit_top), act });
                    }
                    let h_on = hot(a, act);
                    g.fill_rrect(
                        rr,
                        7.0,
                        Color::white((if is_conn { 0.14 } else if h_on { 0.09 } else { 0.03 }) * ca),
                    );
                    if is_conn {
                        g.stroke_rrect(rr, 7.0, em.fade(0.35 * ca), 1.0);
                    }

                    let prefix = if is_conn {
                        "\u{25CF} "
                    } else if !net.saved && !net.auth.eq_ignore_ascii_case("open") {
                        "\u{E72E} "
                    } else {
                        ""
                    };
                    let title = format!("{}{}", prefix, net.ssid);
                    g.text(
                        &title,
                        Rect::new(rr.x + 8.0, rr.y, rr.w - 58.0, rr.h),
                        &f.tiny,
                        if is_conn { Color::white(0.98 * ca) } else { T2.fade(ca) },
                        Align::Left,
                    );
                    let status = if busy.as_deref() == Some(&net.ssid) {
                        "...".to_string()
                    } else {
                        format!("{}%", net.signal)
                    };
                    g.text(
                        &status,
                        Rect::new(rr.x + rr.w - 46.0, rr.y, 38.0, rr.h),
                        &f.tiny,
                        if is_conn { em.fade(ca) } else { T3.fade(ca) },
                        Align::Right,
                    );
                }
            });

            if total_h > list_r.h {
                let sb_x = list_r.x + list_r.w - 4.0;
                g.fill_rrect(Rect::new(sb_x, list_r.y, 3.0, list_r.h), 1.5, Color::white(0.05 * ca));
                let bar_h = ((list_r.h / total_h) * list_r.h).max(16.0);
                let max_sc = total_h - list_r.h;
                let frac = if max_sc > 0.0 { (a.net_scroll / max_sc).clamp(0.0, 1.0) } else { 0.0 };
                let bar_y = list_r.y + frac * (list_r.h - bar_h);
                g.fill_rrect(Rect::new(sb_x, bar_y, 3.0, bar_h), 1.5, Color::white(0.28 * ca));
            }
        }
    }
}

fn page_controls_sound(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    let violet = Color(0.65, 0.55, 0.98, 1.0);
    let em = Color(0.20, 0.84, 0.60, 1.0);

    // Ambient studio glow
    g.fill_radial_gradient(
        (170.0, 90.0),
        (230.0, 130.0),
        violet.fade(0.18 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );
    g.fill_radial_gradient(
        (470.0, 105.0),
        (190.0, 120.0),
        em.fade(0.12 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );

    // Left Hero Card: Rotary Knob + Vertical LED VU + -/+ + Mute + Output Select & Mic Switch
    let hero_r = Rect::new(24.0, 10.0, 328.0, 166.0);
    g.fill_rrect(hero_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(hero_r, 12.0, Color::white(0.10 * ca), 1.0);

    let vol_frac = if a.muted { 0.0 } else { a.volume.clamp(0.0, 1.0) };
    let vol_pct = (a.volume * 100.0).round() as u32;
    let knob_cx = hero_r.x + 50.0;
    let knob_cy = hero_r.y + 52.0;
    g.draw_rotary_knob(knob_cx, knob_cy, 29.0, vol_frac, if a.muted { T3.fade(ca) } else { violet.fade(ca) });

    // Vertical 6-dot LED VU Meter next to the knob
    let vu_x = hero_r.x + 92.0;
    let peak = if a.muted { 0.0 } else { a.audio_peak };
    for i in 0..6 {
        let level_idx = 5 - i; // top is highest (5), bottom is lowest (0)
        let thresh = (level_idx as f32 + 0.5) / 6.0;
        let lit = peak >= thresh * 0.75;
        let led_col = if !lit {
            Color::white(0.12 * ca)
        } else if level_idx == 5 {
            Color(0.98, 0.38, 0.45, 0.95 * ca)
        } else if level_idx == 4 {
            Color(0.98, 0.74, 0.22, 0.95 * ca)
        } else {
            em.fade(0.95 * ca)
        };
        g.fill_rrect(Rect::new(vu_x, hero_r.y + 24.0 + i as f32 * 9.0, 5.0, 5.0), 2.5, led_col);
    }

    let info_x = hero_r.x + 112.0;
    let vol_title = if a.muted {
        "Volumen  \u{00B7}  Mute".to_string()
    } else {
        format!("Volumen  \u{00B7}  {}%", vol_pct)
    };
    g.text(&vol_title, Rect::new(info_x, hero_r.y + 18.0, 200.0, 18.0), &f.body, T1.fade(ca), Align::Left);
    let dev_sub = a
        .audio_devices
        .iter()
        .find(|d| d.is_default)
        .map(|d| d.name.as_str())
        .unwrap_or("Salida predeterminada");
    g.text(dev_sub, Rect::new(info_x, hero_r.y + 38.0, 200.0, 15.0), &f.tiny, T2.fade(ca), Align::Left);

    let minus_r = Rect::new(info_x, hero_r.y + 60.0, 40.0, 24.0);
    let plus_r = Rect::new(info_x + 48.0, hero_r.y + 60.0, 40.0, 24.0);
    for (r, act, lbl) in [
        (minus_r, Act::SoundVolStep(-5), "-"),
        (plus_r, Act::SoundVolStep(5), "+"),
    ] {
        hits.push(Hit { r, act });
        let h_on = hot(a, act);
        g.fill_rrect(r, 8.0, violet.fade((if h_on { 0.34 } else { 0.18 }) * ca));
        g.stroke_rrect(r, 8.0, violet.fade(0.42 * ca), 1.0);
        g.text(lbl, r, &f.body, Color::white(0.95 * ca), Align::Center);
    }

    let mute_r = Rect::new(info_x + 96.0, hero_r.y + 60.0, 44.0, 24.0);
    hits.push(Hit { r: mute_r, act: Act::SoundToggleMute });
    let m_hot = hot(a, Act::SoundToggleMute);
    g.fill_rrect(
        mute_r,
        8.0,
        if a.muted { Color(0.98, 0.38, 0.45, 0.25 * ca) } else { Color::white((if m_hot { 0.14 } else { 0.07 }) * ca) },
    );
    g.icon(if a.muted { '\u{E74F}' } else { '\u{E767}' }, mute_r, &f.icon14, if a.muted { Color(1.0, 0.55, 0.58, ca) } else { T1.fade(ca) });

    // Bottom 2 tiles: Salida select + Micrófono switch
    let out_tile = Rect::new(hero_r.x + 11.0, hero_r.y + 106.0, 150.0, 48.0);
    hits.push(Hit { r: out_tile, act: Act::SoundToggleDeviceDropdown });
    g.fill_rrect(out_tile, 8.0, Color::white((if a.sound_dropdown || hot(a, Act::SoundToggleDeviceDropdown) { 0.12 } else { 0.05 }) * ca));
    g.stroke_rrect(out_tile, 8.0, if a.sound_dropdown { violet.fade(0.55 * ca) } else { Color::white(0.08 * ca) }, 1.0);
    g.text("Salida", Rect::new(out_tile.x + 9.0, out_tile.y + 7.0, out_tile.w - 18.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
    let out_label = format!("{} \u{25BE}", dev_sub);
    g.text(&out_label, Rect::new(out_tile.x + 9.0, out_tile.y + 23.0, out_tile.w - 18.0, 18.0), &f.small, T1.fade(ca), Align::Left);

    let mic_tile = Rect::new(hero_r.x + 168.0, hero_r.y + 106.0, 149.0, 48.0);
    let mic_on = !a.mic_muted;
    hits.push(Hit { r: mic_tile, act: Act::SoundToggleMic });
    let mic_hot = hot(a, Act::SoundToggleMic);
    g.fill_rrect(
        mic_tile,
        8.0,
        if mic_on { em.fade((if mic_hot { 0.22 } else { 0.14 }) * ca) } else { Color::white((if mic_hot { 0.11 } else { 0.05 }) * ca) },
    );
    g.stroke_rrect(mic_tile, 8.0, if mic_on { em.fade(0.45 * ca) } else { Color::white(0.08 * ca) }, 1.0);
    g.text("Micr\u{00F3}fono", Rect::new(mic_tile.x + 9.0, mic_tile.y + 7.0, mic_tile.w - 18.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
    g.text(
        if mic_on { "On" } else { "Muted" },
        Rect::new(mic_tile.x + 9.0, mic_tile.y + 24.0, 60.0, 16.0),
        &f.small,
        if mic_on { em.fade(ca) } else { T2.fade(ca) },
        Align::Left,
    );
    let sw_r = Rect::new(mic_tile.x + mic_tile.w - 39.0, mic_tile.y + 24.0, 30.0, 16.0);
    g.fill_rrect(sw_r, 8.0, if mic_on { em.fade(0.90 * ca) } else { Color::white(0.16 * ca) });
    let knob_x = if mic_on { sw_r.x + sw_r.w - 14.0 } else { sw_r.x + 2.0 };
    g.fill_rrect(Rect::new(knob_x, sw_r.y + 2.0, 12.0, 12.0), 6.0, Color::white(0.96 * ca));

    // Right Card: Apps sonando (Per-app DJ sliders + ON/MUTE pill)
    let apps_r = Rect::new(364.0, 10.0, 212.0, 166.0);
    g.fill_rrect(apps_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(apps_r, 12.0, Color::white(0.10 * ca), 1.0);
    g.text("APPS SONANDO", Rect::new(apps_r.x + 12.0, apps_r.y + 12.0, apps_r.w - 24.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);

    if a.audio_apps.is_empty() {
        g.text("Sin apps reproduciendo", Rect::new(apps_r.x + 12.0, apps_r.y + 72.0, apps_r.w - 24.0, 18.0), &f.tiny, T3.fade(ca), Align::Center);
    } else {
        for (idx, app) in a.audio_apps.iter().take(3).enumerate() {
            let row_y = apps_r.y + 34.0 + idx as f32 * 42.0;
            g.text(&app.name, Rect::new(apps_r.x + 12.0, row_y, apps_r.w - 66.0, 16.0), &f.small, T1.fade(ca), Align::Left);

            let pill_r = Rect::new(apps_r.x + apps_r.w - 48.0, row_y, 36.0, 16.0);
            let m_act = Act::SoundAppMute(idx);
            hits.push(Hit { r: pill_r, act: m_act });
            g.fill_rrect(pill_r, 5.0, if app.muted { Color::white(0.10 * ca) } else { violet.fade(0.28 * ca) });
            g.text(
                if app.muted { "MUTE" } else { "ON" },
                pill_r,
                &f.tiny,
                if app.muted { T3.fade(ca) } else { Color::white(0.95 * ca) },
                Align::Center,
            );

            // DJ-style slider divided into 10 clickable segments (10%..100%)
            let track_r = Rect::new(apps_r.x + 12.0, row_y + 22.0, apps_r.w - 24.0, 6.0);
            g.fill_rrect(track_r, 3.0, Color::white(0.10 * ca));
            let fill_frac = if app.muted { 0.0 } else { app.volume.clamp(0.0, 1.0) };
            let fill_w = (track_r.w * fill_frac).max(0.0);
            if fill_w > 1.0 {
                g.fill_rrect(Rect::new(track_r.x, track_r.y, fill_w, track_r.h), 3.0, violet.fade(0.90 * ca));
            }
            let thumb_x = (track_r.x + fill_w - 5.0).clamp(track_r.x, track_r.x + track_r.w - 10.0);
            g.fill_rrect(Rect::new(thumb_x, track_r.y - 2.0, 10.0, 10.0), 5.0, Color::white(if app.muted { 0.45 } else { 0.96 } * ca));

            let seg_w = track_r.w / 10.0;
            for s in 0..10 {
                let pct = ((s + 1) * 10) as u8;
                hits.push(Hit {
                    r: Rect::new(track_r.x + s as f32 * seg_w, track_r.y - 6.0, seg_w, 18.0),
                    act: Act::SoundAppVol(idx, pct),
                });
            }
        }
    }

    // Output device dropdown overlay
    if a.sound_dropdown && !a.audio_devices.is_empty() {
        let count = a.audio_devices.len().min(5);
        let row_h = 24.0;
        let menu_w = 210.0;
        let menu_h = count as f32 * row_h + 8.0;
        let menu_r = Rect::new(out_tile.x, (out_tile.y - menu_h - 4.0).max(4.0), menu_w, menu_h);
        g.fill_rrect(menu_r, 10.0, Color(0.08, 0.09, 0.12, 0.97 * ca));
        g.stroke_rrect(menu_r, 10.0, Color::white(0.16 * ca), 1.0);
        for (i, dev) in a.audio_devices.iter().take(count).enumerate() {
            let rr = Rect::new(menu_r.x + 4.0, menu_r.y + 4.0 + i as f32 * row_h, menu_w - 8.0, row_h);
            let act = Act::SoundSetDevice(i);
            hits.push(Hit { r: rr, act });
            if dev.is_default || hot(a, act) {
                g.fill_rrect(rr, 6.0, Color::white((if dev.is_default { 0.14 } else { 0.08 }) * ca));
            }
            g.text(&dev.name, Rect::new(rr.x + 8.0, rr.y, rr.w - 24.0, rr.h), &f.tiny, if dev.is_default { Color::white(ca) } else { T2.fade(ca) }, Align::Left);
            if dev.is_default {
                g.text("\u{25CF}", Rect::new(rr.x + rr.w - 18.0, rr.y, 12.0, rr.h), &f.tiny, violet.fade(ca), Align::Center);
            }
        }
    }
}

fn page_controls_display(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    let warm = Color(0.98, 0.54, 0.22, 1.0);

    // Warm Nothing-style ambient radial glow behind the glass cards
    g.fill_radial_gradient(
        (170.0, 90.0),
        (230.0, 130.0),
        Color(0.92, 0.38, 0.10, 0.18 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );
    g.fill_radial_gradient(
        (470.0, 105.0),
        (190.0, 120.0),
        Color(0.55, 0.30, 0.90, 0.10 * ca),
        Color(0.0, 0.0, 0.0, 0.0),
    );

    // Left Hero Card (Brightness Ring + 3 Mini Glass Tiles)
    let hero_r = Rect::new(24.0, 10.0, 328.0, 166.0);
    g.fill_rrect(hero_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(hero_r, 12.0, Color::white(0.10 * ca), 1.0);

    let bri = a.brightness.unwrap_or(75);
    let ring_cx = hero_r.x + 54.0;
    let ring_cy = hero_r.y + 52.0;
    g.draw_ring_arc(
        ring_cx,
        ring_cy,
        30.0,
        5.2,
        bri as f32 / 100.0,
        Color::white(0.09 * ca),
        warm.fade(0.95 * ca),
    );
    let bri_str = format!("{}", bri);
    let (dot_r, dot_step) = if bri_str.len() >= 3 { (1.15, 2.55) } else { (1.45, 3.45) };
    g.draw_dot_digits(
        &bri_str,
        Rect::new(ring_cx - 24.0, ring_cy - 16.0, 48.0, 32.0),
        dot_r,
        dot_step,
        Color::white(0.98 * ca),
    );

    let info_x = hero_r.x + 102.0;
    g.text("Brillo & Contraste", Rect::new(info_x, hero_r.y + 18.0, 210.0, 18.0), &f.body, T1.fade(ca), Align::Left);
    let bri_sub = if a.brightness.is_some() {
        format!("Nivel actual \u{00B7} {}%", bri)
    } else {
        "Brillo por software / DDC".to_string()
    };
    g.text(&bri_sub, Rect::new(info_x, hero_r.y + 38.0, 210.0, 15.0), &f.tiny, T2.fade(ca), Align::Left);

    let minus_r = Rect::new(info_x, hero_r.y + 60.0, 40.0, 24.0);
    let plus_r = Rect::new(info_x + 48.0, hero_r.y + 60.0, 40.0, 24.0);
    for (r, act, lbl) in [
        (minus_r, Act::DisplayBrightnessStep(-5), "-"),
        (plus_r, Act::DisplayBrightnessStep(5), "+"),
    ] {
        hits.push(Hit { r, act });
        let h_on = hot(a, act);
        g.fill_rrect(r, 8.0, warm.fade((if h_on { 0.34 } else { 0.18 }) * ca));
        g.stroke_rrect(r, 8.0, warm.fade(0.42 * ca), 1.0);
        g.text(lbl, r, &f.body, Color::white(0.95 * ca), Align::Center);
    }

    // 3 Mini Glass Tiles: Resolución (select), Refresco (select), Noche (switch)
    let res_short = if a.disp_info.height > 0 {
        format!("{}p \u{25BE}", a.disp_info.height)
    } else {
        "Auto \u{25BE}".to_string()
    };
    let hz_short = if a.disp_info.hz > 0 {
        format!("{} Hz \u{25BE}", a.disp_info.hz)
    } else {
        "60 Hz \u{25BE}".to_string()
    };

    let tile_w = 97.0;
    let tile_gap = 7.0;

    // Tile 0: Resolución select
    let res_tile = Rect::new(hero_r.x + 11.0, hero_r.y + 106.0, tile_w, 48.0);
    let res_open = a.disp_dropdown == Some(0);
    hits.push(Hit { r: res_tile, act: Act::DisplayToggleDropdown(0) });
    g.fill_rrect(res_tile, 8.0, Color::white((if res_open || hot(a, Act::DisplayToggleDropdown(0)) { 0.12 } else { 0.05 }) * ca));
    g.stroke_rrect(res_tile, 8.0, if res_open { warm.fade(0.55 * ca) } else { Color::white(0.08 * ca) }, 1.0);
    g.text("Resoluci\u{00F3}n", Rect::new(res_tile.x + 9.0, res_tile.y + 7.0, res_tile.w - 18.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
    g.text(&res_short, Rect::new(res_tile.x + 9.0, res_tile.y + 23.0, res_tile.w - 18.0, 18.0), &f.small, T1.fade(ca), Align::Left);

    // Tile 1: Refresco select
    let hz_tile = Rect::new(hero_r.x + 11.0 + tile_w + tile_gap, hero_r.y + 106.0, tile_w, 48.0);
    let hz_open = a.disp_dropdown == Some(1);
    hits.push(Hit { r: hz_tile, act: Act::DisplayToggleDropdown(1) });
    g.fill_rrect(hz_tile, 8.0, Color::white((if hz_open || hot(a, Act::DisplayToggleDropdown(1)) { 0.12 } else { 0.05 }) * ca));
    g.stroke_rrect(hz_tile, 8.0, if hz_open { warm.fade(0.55 * ca) } else { Color::white(0.08 * ca) }, 1.0);
    g.text("Refresco", Rect::new(hz_tile.x + 9.0, hz_tile.y + 7.0, hz_tile.w - 18.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
    g.text(&hz_short, Rect::new(hz_tile.x + 9.0, hz_tile.y + 23.0, hz_tile.w - 18.0, 18.0), &f.small, T1.fade(ca), Align::Left);

    // Tile 2: Noche switch
    let night_tile = Rect::new(hero_r.x + 11.0 + 2.0 * (tile_w + tile_gap), hero_r.y + 106.0, tile_w, 48.0);
    let night_on = a.disp_warmth > 0;
    hits.push(Hit { r: night_tile, act: Act::DisplayToggleNight });
    let n_hot = hot(a, Act::DisplayToggleNight);
    g.fill_rrect(
        night_tile,
        8.0,
        if night_on { warm.fade((if n_hot { 0.22 } else { 0.14 }) * ca) } else { Color::white((if n_hot { 0.11 } else { 0.05 }) * ca) },
    );
    g.stroke_rrect(night_tile, 8.0, if night_on { warm.fade(0.45 * ca) } else { Color::white(0.08 * ca) }, 1.0);
    g.text("Noche", Rect::new(night_tile.x + 9.0, night_tile.y + 7.0, night_tile.w - 18.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
    g.text(
        if night_on { "On" } else { "Off" },
        Rect::new(night_tile.x + 9.0, night_tile.y + 24.0, 34.0, 16.0),
        &f.small,
        if night_on { warm.fade(ca) } else { T2.fade(ca) },
        Align::Left,
    );
    // Pill toggle switch
    let sw_r = Rect::new(night_tile.x + night_tile.w - 39.0, night_tile.y + 24.0, 30.0, 16.0);
    g.fill_rrect(sw_r, 8.0, if night_on { warm.fade(0.90 * ca) } else { Color::white(0.16 * ca) });
    let knob_x = if night_on { sw_r.x + sw_r.w - 14.0 } else { sw_r.x + 2.0 };
    g.fill_rrect(Rect::new(knob_x, sw_r.y + 2.0, 12.0, 12.0), 6.0, Color::white(0.96 * ca));

    // Right Card: Salida de video (Projection mode)
    let proj_r = Rect::new(364.0, 10.0, 212.0, 166.0);
    g.fill_rrect(proj_r, 12.0, Color::white(0.045 * ca));
    g.stroke_rrect(proj_r, 12.0, Color::white(0.10 * ca), 1.0);
    g.text("SALIDA DE VIDEO", Rect::new(proj_r.x + 12.0, proj_r.y + 12.0, proj_r.w - 24.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);

    let modes: [(u8, &str); 3] = [(0, "Solo PC"), (1, "Duplicar"), (2, "Extender")];
    for (i, (m_id, label)) in modes.iter().enumerate() {
        let mr = Rect::new(proj_r.x + 10.0, proj_r.y + 34.0 + i as f32 * 41.0, proj_r.w - 20.0, 35.0);
        let act = Act::DisplayProj(*m_id);
        hits.push(Hit { r: mr, act });
        let selected = a.disp_proj == *m_id;
        let h_on = hot(a, act);
        g.fill_rrect(
            mr,
            8.0,
            Color::white((if selected { 0.14 } else if h_on { 0.09 } else { 0.035 }) * ca),
        );
        if selected {
            g.stroke_rrect(mr, 8.0, Color::white(0.18 * ca), 1.0);
        }
        g.text(
            label,
            Rect::new(mr.x + 12.0, mr.y, mr.w - 36.0, mr.h),
            &f.small,
            if selected { Color::white(0.98 * ca) } else { T2.fade(ca) },
            Align::Left,
        );
        let dot_col = if selected { warm.fade(ca) } else { Color::white(0.18 * ca) };
        g.text(
            if selected { "\u{25CF}" } else { "\u{25CB}" },
            Rect::new(mr.x + mr.w - 24.0, mr.y, 16.0, mr.h),
            &f.tiny,
            dot_col,
            Align::Center,
        );
    }

    // Floating select dropdown overlay (rendered last so it sits on top & captures clicks)
    if let Some(kind) = a.disp_dropdown {
        let (anchor, count) = if kind == 0 {
            (res_tile, a.disp_info.resolutions.len().min(5))
        } else {
            (hz_tile, a.disp_info.hz_list.len().min(5))
        };
        if count > 0 {
            let row_h = 24.0;
            let menu_w = 132.0;
            let menu_h = count as f32 * row_h + 8.0;
            let menu_r = Rect::new(anchor.x, (anchor.y - menu_h - 4.0).max(4.0), menu_w, menu_h);
            g.fill_rrect(menu_r, 10.0, Color(0.08, 0.09, 0.12, 0.97 * ca));
            g.stroke_rrect(menu_r, 10.0, Color::white(0.16 * ca), 1.0);
            for i in 0..count {
                let rr = Rect::new(menu_r.x + 4.0, menu_r.y + 4.0 + i as f32 * row_h, menu_w - 8.0, row_h);
                let (label, selected, act) = if kind == 0 {
                    let (rw, rh) = a.disp_info.resolutions[i];
                    let sel = rw == a.disp_info.width && rh == a.disp_info.height;
                    (format!("{} \u{00D7} {}", rw, rh), sel, Act::DisplaySetRes(i))
                } else {
                    let hz = a.disp_info.hz_list[i];
                    let sel = hz == a.disp_info.hz;
                    (format!("{} Hz", hz), sel, Act::DisplaySetHz(i))
                };
                hits.push(Hit { r: rr, act });
                if selected || hot(a, act) {
                    g.fill_rrect(rr, 6.0, Color::white((if selected { 0.14 } else { 0.08 }) * ca));
                }
                g.text(&label, Rect::new(rr.x + 8.0, rr.y, rr.w - 24.0, rr.h), &f.tiny, if selected { Color::white(ca) } else { T2.fade(ca) }, Align::Left);
                if selected {
                    g.text("\u{25CF}", Rect::new(rr.x + rr.w - 18.0, rr.y, 12.0, rr.h), &f.tiny, warm.fade(ca), Align::Center);
                }
            }
        }
    }
}

// ----------------------------------------------------------------- power ----

fn page_power(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    let armed = |k: u8| matches!(a.power_confirm, Some((p, t)) if p == k && t.elapsed().as_secs_f32() < 3.5);
    let items: [(char, &str, Act, u8); 4] = [
        ('\u{E72E}', "Lock", Act::Quick(3), 0),
        ('\u{E708}', "Sleep", Act::Quick(4), 0),
        ('\u{E777}', "Restart", Act::PowerRestart, 1),
        ('\u{E7E8}', "Shut down", Act::PowerShutdown, 2),
    ];
    let (w, gap) = (129.0, 12.0);
    for (i, (glyph, label, act, k)) in items.iter().enumerate() {
        let r = Rect::new(24.0 + i as f32 * (w + gap), 28.0, w, 130.0);
        hits.push(Hit { r, act: *act });
        let danger = *k != 0 && armed(*k);
        // colour says how serious it is: calm blue and violet, amber for restart, red for shut down
        let tint = [C_CPU, C_UP, C_MEM, Color(1.0, 0.42, 0.45, 1.0)][i];
        let bg = if danger { Color(0.85, 0.25, 0.28, 1.0) } else if hot(a, *act) { HOVER } else { SURF };
        g.fill_rrect(r, 20.0, bg.fade(ca));
        if !danger {
            g.fill_rrect(r, 20.0, tint.fade((if hot(a, *act) { 0.14 } else { 0.07 }) * ca));
            g.fill_circle(r.cx(), r.y + 42.0, 24.0, tint.fade(0.16 * ca));
        }
        g.icon(*glyph, Rect::new(r.x, r.y + 22.0, r.w, 40.0), &f.icon22, (if danger { Color::white(1.0) } else { tint }).fade(ca));
        g.text(label, Rect::new(r.x, r.y + 70.0, r.w, 24.0), &f.body, (if danger { Color::white(1.0) } else { T1 }).fade(ca), Align::Center);
        if *k != 0 {
            g.text(
                if danger { "Click again to confirm" } else { "Asks to confirm" },
                Rect::new(r.x + 4.0, r.y + 96.0, r.w - 8.0, 20.0),
                &f.tiny,
                (if danger { Color::white(0.95) } else { T3 }).fade(ca),
                Align::Center,
            );
        }
    }
}

// ----------------------------------------------------------------- stats ----

/// Per-metric colours, so each stat reads at a glance.
const C_CPU: Color = Color(0.30, 0.78, 0.98, 1.0);
const C_MEM: Color = Color(0.98, 0.70, 0.20, 1.0);
const C_BAT: Color = Color(0.40, 0.85, 0.50, 1.0);
const C_UP: Color = Color(0.72, 0.58, 1.0, 1.0);
const C_FOC: Color = Color(1.0, 0.58, 0.42, 1.0);

/// One inset tile: coloured icon + dim label, bold value, thin bar underneath.
#[allow(clippy::too_many_arguments)]
fn stat_tile(g: &Gfx, r: Rect, glyph: char, label: &str, value: &str, note: &str, frac: Option<f32>, col: Color, ca: f32) {
    let f = &g.fonts;
    g.fill_rrect(r, 20.0, SURF.fade(ca));
    g.icon(glyph, Rect::new(r.x + 14.0, r.y + 12.0, 22.0, 22.0), &f.icon14, col.fade(ca));
    g.text(label, Rect::new(r.x + 42.0, r.y + 12.0, 120.0, 22.0), &f.small, T3.fade(ca), Align::Left);
    g.text(note, Rect::new(r.x + r.w - 150.0, r.y + 12.0, 136.0, 22.0), &f.tiny, T3.fade(ca), Align::Right);
    g.text(value, Rect::new(r.x + 16.0, r.y + 36.0, r.w - 32.0, 34.0), &f.big, T1.fade(ca), Align::Left);
    if let Some(fr) = frac {
        let bar = Rect::new(r.x + 16.0, r.y + r.h - 18.0, r.w - 32.0, 5.0);
        g.fill_rrect(bar, 2.5, Color::white(0.10 * ca));
        g.fill_rrect(Rect::new(bar.x, bar.y, (bar.w * fr.clamp(0.0, 1.0)).max(5.0), bar.h), 2.5, col.fade(ca));
    }
}

fn page_stats(a: &App, ca: f32) {
    let g = &a.gfx;
    let (w, h, gap) = (280.0, 92.0, 12.0);
    let at = |c: f32, r: f32| Rect::new(14.0 + c * (w + gap), 6.0 + r * (h + gap), w, h);
    stat_tile(g, at(0.0, 0.0), '\u{E9D9}', "CPU", &format!("{}%", a.stat_cpu), "", Some(a.bar_cpu), C_CPU, ca);
    stat_tile(g, at(1.0, 0.0), '\u{E964}', "Memory", &format!("{}%", a.stat_mem), "", Some(a.bar_mem), C_MEM, ca);
    // CPU history beside the value
    let r = at(0.0, 0.0);
    let n = a.stat_hist.len();
    for (i, v) in a.stat_hist.iter().enumerate() {
        let bh = 2.0 + v.clamp(0.0, 1.0) * 22.0;
        g.fill_rrect(Rect::new(r.x + r.w - 16.0 - (n - i) as f32 * 4.6, r.y + 62.0 - bh, 3.0, bh), 1.5, C_CPU.fade(((i + 1) as f32 / n.max(1) as f32) * 0.7 * ca));
    }
    match sys::battery_info() {
        Some(b) => {
            let state = if b.charging { "Charging" } else if b.plugged { "Plugged in" } else { "On battery" };
            let col = if b.percent <= 20 && !b.charging { Color(1.0, 0.45, 0.4, 1.0) } else { C_BAT };
            stat_tile(g, at(0.0, 1.0), '\u{E83F}', "Battery", &format!("{}%", b.percent), state, Some(b.percent as f32 / 100.0), col, ca);
        }
        None => stat_tile(g, at(0.0, 1.0), '\u{E83F}', "Power", "Plugged in", "No battery", None, C_BAT, ca),
    }
    let up = sys::uptime_secs();
    let (d, hh, m) = (up / 86400, (up % 86400) / 3600, (up % 3600) / 60);
    let text = if d > 0 { format!("{d}d {hh}h {m}m") } else { format!("{hh}h {m}m") };
    stat_tile(g, at(1.0, 1.0), '\u{E916}', "Uptime", &text, "", None, C_UP, ca);
}

// ------------------------------------------------------------- clipboard ----

fn page_clipboard(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    let view = a.clip_view();

    let total = a.pins.len() + a.clips.len();
    let head = if total == 0 {
        "Clipboard".to_string()
    } else {
        format!("Clipboard  \u{00B7}  {}", total)
    };
    g.text(&head, Rect::new(28.0, 12.0, 200.0, 24.0), &f.small, C_MEM.fade(ca), Align::Left);
    if !a.clips.is_empty() {
        let r = Rect::new(EXP_W - 112.0, 12.0, 64.0, 24.0);
        hits.push(Hit { r, act: Act::ClipClear });
        if hot(a, Act::ClipClear) {
            g.fill_rrect(r, 12.0, Color::white(0.10 * ca));
        }
        g.text("Clear", r, &f.small, C_PINK.fade(ca), Align::Center);
    }
    // search chip: click, type to filter, Enter keeps it, Esc clears it
    let sr = Rect::new(EXP_W - 252.0, 12.0, 132.0, 24.0);
    let typing = a.entry_search;
    if typing || !a.clip_filter.is_empty() {
        let mut t = a.clip_filter.clone();
        if typing {
            t.push('\u{2502}');
        }
        g.fill_rrect(sr, 12.0, Color::white(0.14 * ca));
        g.text(&t, Rect::new(sr.x + 10.0, sr.y, sr.w - 30.0, sr.h), &f.small, T1.fade(ca), Align::Left);
        if !typing {
            let x = Rect::new(sr.x + sr.w - 24.0, sr.y, 24.0, sr.h);
            hits.push(Hit { r: sr, act: Act::ClipSearch });
            hits.push(Hit { r: x, act: Act::ClipSearchClear });
            g.icon('\u{E711}', x, &f.icon14, (if hot(a, Act::ClipSearchClear) { T1 } else { T2 }).fade(ca));
        }
    } else {
        hits.push(Hit { r: sr, act: Act::ClipSearch });
        if hot(a, Act::ClipSearch) {
            g.fill_rrect(sr, 12.0, Color::white(0.10 * ca));
        }
        g.icon('\u{E721}', Rect::new(sr.x + 4.0, sr.y, 24.0, sr.h), &f.icon14, T3.fade(ca));
        g.text("Search", Rect::new(sr.x + 30.0, sr.y, sr.w - 34.0, sr.h), &f.small, T3.fade(ca), Align::Left);
    }

    if view.is_empty() {
        let (l1, l2) = if a.clip_filter.is_empty() {
            ("Copy something and it will appear here.", "Click an item to paste it. Click the star to pin it as a saved snippet.")
        } else {
            ("No matches.", "Press Esc in the search box to clear the filter.")
        };
        g.text(l1, Rect::new(0.0, 80.0, EXP_W, 24.0), &f.body, T3.fade(ca), Align::Center);
        g.text(l2, Rect::new(0.0, 104.0, EXP_W, 20.0), &f.small, T3.fade(ca * 0.8), Align::Center);
        return;
    }

    for row in 0..CLIP_ROWS {
        let idx = a.clip_scroll + row;
        let Some((text, pinned)) = view.get(idx) else { break };
        let r = Rect::new(24.0, 40.0 + row as f32 * 31.0, EXP_W - 48.0, 28.0);
        let act = Act::ClipItem(idx);
        hits.push(Hit { r, act });
        let pin = Rect::new(r.x + r.w - 32.0, r.y, 30.0, r.h);
        let pact = Act::ClipPin(idx);
        hits.push(Hit { r: pin, act: pact });
        let (kind, kc) = clip_kind(text);
        if hot(a, act) || hot(a, pact) {
            g.fill_rrect(r, 10.0, Color::white(0.12 * ca));
        } else {
            g.fill_rrect(r, 10.0, Color::white(0.04 * ca));
        }
        g.fill_rrect(r, 10.0, kc.fade(0.06 * ca));
        // a round chip in the colour of the kind of thing copied
        let chip = Rect::new(r.x + 6.0, r.y + 3.0, 22.0, 22.0);
        g.fill_circle(chip.cx(), chip.cy(), 11.0, kc.fade(0.20 * ca));
        g.icon(kind, chip, &f.icon14, kc.fade(ca));
        g.text(&preview(text), Rect::new(r.x + 38.0, r.y, r.w - 76.0, r.h), &f.body, T1.fade(ca), Align::Left);
        let (glyph, col) = if *pinned {
            ('\u{E735}', C_GOLD)
        } else if hot(a, pact) {
            ('\u{E734}', T1)
        } else {
            ('\u{E734}', T3)
        };
        g.icon(glyph, pin, &f.icon14, col.fade(ca * if *pinned || hot(a, act) || hot(a, pact) { 1.0 } else { 0.6 }));
    }

    // scroll bar: the thumb's size shows how much of the list is on screen, its place where you are
    if view.len() > CLIP_ROWS {
        let (top, h) = (40.0, CLIP_ROWS as f32 * 31.0 - 3.0);
        let track = Rect::new(EXP_W - 17.0, top, 4.0, h);
        g.fill_rrect(track, 2.0, Color::white(0.07 * ca));
        let thumb_h = (h * CLIP_ROWS as f32 / view.len() as f32).max(18.0);
        let frac = a.clip_scroll as f32 / (view.len() - CLIP_ROWS) as f32;
        g.fill_rrect(Rect::new(track.x, top + (h - thumb_h) * frac.clamp(0.0, 1.0), 4.0, thumb_h), 2.0, C_MEM.fade(0.8 * ca));
    }
}

const C_GOLD: Color = Color(1.0, 0.82, 0.28, 1.0);
const C_PINK: Color = Color(1.0, 0.50, 0.62, 1.0);

/// What kind of thing was copied: an icon and a colour for its row.
fn clip_kind(s: &str) -> (char, Color) {
    match clip_kind_of(s) {
        ClipKind::Link => ('\u{E71B}', C_CPU),
        ClipKind::Mail => ('\u{E715}', C_BAT),
        ClipKind::Path => ('\u{E8B7}', C_MEM),
        ClipKind::Code => ('\u{E943}', C_PINK),
        ClipKind::Text => ('\u{E8A5}', C_UP),
    }
}

// ------------------------------------------------------------------ apps ----

fn spinner(g: &Gfx, cx: f32, cy: f32, r: f32, t: f32, col: Color, ca: f32) {
    for i in 0..10 {
        let ang = t * 6.0 - i as f32 * 0.55;
        g.fill_circle(cx + r * ang.cos(), cy + r * ang.sin(), 3.4 - i as f32 * 0.25, col.fade((1.0 - i as f32 / 10.0) * ca));
    }
}

fn page_apps(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    if a.picking {
        page_app_picker(a, ca, hits);
        return;
    }
    let g = &a.gfx;
    let f = &g.fonts;
    let (cols, tw, th) = (6usize, 88.0, 86.0);
    let gap = (EXP_W - 56.0 - cols as f32 * tw) / (cols as f32 - 1.0);
    let cell = |i: usize| {
        let (c, r) = (i % cols, i / cols);
        Rect::new(28.0 + c as f32 * (tw + gap), 6.0 + r as f32 * (th + 8.0), tw, th)
    };
    for (i, e) in a.apps.iter().enumerate().take(12) {
        let rect = cell(i);
        let act = Act::Launch(i);
        hits.push(Hit { r: rect, act });
        let x = Rect::new(rect.x + rect.w - 22.0, rect.y + 3.0, 19.0, 19.0);
        let xact = Act::AppUnpin(i);
        hits.push(Hit { r: x, act: xact });
        let over = hot(a, act) || hot(a, xact);
        let k = hot_k(a, act).max(hot_k(a, xact));
        g.fill_rrect(rect, 16.0, Color::white((0.05 + 0.07 * k) * ca));
        let ic = Rect::new(rect.cx() - 18.0, rect.y + 10.0, 36.0, 36.0);
        match a.app_icons.get(i).and_then(|b| b.as_ref()) {
            Some(bmp) => g.draw_bitmap(bmp, ic, 0.0, ca),
            None => {
                let hue = name_color(&e.name);
                g.fill_circle(ic.cx(), ic.cy(), 18.0, hue.fade(ca));
                let letter: String = e.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                g.text(&letter, ic, &g.fonts.title, Color(0.0, 0.0, 0.0, 0.75 * ca), Align::Center);
            }
        }
        g.text(&e.name, Rect::new(rect.x + 4.0, rect.y + 52.0, rect.w - 8.0, 24.0), &f.tiny, T2.fade(ca), Align::Center);
        if over {
            // unpin
            g.fill_circle(x.cx(), x.cy(), 8.5, Color(0.0, 0.0, 0.0, 0.75 * ca));
            g.icon('\u{E711}', x, &f.icon14, (if hot(a, xact) { Color(1.0, 0.5, 0.5, 1.0) } else { T1 }).fade(ca));
        }
    }
    if a.apps.len() < 12 {
        let rect = cell(a.apps.len());
        hits.push(Hit { r: rect, act: Act::AppAdd });
        let on = hot(a, Act::AppAdd);
        g.fill_rrect(rect, 16.0, Color::white((if on { 0.12 } else { 0.04 }) * ca));
        g.stroke_rrect(rect, 16.0, Color::white((if on { 0.35 } else { 0.14 }) * ca), 1.0);
        g.fill_circle(rect.cx(), rect.y + 28.0, 18.0, a.accent.fade((if on { 0.4 } else { 0.22 }) * ca));
        g.icon('\u{E710}', Rect::new(rect.cx() - 18.0, rect.y + 10.0, 36.0, 36.0), &f.icon14, a.accent.fade(ca));
        g.text("Add app", Rect::new(rect.x + 4.0, rect.y + 52.0, rect.w - 8.0, 24.0), &f.tiny, T2.fade(ca), Align::Center);
    }
}

fn page_shelf(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    let area = Rect::new(20.0, 2.0, EXP_W - 40.0, 202.0);
    if a.shelf_hover {
        // a file is being dragged over the notch
        g.fill_rrect(area, 18.0, a.accent.fade(0.14 * ca));
        g.stroke_rrect(area, 18.0, a.accent.fade(0.9 * ca), 2.0);
        g.text("Drop to add to the shelf", area, &f.body, T1.fade(ca), Align::Center);
        return;
    }
    if a.shelf.is_empty() {
        g.stroke_rrect(area, 18.0, Color::white(0.14 * ca), 1.0);
        g.icon('\u{E896}', Rect::new(area.cx() - 20.0, 62.0, 40.0, 40.0), &f.icon22, a.accent.fade(ca));
        g.text("Drop files here to keep them handy", Rect::new(area.x, 108.0, area.w, 24.0), &f.body, T1.fade(ca), Align::Center);
        g.text("Drag them back out into any app. Click one to open it.", Rect::new(area.x, 132.0, area.w, 22.0), &f.small, T3.fade(ca), Align::Center);
        return;
    }
    let (cols, tw, th) = (6usize, 88.0, 86.0);
    let gap = (EXP_W - 56.0 - cols as f32 * tw) / (cols as f32 - 1.0);
    for (i, path) in a.shelf.iter().enumerate() {
        let (c, r) = (i % cols, i / cols);
        let rect = Rect::new(28.0 + c as f32 * (tw + gap), 4.0 + r as f32 * (th + 6.0), tw, th);
        let act = Act::ShelfItem(i);
        hits.push(Hit { r: rect, act });
        let x = Rect::new(rect.x + rect.w - 22.0, rect.y + 3.0, 19.0, 19.0);
        let xact = Act::ShelfDel(i);
        hits.push(Hit { r: x, act: xact });
        let over = hot(a, act) || hot(a, xact);
        let k = hot_k(a, act).max(hot_k(a, xact));
        g.fill_rrect(rect, 16.0, Color::white((0.05 + 0.07 * k) * ca));
        let ic = Rect::new(rect.cx() - 18.0, rect.y + 10.0, 36.0, 36.0);
        let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
        match a.shelf_icons.get(i).and_then(|b| b.as_ref()) {
            Some(bmp) => g.draw_bitmap(bmp, ic, 0.0, ca),
            None => g.icon('\u{E8A5}', ic, &f.icon22, T2.fade(ca)),
        }
        g.text(&name, Rect::new(rect.x + 4.0, rect.y + 52.0, rect.w - 8.0, 24.0), &f.tiny, T2.fade(ca), Align::Center);
        if over {
            g.fill_circle(x.cx(), x.cy(), 8.5, Color(0.0, 0.0, 0.0, 0.75 * ca));
            g.icon('\u{E711}', x, &f.icon14, (if hot(a, xact) { Color(1.0, 0.5, 0.5, 1.0) } else { T1 }).fade(ca));
        }
    }
    let clear = Rect::new(EXP_W - 24.0 - 78.0, 190.0, 78.0, 18.0);
    hits.push(Hit { r: clear, act: Act::ShelfClear });
    g.text("Clear all", clear, &f.tiny, (if hot(a, Act::ShelfClear) { T1 } else { T3 }).fade(ca), Align::Right);
}

fn page_app_picker(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;
    g.text("Add an app", Rect::new(28.0, 4.0, 160.0, 26.0), &f.body, T1.fade(ca), Align::Left);
    // search chip (click, then type) and Done
    let done = Rect::new(EXP_W - 24.0 - 76.0, 4.0, 76.0, 26.0);
    hits.push(Hit { r: done, act: Act::AppDone });
    g.fill_rrect(done, 13.0, (if hot(a, Act::AppDone) { Color::white(1.0) } else { Color::white(0.92) }).fade(ca));
    g.text("Done", done, &f.small, Color(0.0, 0.0, 0.0, ca), Align::Center);
    let sr = Rect::new(done.x - 12.0 - 210.0, 4.0, 210.0, 26.0);
    let typing = a.entry_search;
    if typing || !a.app_filter.is_empty() {
        let mut t = a.app_filter.clone();
        if typing {
            t.push('\u{2502}');
        }
        g.fill_rrect(sr, 13.0, Color::white(0.14 * ca));
        g.text(&t, Rect::new(sr.x + 12.0, sr.y, sr.w - 16.0, sr.h), &f.small, T1.fade(ca), Align::Left);
    } else {
        g.fill_rrect(sr, 13.0, Color::white((if hot(a, Act::AppSearch) { 0.12 } else { 0.07 }) * ca));
        g.icon('\u{E721}', Rect::new(sr.x + 6.0, sr.y, 24.0, sr.h), &f.icon14, T3.fade(ca));
        g.text("Search apps", Rect::new(sr.x + 34.0, sr.y, sr.w - 40.0, sr.h), &f.small, T3.fade(ca), Align::Left);
    }
    hits.push(Hit { r: sr, act: Act::AppSearch });
    let rf = Rect::new(sr.x - 36.0, 4.0, 26.0, 26.0);
    hits.push(Hit { r: rf, act: Act::AppRefresh });
    g.fill_rrect(rf, 13.0, Color::white((if hot(a, Act::AppRefresh) { 0.14 } else { 0.07 }) * ca));
    let deg = if a.app_loading { a.spin_t * 360.0 } else { 0.0 };
    g.rotated(rf.cx(), rf.cy(), deg, || g.icon('\u{E72C}', rf, &f.icon14, (if a.app_loading { a.accent } else { T2 }).fade(ca)));
    if a.app_loading && a.app_list.is_some() {
        g.text("Updating\u{2026}", Rect::new(130.0, 4.0, 100.0, 26.0), &f.tiny, T3.fade(ca), Align::Left);
    }

    let list = Rect::new(24.0, 40.0, EXP_W - 48.0, PICK_ROWS as f32 * 32.0);
    let Some(_) = &a.app_list else {
        // still asking Windows for the list; after 15 s offer to try again
        if a.app_load_t0.is_some_and(|t| t.elapsed().as_secs() >= 15) {
            g.text("Windows is taking longer than usual to list your apps.", Rect::new(0.0, 84.0, EXP_W, 24.0), &f.body, T2.fade(ca), Align::Center);
            let r = Rect::new(EXP_W / 2.0 - 60.0, 120.0, 120.0, 32.0);
            hits.push(Hit { r, act: Act::AppRetry });
            g.fill_rrect(r, 16.0, Color::white((if hot(a, Act::AppRetry) { 1.0 } else { 0.92 }) * ca));
            g.text("Try again", r, &f.small, Color(0.0, 0.0, 0.0, ca), Align::Center);
        } else {
            spinner(g, EXP_W / 2.0, 100.0, 16.0, a.spin_t, a.accent, ca);
            g.text("Finding your apps\u{2026}", Rect::new(0.0, 126.0, EXP_W, 22.0), &f.small, T2.fade(ca), Align::Center);
        }
        return;
    };
    let view = a.app_view();
    if view.is_empty() {
        g.text(
            if a.app_filter.is_empty() { "No apps found" } else { "No apps match that search" },
            Rect::new(0.0, 90.0, EXP_W, 24.0),
            &f.body,
            T3.fade(ca),
            Align::Center,
        );
        return;
    }
    for row in 0..PICK_ROWS {
        let idx = a.app_scroll + row;
        let Some((name, id)) = view.get(idx) else { break };
        let r = Rect::new(list.x, list.y + row as f32 * 32.0, list.w - 10.0, 28.0);
        let target = format!("shell:AppsFolder\\{id}");
        let pinned = a.apps.iter().any(|p| p.target == target);
        let act = Act::AppPick(idx);
        if !pinned {
            hits.push(Hit { r, act });
        }
        let on = hot(a, act) && !pinned;
        g.fill_rrect(r, 10.0, Color::white((if on { 0.12 } else if row % 2 == 0 { 0.05 } else { 0.0 }) * ca));
        let ic = Rect::new(r.x + 10.0, r.y + 3.0, 22.0, 22.0);
        match a.picker_icons.iter().find(|(k, _)| k == id).and_then(|(_, b)| b.as_ref()) {
            Some(bmp) => g.draw_bitmap(bmp, ic, 0.0, ca),
            None => {
                g.fill_circle(ic.cx(), ic.cy(), 11.0, name_color(name).fade(ca));
                let letter: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                g.text(&letter, ic, &f.tiny, Color(0.0, 0.0, 0.0, 0.75 * ca), Align::Center);
            }
        }
        g.text(name, Rect::new(r.x + 44.0, r.y, r.w - 150.0, r.h), &f.body, (if pinned { T3 } else { T1 }).fade(ca), Align::Left);
        let (label, col) = if pinned { ("\u{2713} Pinned", T3) } else if on { ("Pin to panel", a.accent) } else { ("", T3) };
        g.text(label, Rect::new(r.x + r.w - 130.0, r.y, 120.0, r.h), &f.small, col.fade(ca), Align::Right);
    }
    // a thin scroll bar when there is more than fits
    if view.len() > PICK_ROWS {
        let track = Rect::new(list.x + list.w - 5.0, list.y, 3.0, PICK_ROWS as f32 * 32.0 - 4.0);
        g.fill_rrect(track, 1.5, Color::white(0.08 * ca));
        let hgt = track.h * PICK_ROWS as f32 / view.len() as f32;
        let y = track.y + (track.h - hgt) * a.app_scroll as f32 / (view.len() - PICK_ROWS) as f32;
        g.fill_rrect(Rect::new(track.x, y, 3.0, hgt), 1.5, Color::white(0.3 * ca));
    }
}

// ----------------------------------------------------------------- tasks ----

fn page_tasks(a: &App, ca: f32, hits: &mut Vec<Hit>) {
    let g = &a.gfx;
    let f = &g.fonts;

    // ---- cards
    for (r, c) in [(Rect::new(14.0, 2.0, 208.0, 198.0), C_FOC), (Rect::new(230.0, 2.0, 190.0, 198.0), C_BAT), (Rect::new(428.0, 2.0, 158.0, 198.0), C_UP)] {
        g.fill_rrect(r, 20.0, Color::white(0.05 * ca));
        g.fill_rrect(r, 20.0, c.fade(0.07 * ca));
    }

    // ---- focus timer
    let title = if a.break_mode {
        "Break".to_string()
    } else if let Some(t) = &a.timer_task {
        let short: String = t.chars().take(20).collect();
        format!("Focus \u{00B7} {short}")
    } else {
        "Focus timer".to_string()
    };
    g.text(
        &title,
        Rect::new(28.0, 12.0, 185.0, 22.0),
        &f.small,
        (if a.break_mode { a.accent } else { C_FOC }).fade(ca),
        Align::Left,
    );
    g.text(
        &format!("Today: {} min focus \u{00B7} {} done", a.focus_today, a.done_today),
        Rect::new(28.0, 176.0, 190.0, 16.0),
        &f.tiny,
        T3.fade(ca),
        Align::Left,
    );
    let left = a.timer_remaining_ms();
    let done = !a.timer_running() && left == 0;
    let face = match (&a.entering, a.entry_timer) {
        (Some(buf), true) => format!("{}\u{2502} min", String::from_utf16_lossy(buf)),
        _ => fmt_time(left as f64 / 1000.0),
    };
    g.text(
        &face,
        Rect::new(28.0, 34.0, 175.0, 52.0),
        &f.big,
        (if done && !a.entry_timer { C_FOC } else { T1 }).fade(ca),
        Align::Left,
    );
    if a.entry_timer {
        g.text(
            "Enter to start \u{00B7} Esc to cancel",
            Rect::new(28.0, 76.0, 190.0, 16.0),
            &f.tiny,
            T3.fade(ca),
            Align::Left,
        );
    }
    if done {
        g.text(
            "Time's up",
            Rect::new(110.0, 12.0, 90.0, 22.0),
            &f.small,
            C_FOC.fade(ca),
            Align::Right,
        );
    }
    for (i, mins) in [5u32, 15, 25, 50].iter().enumerate() {
        let r = Rect::new(28.0 + i as f32 * 38.0, 94.0, 34.0, 26.0);
        let act = Act::TimerPreset(*mins);
        hits.push(Hit { r, act });
        let sel = a.timer_total_s == mins * 60;
        let bg = if hot(a, act) {
            HOVER
        } else if sel {
            C_FOC.fade(0.28)
        } else {
            SURF
        };
        g.fill_rrect(r, 13.0, bg.fade(ca));
        g.text(
            &format!("{}m", mins),
            r,
            &f.small,
            (if sel { C_FOC } else { T2 }).fade(ca),
            Align::Center,
        );
    }
    // custom length: type minutes
    let cr = Rect::new(28.0 + 4.0 * 38.0, 94.0, 34.0, 26.0);
    hits.push(Hit { r: cr, act: Act::TimerCustom });
    g.fill_rrect(cr, 13.0, (if hot(a, Act::TimerCustom) || a.entry_timer { HOVER } else { SURF }).fade(ca));
    g.icon('\u{E70F}', cr, &f.icon14, T2.fade(ca));
    let sb = Rect::new(28.0, 130.0, 108.0, 36.0);
    hits.push(Hit {
        r: sb,
        act: Act::TimerToggle,
    });
    g.fill_rrect(
        sb,
        18.0,
        C_FOC.fade((if hot(a, Act::TimerToggle) { 1.0 } else { 0.9 }) * ca),
    );
    g.text(
        if a.timer_running() { "Pause" } else { "Start" },
        sb,
        &f.body,
        Color(0.0, 0.0, 0.0, ca),
        Align::Center,
    );
    let rb = Rect::new(144.0, 130.0, 36.0, 36.0);
    hits.push(Hit {
        r: rb,
        act: Act::TimerReset,
    });
    g.fill_rrect(
        rb,
        18.0,
        (if hot(a, Act::TimerReset) { HOVER } else { SURF }).fade(ca),
    );
    g.icon('\u{E72C}', rb, &f.icon14, T1.fade(ca));

    // ---- to-do
    let tx = 240.0;
    let tw = 170.0;
    g.text(
        "To-do",
        Rect::new(tx, 12.0, 100.0, 22.0),
        &f.small,
        C_BAT.fade(ca),
        Align::Left,
    );
    for (i, t) in a.todos.iter().enumerate() {
        let y = 38.0 + i as f32 * 28.0;
        let row = Rect::new(tx, y, tw, 26.0);
        let cb = Rect::new(tx, y, 26.0, 26.0);
        let del = Rect::new(tx + tw - 24.0, y, 24.0, 26.0);
        let fb = Rect::new(tx + tw - 50.0, y, 24.0, 26.0);
        if !t.done {
            hits.push(Hit { r: fb, act: Act::TodoFocus(i) });
        }
        hits.push(Hit {
            r: cb,
            act: Act::TodoToggle(i),
        });
        hits.push(Hit {
            r: del,
            act: Act::TodoDel(i),
        });
        let over = hot(a, Act::TodoToggle(i)) || hot(a, Act::TodoDel(i)) || hot(a, Act::TodoFocus(i));
        if over {
            g.fill_rrect(row, 9.0, Color::white(0.07 * ca));
        }
        let glyph = if t.done { '\u{E73A}' } else { '\u{E739}' };
        let gc = if t.done { C_BAT } else { T2 };
        g.icon(glyph, cb, &f.icon14, gc.fade(ca));
        g.text(
            &t.text,
            Rect::new(tx + 30.0, y, tw - 30.0 - 26.0, 26.0),
            &f.small,
            (if t.done { T3 } else { T1 }).fade(ca),
            Align::Left,
        );
        if over {
            g.fill_rrect(Rect::new(tx + tw - 52.0, y + 1.0, 52.0, 24.0), 8.0, Color(0.117, 0.117, 0.117, 1.0).fade(ca));
        }
        if !t.done {
            g.icon(
                '\u{E768}',
                fb,
                &f.icon14,
                (if hot(a, Act::TodoFocus(i)) { a.accent } else { T3 }).fade(ca * if over { 1.0 } else { 0.0 }),
            );
        }
        g.icon(
            '\u{E711}',
            del,
            &f.icon14,
            (if hot(a, Act::TodoDel(i)) { T1 } else { T3 }).fade(ca * if over { 1.0 } else { 0.0 }),
        );
    }
    let y = 38.0 + a.todos.len() as f32 * 28.0;
    if let (Some(buf), false) = (&a.entering, a.entry_timer) {
        let r = Rect::new(tx, y, tw, 26.0);
        g.fill_rrect(r, 9.0, Color::white(0.14 * ca));
        let mut s = String::from_utf16_lossy(buf);
        s.push('\u{2502}'); // caret
        g.text(
            &s,
            Rect::new(r.x + 10.0, r.y, r.w - 16.0, r.h),
            &f.small,
            T1.fade(ca),
            Align::Left,
        );
        g.text(
            "Enter to add \u{00B7} Esc to cancel",
            Rect::new(tx, y + 28.0, tw, 18.0),
            &f.tiny,
            T3.fade(ca),
            Align::Left,
        );
    } else if a.todos.len() < MAX_TODO {
        let r = Rect::new(tx, y, tw, 26.0);
        hits.push(Hit {
            r,
            act: Act::TodoAdd,
        });
        if hot(a, Act::TodoAdd) {
            g.fill_rrect(r, 9.0, Color::white(0.07 * ca));
        }
        g.icon(
            '\u{E710}',
            Rect::new(tx, y, 26.0, 26.0),
            &f.icon14,
            C_BAT.fade(ca),
        );
        g.text(
            "Add task",
            Rect::new(tx + 30.0, y, 140.0, 26.0),
            &f.small,
            T3.fade(ca),
            Align::Left,
        );
    }

    // ---- calendar
    draw_calendar(a, ca);
}

fn draw_calendar(a: &App, ca: f32) {
    let g = &a.gfx;
    let f = &g.fonts;
    let (year, month, day, wday, ..) = sys::local_time();
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let x0 = 432.0;
    let cw = 20.0;
    g.text(
        &format!("{} {}", MONTHS[(month as usize - 1).min(11)], year),
        Rect::new(x0 - 4.0, 12.0, cw * 7.0 + 8.0, 22.0),
        &f.small,
        C_UP.fade(ca),
        Align::Center,
    );
    for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
        g.text(
            d,
            Rect::new(x0 + i as f32 * cw, 36.0, cw, 18.0),
            &f.tiny,
            C_UP.fade(0.55 * ca),
            Align::Center,
        );
    }
    let first = first_weekday(day, wday);
    let dim = days_in_month(year, month);
    for d in 1..=dim {
        let slot = first + d - 1;
        let (c, r) = (slot % 7, slot / 7);
        let cell = Rect::new(x0 + c as f32 * cw, 56.0 + r as f32 * 20.0, cw, 20.0);
        if d == day {
            g.fill_circle(cell.cx(), cell.cy(), 9.5, C_UP.fade(ca));
            g.text(
                &d.to_string(),
                cell,
                &f.tiny,
                Color(0.0, 0.0, 0.0, ca),
                Align::Center,
            );
        } else {
            let col = if c == 0 || c == 6 { T3 } else { T2 };
            g.text(&d.to_string(), cell, &f.tiny, col.fade(ca), Align::Center);
        }
    }
}

pub(crate) use crate::cal::{days_in_month, first_of_month, first_weekday};

// --------------------------------------------------------------- helpers ----

fn slider(
    a: &App,
    r: Rect,
    frac: f32,
    act: Act,
    fill: Color,
    ca: f32,
    hits: &mut Vec<Hit>,
    enabled: bool,
) {
    let g = &a.gfx;
    let track = Rect::new(r.x, r.cy() - 3.0, r.w, 6.0);
    g.fill_rrect(track, 3.0, Color::white(0.16 * ca));
    let fw = (r.w * frac.clamp(0.0, 1.0)).max(0.0);
    // progress shows even when the app does not allow seeking; only the knob and clicks need `enabled`
    if fw > 0.5 {
        g.fill_rrect(Rect::new(r.x, track.y, fw, 6.0), 3.0, fill.fade(ca));
    }
    if enabled {
        hits.push(Hit { r, act });
        if hot(a, act) || a.seek_frac.is_some() && act == Act::Seek {
            g.fill_circle(r.x + fw, r.cy(), 7.0, Color::white(ca));
        }
    }
}

pub use crate::cal::fmt_time;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_fraction_is_clamped() {
        assert_eq!(focus_fraction(1500, 1_500_000), 0.0);
        assert!((focus_fraction(1500, 750_000) - 0.5).abs() < 1e-6);
        assert_eq!(focus_fraction(1500, 0), 1.0);
        assert_eq!(focus_fraction(1500, -5), 1.0);
        assert_eq!(focus_fraction(0, 0), 1.0);
    }

    #[test]
    fn previews_collapse_whitespace_and_truncate() {
        assert_eq!(preview("a \n\t b   c"), "a b c");
        assert_eq!(preview(&"x".repeat(500)).chars().count(), 160);
    }
}

// -------------------------------------------------------------- lyrics view ----

fn wrap_lyric_line(s: &str, max_len: usize) -> Vec<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return vec!["\u{266A} \u{266A} \u{266A}".to_string()];
    }
    if trimmed.chars().count() <= max_len {
        return vec![trimmed.to_string()];
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut cur = String::new();
    for w in words {
        if cur.is_empty() {
            cur.push_str(w);
        } else if cur.chars().count() + 1 + w.chars().count() <= max_len {
            cur.push(' ');
            cur.push_str(w);
        } else {
            lines.push(cur);
            cur = w.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn draw_lyrics_view(a: &App, ca: f32, hits: &mut Vec<Hit>, m: &MediaState, art: &Option<ID2D1Bitmap>, loading: Option<&Skip>) {
    let g = &a.gfx;
    let f = &g.fonts;

    // --- Progress & Time Computation ---
    let (pos, dur) = if loading.is_some() { (0.0, 0.0) } else { m.progress(sys::filetime_now()) };
    let frac = match a.seek_frac {
        Some(fr) => fr,
        None if dur > 0.0 => (pos / dur) as f32,
        None => 0.0,
    };
    let shown = if a.seek_frac.is_some() {
        frac as f64 * dur
    } else {
        pos
    };

    // --- Left Compact Dock: Symmetrical Centered Layout ---
    let div_x = 186.0;

    // 1. Centered Album Art (68x68) - Click to Open Spotify or current Album
    let ar_size = 68.0;
    let ar = Rect::new((div_x - ar_size) / 2.0, 8.0, ar_size, ar_size);
    let art_act = if a.spotify_state.current_album_id.is_some() {
        Act::SpotifyOpenCurrentAlbum
    } else {
        Act::SpotifyOpenApp
    };
    hits.push(Hit { r: ar, act: art_act });
    let is_hot_art = hot(a, art_act);

    match art {
        Some(bmp) => {
            g.draw_bitmap(bmp, ar, 10.0, ca);
            g.stroke_rrect(ar, 10.0, if is_hot_art { Color(0.11, 0.84, 0.38, 0.7 * ca) } else { Color::white(0.10 * ca) }, 1.0);
        }
        None => {
            g.fill_rrect(ar, 10.0, Color::white(0.08 * ca));
            g.text("\u{266A}", ar, &f.big, T3.fade(ca), Align::Center);
        }
    }
    if is_hot_art {
        g.fill_rrect(ar, 10.0, Color::white(0.06 * ca));
        if a.spotify_state.current_album_id.is_some() {
            g.icon('\u{E93C}', Rect::new(ar.x + ar.w - 18.0, ar.y + ar.h - 18.0, 14.0, 14.0), &f.icon14, Color(0.11, 0.84, 0.38, 0.9 * ca));
        }
    }
    if loading.is_some() {
        g.fill_rrect(ar, 10.0, Color(0.0, 0.0, 0.0, 0.5 * ca));
        spinner(g, ar.cx(), ar.cy(), 14.0, a.spin_t, a.accent, ca);
    }

    // 2. Track Title & Artist Centered Underneath
    let title = if !m.has_track() { "Sin reproducci\u{00F3}n" } else if m.title.is_empty() { "Unknown title" } else { &m.title };
    let artist_str = if !m.has_track() {
        "Spotify inactivo".to_string()
    } else if a.spotify_state.is_remote && !a.spotify_state.active_device_name.is_empty() {
        if m.artist.is_empty() {
            format!("En {}", a.spotify_state.active_device_name)
        } else {
            format!("{} \u{00B7} {}", m.artist, a.spotify_state.active_device_name)
        }
    } else if m.artist.is_empty() {
        m.album.clone()
    } else {
        m.artist.clone()
    };

    let text_w = div_x - 16.0; // 170.0 px
    let title_box = Rect::new(8.0, 84.0, text_w, 18.0);
    let approx_tw = title.chars().count() as f32 * 7.5;
    if approx_tw > text_w {
        let speed = 22.0;
        let gap = 28.0;
        let span = approx_tw + gap;
        let off = (a.spin_t * speed) % span;
        g.with_clip(title_box, || {
            g.text(title, Rect::new(title_box.x - off, title_box.y, approx_tw + 20.0, title_box.h), &f.body, T1.fade(ca), Align::Left);
            if off > 0.0 {
                g.text(title, Rect::new(title_box.x - off + span, title_box.y, approx_tw + 20.0, title_box.h), &f.body, T1.fade(ca), Align::Left);
            }
        });
    } else {
        g.text(title, title_box, &f.body, T1.fade(ca), Align::Center);
    }

    let artist_box = Rect::new(8.0, 102.0, text_w, 15.0);
    let has_current_artist = a.spotify_state.current_artist_id.is_some();
    if has_current_artist {
        hits.push(Hit { r: artist_box, act: Act::SpotifyOpenCurrentArtist });
    }
    let is_hot_artist = has_current_artist && hot(a, Act::SpotifyOpenCurrentArtist);
    let artist_col = if is_hot_artist { Color(0.11, 0.84, 0.38, 1.0) } else { T3 };

    let approx_aw = artist_str.chars().count() as f32 * 6.5;
    if approx_aw > text_w {
        let speed = 18.0;
        let gap = 24.0;
        let span = approx_aw + gap;
        let off = (a.spin_t * speed) % span;
        g.with_clip(artist_box, || {
            g.text(&artist_str, Rect::new(artist_box.x - off, artist_box.y, approx_aw + 20.0, artist_box.h), &f.tiny, artist_col.fade(ca), Align::Left);
            if off > 0.0 {
                g.text(&artist_str, Rect::new(artist_box.x - off + span, artist_box.y, approx_aw + 20.0, artist_box.h), &f.tiny, artist_col.fade(ca), Align::Left);
            }
        });
    } else {
        g.text(&artist_str, artist_box, &f.tiny, artist_col.fade(ca), Align::Center);
    }
    if is_hot_artist {
        let line_w = approx_aw.min(text_w);
        let lx = (artist_box.cx() - line_w / 2.0).max(artist_box.x);
        g.fill_rrect(Rect::new(lx, artist_box.y + artist_box.h - 1.0, line_w, 1.0), 0.5, Color(0.11, 0.84, 0.38, 0.7 * ca));
    }

    // 3. Scrubber Progress Bar & Timestamps
    let pbar = Rect::new(14.0, 122.0, 158.0, 14.0);
    slider(a, pbar, frac, Act::Seek, a.accent, ca, hits, dur > 0.0 && m.can_seek);
    g.text(&fmt_time(shown), Rect::new(14.0, 137.0, 45.0, 12.0), &f.tiny, T3.fade(ca), Align::Left);
    if dur > 0.0 {
        g.text(&fmt_time(dur), Rect::new(172.0 - 45.0, 137.0, 45.0, 12.0), &f.tiny, T3.fade(ca), Align::Right);
    }

    // 4. Symmetrical 5-Button Control Bar
    // Spacing: [Shuffle: 12..38] [Prev: 44..70] [Play: 76..110] [Next: 116..142] [Like: 148..174]
    let cy_ctrl = 166.0;
    let shuf = Rect::new(12.0, cy_ctrl - 13.0, 26.0, 26.0);
    let prev = Rect::new(44.0, cy_ctrl - 13.0, 26.0, 26.0);
    let play = Rect::new(76.0, cy_ctrl - 17.0, 34.0, 34.0);
    let next = Rect::new(116.0, cy_ctrl - 13.0, 26.0, 26.0);
    let like = Rect::new(148.0, cy_ctrl - 13.0, 26.0, 26.0);

    // 1. Shuffle Button (\u{E8B1} Media Shuffle)
    hits.push(Hit { r: shuf, act: Act::SpotifyToggleShuffle });
    if hot(a, Act::SpotifyToggleShuffle) { g.fill_rrect(shuf, 13.0, Color::white(0.10 * ca)); }
    let is_shuf = a.spotify_state.shuffle;
    let shuf_col = if is_shuf { Color(0.11, 0.84, 0.38, 1.0) } else { T3 };
    g.icon('\u{E8B1}', shuf, &f.icon14, shuf_col.fade(ca));
    if is_shuf {
        g.fill_circle(shuf.cx(), shuf.y + shuf.h - 2.0, 1.5, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
    }

    // 2. Prev Button (\u{E892})
    hits.push(Hit { r: prev, act: Act::Prev });
    if hot(a, Act::Prev) { g.fill_rrect(prev, 13.0, Color::white(0.10 * ca)); }
    g.icon('\u{E892}', prev, &f.icon14, (if m.can_prev { T1 } else { T3 }).fade(ca));

    // 3. Play/Pause Button (Centered prominent circle)
    hits.push(Hit { r: play, act: Act::PlayPause });
    let pbig = if hot(a, Act::PlayPause) { 1.0 } else { 0.92 };
    g.fill_circle(play.cx(), play.cy(), 17.0, Color::white(pbig * ca));
    let pglyph = if m.playing { '\u{E769}' } else { '\u{E768}' };
    g.icon(pglyph, play, &f.icon14, Color(0.0, 0.0, 0.0, ca));

    // 4. Next Button (\u{E893})
    hits.push(Hit { r: next, act: Act::Next });
    if hot(a, Act::Next) { g.fill_rrect(next, 13.0, Color::white(0.10 * ca)); }
    g.icon('\u{E893}', next, &f.icon14, (if m.can_next { T1 } else { T3 }).fade(ca));

    // 5. Like Button (\u{EB52} / \u{EB51})
    hits.push(Hit { r: like, act: Act::SpotifyLike });
    if hot(a, Act::SpotifyLike) { g.fill_rrect(like, 13.0, Color::white(0.10 * ca)); }
    let is_liked = a.spotify_state.liked;
    let l_glyph = if is_liked { '\u{EB52}' } else { '\u{EB51}' };
    let l_col = if is_liked { Color(0.11, 0.84, 0.38, 1.0) } else { T3 };
    g.icon(l_glyph, like, &f.icon14, l_col.fade(ca));

    // Vertical Divider
    g.fill_rrect(Rect::new(div_x, 12.0, 1.0, 176.0), 0.5, Color::white(0.05 * ca));

    // --- Right Dynamic View (Spotify Multi-View + Navigation Tabs) ---
    let sx = div_x + 14.0;
    let sw = EXP_W - sx - 16.0;

    // Sub-header navigation row (Title on left, 5 tabs on right)
    let nav_y = 10.0;
    let nav_h = 24.0;
    let tab_w = 26.0;
    let tab_gap = 4.0;
    let total_tabs_w = 5.0 * tab_w + 4.0 * tab_gap; // 5 tabs
    let tabs_x = sx + sw - total_tabs_w - 2.0;

    if a.spotify_view == SpotifyView::Detail {
        let back_r = Rect::new(sx, nav_y, 66.0, nav_h);
        hits.push(Hit { r: back_r, act: Act::SpotifyDetailBack });
        let is_back_hot = hot(a, Act::SpotifyDetailBack);
        if is_back_hot {
            g.fill_rrect(back_r, 6.0, Color::white(0.12 * ca));
        } else {
            g.fill_rrect(back_r, 6.0, Color::white(0.05 * ca));
        }
        g.icon('\u{E72B}', Rect::new(back_r.x + 6.0, back_r.y + 4.0, 14.0, 14.0), &f.icon14, (if is_back_hot { T1 } else { T2 }).fade(ca));
        g.text("Volver", Rect::new(back_r.x + 22.0, back_r.y + 4.0, 40.0, 16.0), &f.tiny, (if is_back_hot { T1 } else { T2 }).fade(ca), Align::Left);

        let det_title = match &a.spotify_state.detail_view {
            Some(crate::spotify::DetailViewKind::Album { name, .. }) => name.as_str(),
            Some(crate::spotify::DetailViewKind::Artist { name, .. }) => name.as_str(),
            Some(crate::spotify::DetailViewKind::Playlist { name, .. }) => name.as_str(),
            None => "Detalle",
        };
        g.text(det_title, Rect::new(sx + 74.0, nav_y + 3.0, (tabs_x - sx - 80.0).max(40.0), 18.0), &f.small, T1.fade(ca), Align::Left);
    } else {
        let view_title = match a.spotify_view {
            SpotifyView::Current => "Letras Sincronizadas",
            SpotifyView::Search => "Buscador de Spotify",
            SpotifyView::Playlists => "Tus Playlists",
            SpotifyView::Queue => "Cola de Reproducci\u{00F3}n",
            SpotifyView::Connect => "Spotify Connect",
            SpotifyView::Detail => "Detalle",
        };
        g.text(view_title, Rect::new(sx + 2.0, nav_y + 2.0, 150.0, 20.0), &f.small, T2.fade(ca), Align::Left);
        if a.spotify_view == SpotifyView::Playlists {
            let ref_r = Rect::new(sx + 80.0, nav_y + 2.0, 20.0, 20.0);
            hits.push(Hit { r: ref_r, act: Act::SpotifyRefreshPlaylists });
            let is_ref_hot = hot(a, Act::SpotifyRefreshPlaylists);
            if is_ref_hot {
                g.fill_rrect(ref_r, 5.0, Color::white(0.10 * ca));
            }
            g.icon('\u{E72C}', ref_r, &f.icon14, (if is_ref_hot { T1 } else { T3 }).fade(ca));
        } else if a.spotify_view == SpotifyView::Queue {
            let ref_r = Rect::new(sx + 140.0, nav_y + 2.0, 20.0, 20.0);
            hits.push(Hit { r: ref_r, act: Act::SpotifyRefreshQueue });
            let is_ref_hot = hot(a, Act::SpotifyRefreshQueue);
            if is_ref_hot {
                g.fill_rrect(ref_r, 5.0, Color::white(0.10 * ca));
            }
            g.icon('\u{E72C}', ref_r, &f.icon14, (if is_ref_hot { T1 } else { T3 }).fade(ca));
        } else if a.spotify_view == SpotifyView::Connect {
            let ref_r = Rect::new(sx + 105.0, nav_y + 2.0, 20.0, 20.0);
            hits.push(Hit { r: ref_r, act: Act::SpotifyRefreshDevices });
            let is_ref_hot = hot(a, Act::SpotifyRefreshDevices);
            if is_ref_hot {
                g.fill_rrect(ref_r, 5.0, Color::white(0.10 * ca));
            }
            g.icon('\u{E72C}', ref_r, &f.icon14, (if is_ref_hot { T1 } else { T3 }).fade(ca));
        }
    }

    // 5 Segmented Tabs
    let tabs = [
        (SpotifyView::Current, '\u{EC26}', "Letras"),
        (SpotifyView::Search, '\u{E721}', "Buscar"),
        (SpotifyView::Playlists, '\u{E8F1}', "Playlists"),
        (SpotifyView::Queue, '\u{EA55}', "Cola"),
        (SpotifyView::Connect, '\u{E7F4}', "Dispositivos"),
    ];

    for (idx, &(view, glyph, _hint)) in tabs.iter().enumerate() {
        let tr = Rect::new(tabs_x + idx as f32 * (tab_w + tab_gap), nav_y, tab_w, nav_h);
        hits.push(Hit { r: tr, act: Act::SpotifyTab(view) });
        let is_active = a.spotify_view == view;
        let is_hot = hot(a, Act::SpotifyTab(view));
        if is_active {
            g.fill_rrect(tr, 8.0, Color(0.11, 0.84, 0.38, 0.22 * ca));
            g.stroke_rrect(tr, 8.0, Color(0.11, 0.84, 0.38, 0.45 * ca), 1.0);
        } else if is_hot {
            g.fill_rrect(tr, 8.0, Color::white(0.10 * ca));
        }
        let col = if is_active {
            Color(0.11, 0.84, 0.38, 1.0)
        } else if is_hot {
            T1
        } else {
            T3
        };
        g.icon(glyph, tr, &f.icon14, col.fade(ca));
    }


    match a.spotify_view {
        SpotifyView::Search => {
            use crate::spotify::SpotifyAuthStatus;
            if a.spotify_state.auth_status == SpotifyAuthStatus::Authorizing {
                let card = Rect::new(sx + 10.0, 44.0, sw - 20.0, 126.0);
                g.fill_rrect(card, 12.0, Color::white(0.04 * ca));
                g.stroke_rrect(card, 12.0, Color(0.11, 0.84, 0.38, 0.35 * ca), 1.0);
                spinner(g, sx + sw * 0.5, 66.0, 14.0, a.spin_t, a.accent, ca);
                g.text("Autoriz\u{00E1} Nock en tu navegador", Rect::new(sx, 86.0, sw, 18.0), &f.body, T1.fade(ca), Align::Center);
                g.text("El enlace se copi\u{00F3} a tu portapapeles (Ctrl+V)", Rect::new(sx, 104.0, sw, 15.0), &f.tiny, T2.fade(ca), Align::Center);

                let btn_w = 104.0;
                let btn_h = 24.0;
                let b1 = Rect::new(sx + sw * 0.5 - btn_w - 6.0, 126.0, btn_w, btn_h);
                let b2 = Rect::new(sx + sw * 0.5 + 6.0, 126.0, btn_w, btn_h);

                hits.push(Hit { r: b1, act: Act::SpotifyStartAuth });
                let hot_b1 = hot(a, Act::SpotifyStartAuth);
                g.fill_rrect(b1, 6.0, Color::white((if hot_b1 { 0.14 } else { 0.06 }) * ca));
                g.text("Reabrir browser", b1, &f.tiny, (if hot_b1 { T1 } else { T2 }).fade(ca), Align::Center);

                hits.push(Hit { r: b2, act: Act::SpotifyCopyAuthUrl });
                let hot_b2 = hot(a, Act::SpotifyCopyAuthUrl);
                g.fill_rrect(b2, 6.0, Color(0.11, 0.84, 0.38, (if hot_b2 { 0.35 } else { 0.18 }) * ca));
                g.text("Copiar enlace", b2, &f.tiny, Color(0.11, 0.84, 0.38, 1.0).fade(ca), Align::Center);
                return;
            }

            if a.spotify_state.auth_status == SpotifyAuthStatus::Disconnected {
                let card = Rect::new(sx + 10.0, 44.0, sw - 20.0, 126.0);
                g.fill_rrect(card, 12.0, Color::white(0.04 * ca));
                g.icon('\u{E8D6}', Rect::new(sx, 56.0, sw, 24.0), &f.icon22, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
                g.text("Permisos de Spotify Requeridos", Rect::new(sx, 84.0, sw, 20.0), &f.body, T1.fade(ca), Align::Center);
                g.text("Para controlar la reproducci\u{00F3}n y buscar tus temas", Rect::new(sx, 104.0, sw, 16.0), &f.tiny, T3.fade(ca), Align::Center);

                let btn = Rect::new(sx + sw * 0.5 - 90.0, 126.0, 180.0, 28.0);
                hits.push(Hit { r: btn, act: Act::SpotifyStartAuth });
                let hot_btn = hot(a, Act::SpotifyStartAuth);
                g.fill_rrect(btn, 14.0, Color(0.11, 0.84, 0.38, (if hot_btn { 0.95 } else { 0.85 }) * ca));
                g.text("Vincular con Spotify", btn, &f.small, Color(0.0, 0.0, 0.0, 1.0), Align::Center);
                return;
            }

            let box_r = Rect::new(sx + 4.0, 36.0, sw - 8.0, 26.0);
            hits.push(Hit { r: box_r, act: Act::SpotifyTab(SpotifyView::Search) });
            let is_focused = a.entering.is_some();
            g.fill_rrect(box_r, 8.0, Color::white(if is_focused { 0.10 } else { 0.05 } * ca));
            g.stroke_rrect(box_r, 8.0, Color(0.11, 0.84, 0.38, if is_focused { 0.6 } else { 0.2 } * ca), 1.0);
            g.icon('\u{E721}', Rect::new(box_r.x + 8.0, box_r.y + 4.0, 18.0, 18.0), &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

            let q = &a.spotify_search_query;
            let cursor = if is_focused && (a.spin_t * 2.5).fract() < 0.5 { "|" } else { "" };
            if q.is_empty() {
                g.text("Buscar canciones, \u{00E1}lbumes o artistas...", Rect::new(box_r.x + 30.0, box_r.y + 3.0, box_r.w - 60.0, 20.0), &f.small, T3.fade(ca), Align::Left);
            } else {
                g.text(&format!("{}{}", q, cursor), Rect::new(box_r.x + 30.0, box_r.y + 3.0, box_r.w - 60.0, 20.0), &f.small, T1.fade(ca), Align::Left);
            }

            if !q.is_empty() {
                let clr = Rect::new(box_r.x + box_r.w - 24.0, box_r.y + 3.0, 20.0, 20.0);
                hits.push(Hit { r: clr, act: Act::SpotifySearchClear });
                g.text("\u{2715}", clr, &f.tiny, (if hot(a, Act::SpotifySearchClear) { T1 } else { T3 }).fade(ca), Align::Center);
            }

            // Filter Chips: [ Todos | Canciones | Álbumes | Artistas | Playlists ]
            use crate::spotify::SearchFilter;
            let filters = [
                (SearchFilter::All, "Todos"),
                (SearchFilter::Tracks, "Canciones"),
                (SearchFilter::Albums, "\u{00C1}lbumes"),
                (SearchFilter::Artists, "Artistas"),
                (SearchFilter::Playlists, "Playlists"),
            ];
            let chip_gap = 4.0;
            let chip_w = ((sw - 8.0 - chip_gap * 4.0) / 5.0).floor();
            let chips_y = 65.0;
            let chips_h = 20.0;
            for (i, &(f_val, f_lbl)) in filters.iter().enumerate() {
                let cr = Rect::new(sx + 4.0 + i as f32 * (chip_w + chip_gap), chips_y, chip_w, chips_h);
                hits.push(Hit { r: cr, act: Act::SpotifySelectSearchFilter(f_val) });
                let is_sel = a.spotify_state.search_filter == f_val;
                let is_hot_chip = hot(a, Act::SpotifySelectSearchFilter(f_val));
                if is_sel {
                    g.fill_rrect(cr, 10.0, Color(0.11, 0.84, 0.38, 0.22 * ca));
                    g.stroke_rrect(cr, 10.0, Color(0.11, 0.84, 0.38, 0.55 * ca), 1.0);
                } else if is_hot_chip {
                    g.fill_rrect(cr, 10.0, Color::white(0.10 * ca));
                } else {
                    g.fill_rrect(cr, 10.0, Color::white(0.04 * ca));
                }
                let txt_col = if is_sel {
                    Color(0.11, 0.84, 0.38, 1.0)
                } else if is_hot_chip {
                    T1
                } else {
                    T3
                };
                g.text(f_lbl, cr, &f.tiny, txt_col.fade(ca), Align::Center);
            }

            let list_y = 89.0;
            let list_h = 105.0;
            let list_r = Rect::new(sx + 4.0, list_y, sw - 8.0, list_h);

            let show_tracks = matches!(a.spotify_state.search_filter, SearchFilter::All | SearchFilter::Tracks);
            let show_albums = matches!(a.spotify_state.search_filter, SearchFilter::All | SearchFilter::Albums);
            let show_artists = matches!(a.spotify_state.search_filter, SearchFilter::All | SearchFilter::Artists);
            let show_playlists = matches!(a.spotify_state.search_filter, SearchFilter::All | SearchFilter::Playlists);
            let is_all = a.spotify_state.search_filter == SearchFilter::All;

            let has_any_results = !a.spotify_state.search_results.is_empty()
                || !a.spotify_state.search_albums.is_empty()
                || !a.spotify_state.search_artists.is_empty()
                || !a.spotify_state.search_playlists.is_empty();

            if a.spotify_state.search_loading {
                spinner(g, sx + sw * 0.5, list_y + 35.0, 16.0, a.spin_t, a.accent, ca);
                g.text("Buscando en Spotify...", Rect::new(sx, list_y + 58.0, sw, 18.0), &f.tiny, T2.fade(ca), Align::Center);
            } else if !has_any_results {
                if q.is_empty() {
                    g.icon('\u{E721}', Rect::new(sx, list_y + 15.0, sw, 26.0), &f.icon22, T3.fade(ca));
                    g.text("Escrib\u{00ED} para buscar en todo Spotify", Rect::new(sx, list_y + 45.0, sw, 20.0), &f.body, T2.fade(ca), Align::Center);
                    g.text("\u{21B5} Enter reproduce el primer resultado", Rect::new(sx, list_y + 68.0, sw, 18.0), &f.tiny, T3.fade(ca), Align::Center);
                } else {
                    g.text(&format!("No se encontraron resultados para \"{}\"", q), Rect::new(sx, list_y + 40.0, sw, 20.0), &f.small, T3.fade(ca), Align::Center);
                }
            } else {
                let mut total_content_h = 0.0;
                if show_tracks && !a.spotify_state.search_results.is_empty() {
                    if is_all { total_content_h += 18.0; }
                    total_content_h += a.spotify_state.search_results.len() as f32 * 31.0;
                }
                if show_albums && !a.spotify_state.search_albums.is_empty() {
                    if is_all { total_content_h += 18.0; }
                    total_content_h += a.spotify_state.search_albums.len() as f32 * 34.0;
                }
                if show_artists && !a.spotify_state.search_artists.is_empty() {
                    if is_all { total_content_h += 18.0; }
                    total_content_h += a.spotify_state.search_artists.len() as f32 * 32.0;
                }
                if show_playlists && !a.spotify_state.search_playlists.is_empty() {
                    if is_all { total_content_h += 18.0; }
                    total_content_h += a.spotify_state.search_playlists.len() as f32 * 34.0;
                }

                let row_w = if total_content_h > list_h { sw - 14.0 } else { sw - 8.0 };

                g.with_clip(list_r, || {
                    let mut cur_y = list_y - a.spotify_search_scroll;

                    // 1. CANCIONES
                    if show_tracks && !a.spotify_state.search_results.is_empty() {
                        if is_all {
                            if cur_y + 16.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                                g.text("CANCIONES", Rect::new(sx + 6.0, cur_y + 2.0, row_w, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.9 * ca), Align::Left);
                            }
                            cur_y += 18.0;
                        }
                        for (idx, track) in a.spotify_state.search_results.iter().enumerate() {
                            let ry = cur_y;
                            let rh = 28.0;
                            cur_y += 31.0;
                            if ry + rh < list_r.y || ry > list_r.y + list_r.h {
                                continue;
                            }
                            let row_r = Rect::new(sx + 4.0, ry, row_w, rh);
                            let is_hot_row = hot(a, Act::SpotifyPlay(idx));
                            g.fill_rrect(row_r, 6.0, Color::white(if is_hot_row { 0.08 } else { 0.03 } * ca));

                            let hit_top = ry.max(list_r.y);
                            let hit_bot = (ry + rh).min(list_r.y + list_r.h);
                            if hit_bot > hit_top {
                                hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w - 55.0, hit_bot - hit_top), act: Act::SpotifyPlay(idx) });
                            }

                            g.icon('\u{E8D6}', Rect::new(row_r.x + 6.0, row_r.y + 5.0, 18.0, 18.0), &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
                            let info_w = row_r.w - 68.0;
                            g.text(&track.name, Rect::new(row_r.x + 28.0, row_r.y + 1.0, info_w, 14.0), &f.small, T1.fade(ca), Align::Left);
                            let dur_str = fmt_time(track.duration_s as f64);
                            let sub_info = format!("{} \u{2022} {}", track.artist, dur_str);
                            g.text(&sub_info, Rect::new(row_r.x + 28.0, row_r.y + 14.0, info_w, 12.0), &f.tiny, T3.fade(ca), Align::Left);

                            // Like button
                            let like_btn = Rect::new(row_r.x + row_r.w - 52.0, row_r.y + 3.0, 22.0, 22.0);
                            if like_btn.cy() >= list_r.y && like_btn.cy() <= list_r.y + list_r.h {
                                hits.push(Hit { r: like_btn, act: Act::SpotifyLikeTrack(idx) });
                            }
                            let hot_like = hot(a, Act::SpotifyLikeTrack(idx));
                            let (heart_ch, heart_col) = if track.liked {
                                ('\u{EB52}', Color(0.11, 0.84, 0.38, 1.0))
                            } else {
                                ('\u{EB51}', Color::white(if hot_like { 0.85 } else { 0.35 }))
                            };
                            g.icon(heart_ch, Rect::new(like_btn.x + 4.0, like_btn.y + 4.0, 14.0, 14.0), &f.icon14, heart_col.fade(ca));

                            // Play button
                            let play_btn = Rect::new(row_r.x + row_r.w - 26.0, row_r.y + 3.0, 22.0, 22.0);
                            if play_btn.cy() >= list_r.y && play_btn.cy() <= list_r.y + list_r.h {
                                hits.push(Hit { r: play_btn, act: Act::SpotifyPlay(idx) });
                            }
                            let hot_play = hot(a, Act::SpotifyPlay(idx));
                            g.fill_rrect(play_btn, 11.0, Color(0.11, 0.84, 0.38, if hot_play { 0.95 } else { 0.20 } * ca));
                            g.icon('\u{E768}', Rect::new(play_btn.x + 5.0, play_btn.y + 5.0, 12.0, 12.0), &f.icon14, if hot_play { Color(0.0, 0.0, 0.0, 1.0) } else { Color(0.11, 0.84, 0.38, 1.0) }.fade(ca));
                        }
                    }

                    // 2. ALBUMES
                    if show_albums && !a.spotify_state.search_albums.is_empty() {
                        if is_all {
                            if cur_y + 16.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                                g.text("\u{00C1}LBUMES", Rect::new(sx + 6.0, cur_y + 2.0, row_w, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.9 * ca), Align::Left);
                            }
                            cur_y += 18.0;
                        }
                        for (idx, alb) in a.spotify_state.search_albums.iter().enumerate() {
                            let ry = cur_y;
                            let rh = 31.0;
                            cur_y += 34.0;
                            if ry + rh < list_r.y || ry > list_r.y + list_r.h {
                                continue;
                            }
                            let row_r = Rect::new(sx + 4.0, ry, row_w, rh);
                            let is_hot_row = hot(a, Act::SpotifyOpenAlbum(idx));
                            g.fill_rrect(row_r, 6.0, Color::white(if is_hot_row { 0.09 } else { 0.03 } * ca));

                            let hit_top = ry.max(list_r.y);
                            let hit_bot = (ry + rh).min(list_r.y + list_r.h);
                            if hit_bot > hit_top {
                                hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w, hit_bot - hit_top), act: Act::SpotifyOpenAlbum(idx) });
                            }

                            let icon_box = Rect::new(row_r.x + 5.0, row_r.y + 4.0, 23.0, 23.0);
                            g.fill_rrect(icon_box, 4.0, Color::white(0.06 * ca));
                            g.icon('\u{E93C}', icon_box, &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                            let info_w = row_r.w - 65.0;
                            g.text(&alb.name, Rect::new(row_r.x + 32.0, row_r.y + 2.0, info_w, 14.0), &f.small, T1.fade(ca), Align::Left);
                            let sub_alb = if alb.year.is_empty() {
                                format!("{} \u{2022} {} temas", alb.artist, alb.track_count)
                            } else {
                                format!("{} \u{2022} {} \u{2022} {} temas", alb.artist, alb.year, alb.track_count)
                            };
                            g.text(&sub_alb, Rect::new(row_r.x + 32.0, row_r.y + 16.0, info_w, 12.0), &f.tiny, T3.fade(ca), Align::Left);

                            g.icon('\u{E76C}', Rect::new(row_r.x + row_r.w - 24.0, row_r.y + 8.0, 16.0, 16.0), &f.icon14, (if is_hot_row { T1 } else { T3 }).fade(ca));
                        }
                    }

                    // 3. ARTISTAS
                    if show_artists && !a.spotify_state.search_artists.is_empty() {
                        if is_all {
                            if cur_y + 16.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                                g.text("ARTISTAS", Rect::new(sx + 6.0, cur_y + 2.0, row_w, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.9 * ca), Align::Left);
                            }
                            cur_y += 18.0;
                        }
                        for (idx, art) in a.spotify_state.search_artists.iter().enumerate() {
                            let ry = cur_y;
                            let rh = 29.0;
                            cur_y += 32.0;
                            if ry + rh < list_r.y || ry > list_r.y + list_r.h {
                                continue;
                            }
                            let row_r = Rect::new(sx + 4.0, ry, row_w, rh);
                            let is_hot_row = hot(a, Act::SpotifyOpenArtist(idx));
                            g.fill_rrect(row_r, 6.0, Color::white(if is_hot_row { 0.09 } else { 0.03 } * ca));

                            let hit_top = ry.max(list_r.y);
                            let hit_bot = (ry + rh).min(list_r.y + list_r.h);
                            if hit_bot > hit_top {
                                hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w, hit_bot - hit_top), act: Act::SpotifyOpenArtist(idx) });
                            }

                            let icon_box = Rect::new(row_r.x + 5.0, row_r.y + 4.0, 21.0, 21.0);
                            g.fill_rrect(icon_box, 10.5, Color(0.11, 0.84, 0.38, 0.20 * ca));
                            g.icon('\u{E77B}', icon_box, &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                            let info_w = row_r.w - 65.0;
                            g.text(&art.name, Rect::new(row_r.x + 32.0, row_r.y + 2.0, info_w, 14.0), &f.small, T1.fade(ca), Align::Left);
                            g.text("Artista \u{2022} Ver discograf\u{00ED}a", Rect::new(row_r.x + 32.0, row_r.y + 15.0, info_w, 12.0), &f.tiny, T3.fade(ca), Align::Left);

                            g.icon('\u{E76C}', Rect::new(row_r.x + row_r.w - 24.0, row_r.y + 7.0, 16.0, 16.0), &f.icon14, (if is_hot_row { T1 } else { T3 }).fade(ca));
                        }
                    }

                    // 4. PLAYLISTS
                    if show_playlists && !a.spotify_state.search_playlists.is_empty() {
                        if is_all {
                            if cur_y + 16.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                                g.text("PLAYLISTS", Rect::new(sx + 6.0, cur_y + 2.0, row_w, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.9 * ca), Align::Left);
                            }
                            cur_y += 18.0;
                        }
                        for (idx, pl) in a.spotify_state.search_playlists.iter().enumerate() {
                            let ry = cur_y;
                            let rh = 31.0;
                            cur_y += 34.0;
                            if ry + rh < list_r.y || ry > list_r.y + list_r.h {
                                continue;
                            }
                            let row_r = Rect::new(sx + 4.0, ry, row_w, rh);
                            let is_hot_row = hot(a, Act::SpotifyOpenSearchPlaylist(idx));
                            g.fill_rrect(row_r, 6.0, Color::white(if is_hot_row { 0.09 } else { 0.03 } * ca));

                            let hit_top = ry.max(list_r.y);
                            let hit_bot = (ry + rh).min(list_r.y + list_r.h);
                            if hit_bot > hit_top {
                                hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w, hit_bot - hit_top), act: Act::SpotifyOpenSearchPlaylist(idx) });
                            }

                            let icon_box = Rect::new(row_r.x + 5.0, row_r.y + 4.0, 23.0, 23.0);
                            g.fill_rrect(icon_box, 4.0, Color::white(0.06 * ca));
                            g.icon('\u{E8F1}', icon_box, &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                            let info_w = row_r.w - 65.0;
                            g.text(&pl.name, Rect::new(row_r.x + 32.0, row_r.y + 2.0, info_w, 14.0), &f.small, T1.fade(ca), Align::Left);
                            let sub_pl = format!("{} \u{2022} {} temas", pl.owner, pl.track_count);
                            g.text(&sub_pl, Rect::new(row_r.x + 32.0, row_r.y + 16.0, info_w, 12.0), &f.tiny, T3.fade(ca), Align::Left);

                            let chev_btn = Rect::new(row_r.x + row_r.w - 26.0, row_r.y + 5.0, 22.0, 22.0);
                            g.icon('\u{E76C}', chev_btn, &f.icon14, if is_hot_row { Color(0.11, 0.84, 0.38, 1.0) } else { T3 }.fade(ca));
                        }
                    }
                });

                // Scrollbar indicator
                if total_content_h > list_h {
                    let sb_x = sx + sw - 6.0;
                    let sb_track = Rect::new(sb_x, list_y, 3.0, list_h);
                    g.fill_rrect(sb_track, 1.5, Color::white(0.04 * ca));
                    let bar_h = ((list_h / total_content_h) * list_h).max(18.0);
                    let max_scroll = total_content_h - list_h;
                    let scroll_frac = if max_scroll > 0.0 { (a.spotify_search_scroll / max_scroll).clamp(0.0, 1.0) } else { 0.0 };
                    let bar_y = list_y + scroll_frac * (list_h - bar_h);
                    let thumb = Rect::new(sb_x, bar_y, 3.0, bar_h);
                    g.fill_rrect(thumb, 1.5, Color::white(0.25 * ca));
                }
            }
            return;
        }
        SpotifyView::Playlists => {
            use crate::spotify::SpotifyAuthStatus;
            if a.spotify_state.auth_status == SpotifyAuthStatus::Authorizing {
                let card = Rect::new(sx + 10.0, 44.0, sw - 20.0, 126.0);
                g.fill_rrect(card, 12.0, Color::white(0.04 * ca));
                g.stroke_rrect(card, 12.0, Color(0.11, 0.84, 0.38, 0.35 * ca), 1.0);
                spinner(g, sx + sw * 0.5, 66.0, 14.0, a.spin_t, a.accent, ca);
                g.text("Autoriz\u{00E1} Nock en tu navegador", Rect::new(sx, 86.0, sw, 18.0), &f.body, T1.fade(ca), Align::Center);
                g.text("El enlace se copi\u{00F3} a tu portapapeles (Ctrl+V)", Rect::new(sx, 104.0, sw, 15.0), &f.tiny, T2.fade(ca), Align::Center);

                let btn_w = 104.0;
                let btn_h = 24.0;
                let b1 = Rect::new(sx + sw * 0.5 - btn_w - 6.0, 126.0, btn_w, btn_h);
                let b2 = Rect::new(sx + sw * 0.5 + 6.0, 126.0, btn_w, btn_h);

                hits.push(Hit { r: b1, act: Act::SpotifyStartAuth });
                let hot_b1 = hot(a, Act::SpotifyStartAuth);
                g.fill_rrect(b1, 6.0, Color::white((if hot_b1 { 0.14 } else { 0.06 }) * ca));
                g.text("Reabrir browser", b1, &f.tiny, (if hot_b1 { T1 } else { T2 }).fade(ca), Align::Center);

                hits.push(Hit { r: b2, act: Act::SpotifyCopyAuthUrl });
                let hot_b2 = hot(a, Act::SpotifyCopyAuthUrl);
                g.fill_rrect(b2, 6.0, Color(0.11, 0.84, 0.38, (if hot_b2 { 0.35 } else { 0.18 }) * ca));
                g.text("Copiar enlace", b2, &f.tiny, Color(0.11, 0.84, 0.38, 1.0).fade(ca), Align::Center);
                return;
            }

            if a.spotify_state.auth_status == SpotifyAuthStatus::Disconnected {
                let card = Rect::new(sx + 10.0, 44.0, sw - 20.0, 126.0);
                g.fill_rrect(card, 12.0, Color::white(0.04 * ca));
                g.icon('\u{E8D6}', Rect::new(sx, 56.0, sw, 24.0), &f.icon22, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
                g.text("Permisos de Spotify Requeridos", Rect::new(sx, 84.0, sw, 20.0), &f.body, T1.fade(ca), Align::Center);
                g.text("Para acceder a tus playlists y biblioteca", Rect::new(sx, 104.0, sw, 16.0), &f.tiny, T3.fade(ca), Align::Center);

                let btn = Rect::new(sx + sw * 0.5 - 90.0, 126.0, 180.0, 28.0);
                hits.push(Hit { r: btn, act: Act::SpotifyStartAuth });
                let hot_btn = hot(a, Act::SpotifyStartAuth);
                g.fill_rrect(btn, 14.0, Color(0.11, 0.84, 0.38, (if hot_btn { 0.95 } else { 0.85 }) * ca));
                g.text("Vincular con Spotify", btn, &f.small, Color(0.0, 0.0, 0.0, 1.0), Align::Center);
                return;
            }

            if a.spotify_state.playlists_loading && a.spotify_state.playlists.is_empty() {
                spinner(g, sx + sw * 0.5, 96.0, 16.0, a.spin_t, a.accent, ca);
                g.text("Cargando tus playlists...", Rect::new(sx, 118.0, sw, 20.0), &f.small, T2.fade(ca), Align::Center);
                return;
            }

            let list_y = 38.0;
            let list_h = 150.0;
            let list_r = Rect::new(sx, list_y, sw, list_h);

            let row_h = 34.0;
            let row_step = 37.0;
            let n_total = 1 + a.spotify_state.playlists.len();
            let total_content_h = (n_total as f32 * row_step - 3.0).max(0.0);
            let row_w = if total_content_h > list_h { sw - 10.0 } else { sw - 4.0 };

            g.with_clip(list_r, || {
                // Item 0: Canciones que te gustan (Liked Songs / Biblioteca)
                let ry0 = list_y - a.spotify_playlists_scroll;
                if ry0 + row_h >= list_r.y && ry0 <= list_r.y + list_r.h {
                    let r0 = Rect::new(sx + 2.0, ry0, row_w, row_h);
                    let hot0 = hot(a, Act::SpotifyOpenPlaylist(0));
                    hits.push(Hit { r: r0, act: Act::SpotifyOpenPlaylist(0) });
                    if hot0 {
                        g.fill_rrect(r0, 8.0, Color::white(0.07 * ca));
                    }

                    // Green heart badge
                    let badge = Rect::new(r0.x + 3.0, r0.y + 4.0, 26.0, 26.0);
                    g.fill_rrect(badge, 6.0, Color(0.11, 0.84, 0.38, 0.22 * ca));
                    g.icon('\u{EB52}', badge, &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                    let tx = r0.x + 36.0;
                    let tw = row_w - 70.0;
                    g.text("Canciones que te gustan", Rect::new(tx, r0.y + 2.0, tw, 17.0), &f.body, (if hot0 { Color(0.11, 0.84, 0.38, 1.0) } else { T1 }).fade(ca), Align::Left);
                    g.text("Tu colecci\u{00F3}n personal", Rect::new(tx, r0.y + 18.0, tw, 14.0), &f.tiny, T3.fade(ca), Align::Left);

                    // Chevron icon
                    let pb = Rect::new(r0.x + row_w - 28.0, r0.y + 4.0, 26.0, 26.0);
                    g.icon('\u{E76C}', pb, &f.icon14, (if hot0 { Color(0.11, 0.84, 0.38, 1.0) } else { T3 }).fade(ca));
                }

                // Items 1..N: User Playlists
                for (idx, pl) in a.spotify_state.playlists.iter().enumerate() {
                    let item_idx = idx + 1;
                    let ry = list_y - a.spotify_playlists_scroll + item_idx as f32 * row_step;
                    if ry + row_h < list_r.y || ry > list_r.y + list_r.h {
                        continue;
                    }

                    let rr = Rect::new(sx + 2.0, ry, row_w, row_h);
                    let is_hot = hot(a, Act::SpotifyOpenPlaylist(item_idx));
                    hits.push(Hit { r: rr, act: Act::SpotifyOpenPlaylist(item_idx) });
                    if is_hot {
                        g.fill_rrect(rr, 8.0, Color::white(0.06 * ca));
                    }

                    // Playlist icon badge
                    let badge = Rect::new(rr.x + 3.0, rr.y + 4.0, 26.0, 26.0);
                    g.fill_rrect(badge, 6.0, Color::white(0.06 * ca));
                    g.icon('\u{E8F1}', badge, &f.icon14, (if is_hot { Color(0.11, 0.84, 0.38, 1.0) } else { T2 }).fade(ca));

                    let tx = rr.x + 36.0;
                    let tw = row_w - 70.0;
                    g.text(&pl.name, Rect::new(tx, rr.y + 2.0, tw, 17.0), &f.body, (if is_hot { Color(0.11, 0.84, 0.38, 1.0) } else { T1 }).fade(ca), Align::Left);
                    let meta = format!("{} temas \u{2022} {}", pl.track_count, pl.owner);
                    g.text(&meta, Rect::new(tx, rr.y + 18.0, tw, 14.0), &f.tiny, T3.fade(ca), Align::Left);

                    // Chevron icon
                    let pb = Rect::new(rr.x + row_w - 28.0, rr.y + 4.0, 26.0, 26.0);
                    g.icon('\u{E76C}', pb, &f.icon14, (if is_hot { Color(0.11, 0.84, 0.38, 1.0) } else { T3 }).fade(ca));
                }
            });

            // Scrollbar indicator
            if total_content_h > list_h {
                let sb_x = sx + sw - 5.0;
                let sb_track = Rect::new(sb_x, list_y, 3.0, list_h);
                g.fill_rrect(sb_track, 1.5, Color::white(0.04 * ca));
                let bar_h = ((list_h / total_content_h) * list_h).max(18.0);
                let max_scroll = total_content_h - list_h;
                let scroll_frac = if max_scroll > 0.0 { (a.spotify_playlists_scroll / max_scroll).clamp(0.0, 1.0) } else { 0.0 };
                let bar_y = list_y + scroll_frac * (list_h - bar_h);
                let thumb = Rect::new(sb_x, bar_y, 3.0, bar_h);
                g.fill_rrect(thumb, 1.5, Color::white(0.25 * ca));
            }
            return;
        }
        SpotifyView::Queue => {
            if a.spotify_state.queue_loading && a.spotify_state.queue.is_empty() && a.spotify_state.queue_current.is_none() {
                spinner(g, sx + sw * 0.5, 96.0, 16.0, a.spin_t, a.accent, ca);
                g.text("Cargando cola de reproducci\u{00F3}n...", Rect::new(sx, 118.0, sw, 20.0), &f.small, T2.fade(ca), Align::Center);
                return;
            }

            if a.spotify_state.queue.is_empty() && a.spotify_state.queue_current.is_none() {
                let q_box = Rect::new(sx + 10.0, 60.0, sw - 20.0, 90.0);
                g.fill_rrect(q_box, 12.0, Color::white(0.04 * ca));
                g.icon('\u{EA55}', Rect::new(sx, 78.0, sw, 26.0), &f.icon22, Color(0.11, 0.84, 0.38, 0.8).fade(ca));
                g.text("No hay m\u{00E1}s temas en cola", Rect::new(sx, 110.0, sw, 20.0), &f.body, T1.fade(ca), Align::Center);
                g.text("Busc\u{00E1} una canci\u{00F3}n o reproduc\u{00ED} una playlist", Rect::new(sx, 128.0, sw, 18.0), &f.tiny, T3.fade(ca), Align::Center);
                return;
            }

            let list_y = 38.0;
            let list_h = 150.0;
            let list_r = Rect::new(sx, list_y, sw, list_h);

            let has_cur = a.spotify_state.queue_current.is_some();
            let cur_section_h = if has_cur { 58.0 } else { 0.0 };
            let has_upcoming = !a.spotify_state.queue.is_empty();
            let upc_header_h = if has_upcoming { 20.0 } else { 0.0 };
            let row_step = 37.0;
            let row_h = 34.0;
            let upcoming_h = a.spotify_state.queue.len() as f32 * row_step;
            let total_content_h = (cur_section_h + upc_header_h + upcoming_h - 4.0).max(0.0);
            let row_w = if total_content_h > list_h { sw - 10.0 } else { sw - 4.0 };

            g.with_clip(list_r, || {
                let mut cur_y = list_y - a.spotify_queue_scroll;

                // 1. "SONANDO AHORA" Section
                if let Some(cur) = &a.spotify_state.queue_current {
                    if cur_y + 54.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                        g.text("SONANDO AHORA", Rect::new(sx + 3.0, cur_y, 140.0, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.95 * ca), Align::Left);
                        let card_r = Rect::new(sx + 2.0, cur_y + 15.0, row_w, row_h);
                        g.fill_rrect(card_r, 8.0, Color(0.11, 0.84, 0.38, 0.12 * ca));
                        g.stroke_rrect(card_r, 8.0, Color(0.11, 0.84, 0.38, 0.30 * ca), 1.0);

                        let badge = Rect::new(card_r.x + 3.0, card_r.y + 4.0, 26.0, 26.0);
                        g.fill_rrect(badge, 6.0, Color(0.11, 0.84, 0.38, 0.25 * ca));
                        g.icon('\u{EC26}', badge, &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                        let tx = card_r.x + 36.0;
                        let tw = row_w - 82.0;
                        g.text(&cur.name, Rect::new(tx, card_r.y + 2.0, tw, 17.0), &f.body, T1.fade(ca), Align::Left);
                        let sub = if cur.artist.is_empty() { "Spotify" } else { &cur.artist };
                        g.text(sub, Rect::new(tx, card_r.y + 18.0, tw, 14.0), &f.tiny, T2.fade(ca), Align::Left);

                        if cur.duration_s > 0 {
                            let dur_str = format!("{}:{:02}", cur.duration_s / 60, cur.duration_s % 60);
                            g.text(&dur_str, Rect::new(card_r.x + row_w - 44.0, card_r.y + 10.0, 40.0, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.8 * ca), Align::Right);
                        }
                    }
                    cur_y += 58.0;
                }

                // 2. "A CONTINUACIÓN" Section
                if has_upcoming {
                    if cur_y + 16.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                        let header_txt = format!("A CONTINUACI\u{00D3}N ({})", a.spotify_state.queue.len());
                        g.text(&header_txt, Rect::new(sx + 3.0, cur_y, 160.0, 14.0), &f.tiny, T3.fade(ca), Align::Left);
                    }
                    cur_y += 18.0;

                    for (i, track) in a.spotify_state.queue.iter().enumerate() {
                        let ry = cur_y;
                        cur_y += row_step;

                        if ry + row_h < list_r.y || ry > list_r.y + list_r.h {
                            continue;
                        }

                        let rr = Rect::new(sx + 2.0, ry, row_w, row_h);
                        let is_hot = hot(a, Act::SpotifyPlayQueue(i));
                        hits.push(Hit { r: rr, act: Act::SpotifyPlayQueue(i) });
                        if is_hot {
                            g.fill_rrect(rr, 8.0, Color::white(0.06 * ca));
                        }

                        // Index badge
                        let badge = Rect::new(rr.x + 3.0, rr.y + 4.0, 26.0, 26.0);
                        g.fill_rrect(badge, 6.0, Color::white(0.06 * ca));
                        let idx_str = format!("{}", i + 1);
                        g.text(&idx_str, Rect::new(badge.x, badge.y + 5.0, badge.w, 16.0), &f.tiny, (if is_hot { Color(0.11, 0.84, 0.38, 1.0) } else { T2 }).fade(ca), Align::Center);

                        let tx = rr.x + 36.0;
                        let tw = row_w - 82.0;
                        g.text(&track.name, Rect::new(tx, rr.y + 2.0, tw, 17.0), &f.body, (if is_hot { Color(0.11, 0.84, 0.38, 1.0) } else { T1 }).fade(ca), Align::Left);
                        let sub = if track.artist.is_empty() { "Spotify" } else { &track.artist };
                        g.text(sub, Rect::new(tx, rr.y + 18.0, tw, 14.0), &f.tiny, T3.fade(ca), Align::Left);

                        // Right side: Duration or Hover Play button
                        let right_box = Rect::new(rr.x + row_w - 38.0, rr.y + 4.0, 34.0, 26.0);
                        if is_hot {
                            let pb = Rect::new(rr.x + row_w - 28.0, rr.y + 4.0, 26.0, 26.0);
                            g.fill_rrect(pb, 13.0, Color(0.11, 0.84, 0.38, 0.25 * ca));
                            g.icon('\u{E768}', pb, &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
                        } else if track.duration_s > 0 {
                            let dur_str = format!("{}:{:02}", track.duration_s / 60, track.duration_s % 60);
                            g.text(&dur_str, Rect::new(right_box.x, right_box.y + 6.0, right_box.w, 14.0), &f.tiny, T3.fade(ca), Align::Right);
                        }
                    }
                }
            });

            // Scrollbar
            if total_content_h > list_h {
                let sb_x = sx + sw - 5.0;
                let track_bg = Rect::new(sb_x, list_y, 3.0, list_h);
                g.fill_rrect(track_bg, 1.5, Color::white(0.06 * ca));

                let bar_h = ((list_h / total_content_h) * list_h).max(18.0);
                let scroll_ratio = a.spotify_queue_scroll / (total_content_h - list_h);
                let bar_y = list_y + scroll_ratio * (list_h - bar_h);
                let thumb = Rect::new(sb_x, bar_y, 3.0, bar_h);
                g.fill_rrect(thumb, 1.5, Color::white(0.25 * ca));
            }
            return;
        }
        SpotifyView::Connect => {
            if a.spotify_state.devices_loading && a.spotify_state.devices.is_empty() {
                spinner(g, sx + sw * 0.5, 96.0, 16.0, a.spin_t, a.accent, ca);
                g.text("Buscando dispositivos Spotify Connect...", Rect::new(sx, 118.0, sw, 20.0), &f.small, T2.fade(ca), Align::Center);
                return;
            }

            if a.spotify_state.devices.is_empty() {
                let c_box = Rect::new(sx + 10.0, 60.0, sw - 20.0, 90.0);
                g.fill_rrect(c_box, 12.0, Color::white(0.04 * ca));
                g.icon('\u{E7F4}', Rect::new(sx, 78.0, sw, 26.0), &f.icon22, Color(0.11, 0.84, 0.38, 0.8).fade(ca));
                g.text("No se encontraron dispositivos", Rect::new(sx, 110.0, sw, 20.0), &f.body, T1.fade(ca), Align::Center);
                g.text("Abr\u{00ED} Spotify en tu cel, PC o Smart TV", Rect::new(sx, 128.0, sw, 18.0), &f.tiny, T3.fade(ca), Align::Center);
                return;
            }

            let list_y = 38.0;
            let list_h = 150.0;
            let list_r = Rect::new(sx, list_y, sw, list_h);

            let row_h = 40.0;
            let row_step = 44.0;
            let n_total = a.spotify_state.devices.len();
            let total_content_h = (n_total as f32 * row_step - 4.0).max(0.0);
            let row_w = if total_content_h > list_h { sw - 10.0 } else { sw - 4.0 };

            g.with_clip(list_r, || {
                for (i, dev) in a.spotify_state.devices.iter().enumerate() {
                    let ry = list_y + i as f32 * row_step - a.spotify_devices_scroll;
                    if ry + row_h < list_r.y || ry > list_r.y + list_r.h {
                        continue;
                    }

                    let rr = Rect::new(sx + 2.0, ry, row_w, row_h);
                    let is_hot = hot(a, Act::SpotifyTransferDevice(i));
                    hits.push(Hit { r: rr, act: Act::SpotifyTransferDevice(i) });

                    let is_act = dev.is_active;

                    // Row background
                    if is_act {
                        g.fill_rrect(rr, 8.0, Color(0.11, 0.84, 0.38, 0.12 * ca));
                        g.stroke_rrect(rr, 8.0, Color(0.11, 0.84, 0.38, 0.35 * ca), 1.0);
                    } else if is_hot {
                        g.fill_rrect(rr, 8.0, Color::white(0.06 * ca));
                    }

                    // Device type icon glyph
                    let icon_ch = match dev.device_type.to_lowercase().as_str() {
                        "computer" => '\u{E7F8}',
                        "smartphone" => '\u{E8EA}',
                        "tv" => '\u{E7F4}',
                        "speaker" => '\u{E7F5}',
                        "castaudio" | "audiodongle" => '\u{E95A}',
                        _ => '\u{E7F4}',
                    };

                    // Device icon badge
                    let badge = Rect::new(rr.x + 4.0, rr.y + 6.0, 28.0, 28.0);
                    let badge_bg = if is_act { Color(0.11, 0.84, 0.38, 0.25 * ca) } else { Color::white(0.06 * ca) };
                    let icon_col = if is_act { Color(0.11, 0.84, 0.38, 1.0) } else if is_hot { T1 } else { T2 };
                    g.fill_rrect(badge, 6.0, badge_bg);
                    g.icon(icon_ch, badge, &f.icon14, icon_col.fade(ca));

                    let tx = rr.x + 40.0;
                    let tw = row_w - 110.0;
                    let title_col = if is_act { Color(0.11, 0.84, 0.38, 1.0) } else { T1 };
                    g.text(&dev.name, Rect::new(tx, rr.y + 4.0, tw, 18.0), &f.body, title_col.fade(ca), Align::Left);

                    let sub_txt = if is_act {
                        if dev.supports_volume {
                            format!("Reproduciendo ahora \u{00B7} Vol {}%", dev.volume_percent)
                        } else {
                            "Reproduciendo ahora".to_string()
                        }
                    } else {
                        format!("{} \u{00B7} Clic para transferir", dev.device_type)
                    };
                    let sub_col = if is_act { Color(0.11, 0.84, 0.38, 0.85 * ca) } else { T3.fade(ca) };
                    g.text(&sub_txt, Rect::new(tx, rr.y + 22.0, tw, 14.0), &f.tiny, sub_col, Align::Left);

                    // Right side action indicator or active pill
                    let rb = Rect::new(rr.x + row_w - 65.0, rr.y + 10.0, 60.0, 20.0);
                    if is_act {
                        // "Activo" Pill
                        g.fill_rrect(rb, 10.0, Color(0.11, 0.84, 0.38, 0.20 * ca));
                        g.text("ACTIVO", rb, &f.tiny, Color(0.11, 0.84, 0.38, 1.0).fade(ca), Align::Center);
                    } else if is_hot {
                        // "Pasar" Pill
                        g.fill_rrect(rb, 10.0, Color::white(0.12 * ca));
                        g.text("PASAR", rb, &f.tiny, T1.fade(ca), Align::Center);
                    }
                }
            });

            // Scrollbar
            if total_content_h > list_h {
                let sb_x = sx + sw - 5.0;
                let track_bg = Rect::new(sb_x, list_y, 3.0, list_h);
                g.fill_rrect(track_bg, 1.5, Color::white(0.06 * ca));

                let bar_h = ((list_h / total_content_h) * list_h).max(18.0);
                let scroll_ratio = a.spotify_devices_scroll / (total_content_h - list_h);
                let bar_y = list_y + scroll_ratio * (list_h - bar_h);
                let thumb = Rect::new(sb_x, bar_y, 3.0, bar_h);
                g.fill_rrect(thumb, 1.5, Color::white(0.25 * ca));
            }
            return;
        }
        SpotifyView::Detail => {
            if a.spotify_state.detail_loading {
                spinner(g, sx + sw * 0.5, 96.0, 16.0, a.spin_t, a.accent, ca);
                g.text("Cargando detalle de Spotify...", Rect::new(sx, 118.0, sw, 20.0), &f.small, T2.fade(ca), Align::Center);
                return;
            }

            let Some(ref detail) = a.spotify_state.detail_view else {
                g.text("No hay detalle seleccionado", Rect::new(sx, 100.0, sw, 20.0), &f.body, T2.fade(ca), Align::Center);
                return;
            };

            match detail {
                crate::spotify::DetailViewKind::Album { name, artist, year, tracks, .. } => {
                    // Header Card
                    let header_r = Rect::new(sx + 4.0, 36.0, sw - 8.0, 42.0);
                    g.fill_rrect(header_r, 8.0, Color::white(0.04 * ca));

                    let icon_r = Rect::new(header_r.x + 6.0, header_r.y + 6.0, 30.0, 30.0);
                    g.fill_rrect(icon_r, 6.0, Color(0.11, 0.84, 0.38, 0.20 * ca));
                    g.icon('\u{E93C}', icon_r, &f.icon18, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                    let title_w = header_r.w - 150.0;
                    g.text(name, Rect::new(header_r.x + 42.0, header_r.y + 4.0, title_w, 16.0), &f.body, T1.fade(ca), Align::Left);
                    let sub_str = if year.is_empty() {
                        format!("{} \u{2022} {} canciones", artist, tracks.len())
                    } else {
                        format!("{} \u{2022} {} \u{2022} {} canciones", artist, year, tracks.len())
                    };
                    g.text(&sub_str, Rect::new(header_r.x + 42.0, header_r.y + 22.0, title_w, 14.0), &f.tiny, T3.fade(ca), Align::Left);

                    // Green "Reproducir" button
                    let play_all_r = Rect::new(header_r.x + header_r.w - 100.0, header_r.y + 8.0, 94.0, 26.0);
                    hits.push(Hit { r: play_all_r, act: Act::SpotifyPlayDetail });
                    let is_hot_play_all = hot(a, Act::SpotifyPlayDetail);
                    g.fill_rrect(play_all_r, 13.0, Color(0.11, 0.84, 0.38, if is_hot_play_all { 0.95 } else { 0.85 } * ca));
                    g.icon('\u{E768}', Rect::new(play_all_r.x + 8.0, play_all_r.y + 6.0, 14.0, 14.0), &f.icon14, Color(0.0, 0.0, 0.0, 1.0));
                    g.text("Reproducir", Rect::new(play_all_r.x + 24.0, play_all_r.y + 5.0, 64.0, 16.0), &f.tiny, Color(0.0, 0.0, 0.0, 1.0), Align::Left);

                    // Tracklist
                    let list_y = 82.0;
                    let list_h = 106.0;
                    let list_r = Rect::new(sx + 4.0, list_y, sw - 8.0, list_h);

                    let row_h = 26.0;
                    let row_step = 29.0;
                    let total_content_h = (tracks.len() as f32 * row_step - 3.0).max(0.0);
                    let row_w = if total_content_h > list_h { sw - 14.0 } else { sw - 8.0 };

                    g.with_clip(list_r, || {
                        for (idx, track) in tracks.iter().enumerate() {
                            let ry = list_y - a.spotify_detail_scroll + idx as f32 * row_step;
                            if ry + row_h < list_r.y || ry > list_r.y + list_r.h {
                                continue;
                            }
                            let row_r = Rect::new(sx + 4.0, ry, row_w, row_h);
                            let is_hot_row = hot(a, Act::SpotifyPlayDetailTrack(idx));
                            g.fill_rrect(row_r, 5.0, Color::white(if is_hot_row { 0.08 } else { 0.02 } * ca));

                            let hit_top = ry.max(list_r.y);
                            let hit_bot = (ry + row_h).min(list_r.y + list_r.h);
                            if hit_bot > hit_top {
                                hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w, hit_bot - hit_top), act: Act::SpotifyPlayDetailTrack(idx) });
                            }

                            // Track Number
                            let num_str = format!("{}", idx + 1);
                            g.text(&num_str, Rect::new(row_r.x + 4.0, row_r.y + 5.0, 20.0, 16.0), &f.tiny, T3.fade(ca), Align::Center);

                            // Track Title
                            let info_w = row_r.w - 80.0;
                            g.text(&track.name, Rect::new(row_r.x + 28.0, row_r.y + 5.0, info_w, 16.0), &f.small, T1.fade(ca), Align::Left);

                            // Duration
                            let dur_str = fmt_time(track.duration_s as f64);
                            g.text(&dur_str, Rect::new(row_r.x + row_r.w - 55.0, row_r.y + 5.0, 48.0, 16.0), &f.tiny, T3.fade(ca), Align::Right);

                            // Play on hover
                            if is_hot_row {
                                g.icon('\u{E768}', Rect::new(row_r.x + 6.0, row_r.y + 6.0, 14.0, 14.0), &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
                            }
                        }
                    });

                    // Scrollbar
                    if total_content_h > list_h {
                        let sb_x = sx + sw - 6.0;
                        let sb_track = Rect::new(sb_x, list_y, 3.0, list_h);
                        g.fill_rrect(sb_track, 1.5, Color::white(0.04 * ca));
                        let bar_h = ((list_h / total_content_h) * list_h).max(18.0);
                        let max_scroll = total_content_h - list_h;
                        let scroll_frac = if max_scroll > 0.0 { (a.spotify_detail_scroll / max_scroll).clamp(0.0, 1.0) } else { 0.0 };
                        let bar_y = list_y + scroll_frac * (list_h - bar_h);
                        let thumb = Rect::new(sb_x, bar_y, 3.0, bar_h);
                        g.fill_rrect(thumb, 1.5, Color::white(0.25 * ca));
                    }
                }
                crate::spotify::DetailViewKind::Artist { name, top_tracks, albums, .. } => {
                    // Header Card
                    let header_r = Rect::new(sx + 4.0, 36.0, sw - 8.0, 42.0);
                    g.fill_rrect(header_r, 8.0, Color::white(0.04 * ca));

                    let icon_r = Rect::new(header_r.x + 6.0, header_r.y + 6.0, 30.0, 30.0);
                    g.fill_rrect(icon_r, 15.0, Color(0.11, 0.84, 0.38, 0.20 * ca));
                    g.icon('\u{E77B}', icon_r, &f.icon18, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                    let title_w = header_r.w - 150.0;
                    g.text(name, Rect::new(header_r.x + 42.0, header_r.y + 4.0, title_w, 16.0), &f.body, T1.fade(ca), Align::Left);
                    let sub_str = format!("Artista \u{2022} {} temas populares", top_tracks.len());
                    g.text(&sub_str, Rect::new(header_r.x + 42.0, header_r.y + 22.0, title_w, 14.0), &f.tiny, T3.fade(ca), Align::Left);

                    // Green "Reproducir" button
                    let play_all_r = Rect::new(header_r.x + header_r.w - 100.0, header_r.y + 8.0, 94.0, 26.0);
                    hits.push(Hit { r: play_all_r, act: Act::SpotifyPlayDetail });
                    let is_hot_play_all = hot(a, Act::SpotifyPlayDetail);
                    g.fill_rrect(play_all_r, 13.0, Color(0.11, 0.84, 0.38, if is_hot_play_all { 0.95 } else { 0.85 } * ca));
                    g.icon('\u{E768}', Rect::new(play_all_r.x + 8.0, play_all_r.y + 6.0, 14.0, 14.0), &f.icon14, Color(0.0, 0.0, 0.0, 1.0));
                    g.text("Reproducir", Rect::new(play_all_r.x + 24.0, play_all_r.y + 5.0, 64.0, 16.0), &f.tiny, Color(0.0, 0.0, 0.0, 1.0), Align::Left);

                    // Content: Top Tracks + Discography
                    let list_y = 82.0;
                    let list_h = 106.0;
                    let list_r = Rect::new(sx + 4.0, list_y, sw - 8.0, list_h);

                    let total_content_h = (18.0 + top_tracks.len() as f32 * 29.0
                        + if albums.is_empty() { 0.0 } else { 18.0 + albums.len() as f32 * 34.0 }).max(0.0);
                    let row_w = if total_content_h > list_h { sw - 14.0 } else { sw - 8.0 };

                    g.with_clip(list_r, || {
                        let mut cur_y = list_y - a.spotify_detail_scroll;

                        // Section 1: Canciones Populares
                        if cur_y + 16.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                            g.text("POPULARES", Rect::new(sx + 6.0, cur_y + 2.0, row_w, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.9 * ca), Align::Left);
                        }
                        cur_y += 18.0;

                        for (idx, track) in top_tracks.iter().enumerate() {
                            let ry = cur_y;
                            let rh = 26.0;
                            cur_y += 29.0;
                            if ry + rh < list_r.y || ry > list_r.y + list_r.h {
                                continue;
                            }
                            let row_r = Rect::new(sx + 4.0, ry, row_w, rh);
                            let is_hot_row = hot(a, Act::SpotifyPlayDetailTrack(idx));
                            g.fill_rrect(row_r, 5.0, Color::white(if is_hot_row { 0.08 } else { 0.02 } * ca));

                            let hit_top = ry.max(list_r.y);
                            let hit_bot = (ry + rh).min(list_r.y + list_r.h);
                            if hit_bot > hit_top {
                                hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w, hit_bot - hit_top), act: Act::SpotifyPlayDetailTrack(idx) });
                            }

                            let num_str = format!("{}", idx + 1);
                            g.text(&num_str, Rect::new(row_r.x + 4.0, row_r.y + 5.0, 20.0, 16.0), &f.tiny, T3.fade(ca), Align::Center);

                            let info_w = row_r.w - 80.0;
                            g.text(&track.name, Rect::new(row_r.x + 28.0, row_r.y + 5.0, info_w, 16.0), &f.small, T1.fade(ca), Align::Left);

                            let dur_str = fmt_time(track.duration_s as f64);
                            g.text(&dur_str, Rect::new(row_r.x + row_r.w - 55.0, row_r.y + 5.0, 48.0, 16.0), &f.tiny, T3.fade(ca), Align::Right);

                            if is_hot_row {
                                g.icon('\u{E768}', Rect::new(row_r.x + 6.0, row_r.y + 6.0, 14.0, 14.0), &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
                            }
                        }

                        // Section 2: Discografía / Álbumes
                        if !albums.is_empty() {
                            if cur_y + 16.0 >= list_r.y && cur_y <= list_r.y + list_r.h {
                                g.text("\u{00C1}LBUMES Y DISCOGRAF\u{00CD}A", Rect::new(sx + 6.0, cur_y + 2.0, row_w, 14.0), &f.tiny, Color(0.11, 0.84, 0.38, 0.9 * ca), Align::Left);
                            }
                            cur_y += 18.0;

                            for (idx, alb) in albums.iter().enumerate() {
                                let ry = cur_y;
                                let rh = 31.0;
                                cur_y += 34.0;
                                if ry + rh < list_r.y || ry > list_r.y + list_r.h {
                                    continue;
                                }
                                let row_r = Rect::new(sx + 4.0, ry, row_w, rh);
                                let is_hot_row = hot(a, Act::SpotifyOpenAlbum(idx));
                                g.fill_rrect(row_r, 5.0, Color::white(if is_hot_row { 0.08 } else { 0.02 } * ca));

                                let hit_top = ry.max(list_r.y);
                                let hit_bot = (ry + rh).min(list_r.y + list_r.h);
                                if hit_bot > hit_top {
                                    hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w, hit_bot - hit_top), act: Act::SpotifyOpenAlbum(idx) });
                                }

                                let icon_box = Rect::new(row_r.x + 5.0, row_r.y + 4.0, 23.0, 23.0);
                                g.fill_rrect(icon_box, 4.0, Color::white(0.06 * ca));
                                g.icon('\u{E93C}', icon_box, &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                                let info_w = row_r.w - 65.0;
                                g.text(&alb.name, Rect::new(row_r.x + 32.0, row_r.y + 2.0, info_w, 14.0), &f.small, T1.fade(ca), Align::Left);
                                let sub_alb = if alb.year.is_empty() {
                                    format!("{} temas", alb.track_count)
                                } else {
                                    format!("{} \u{2022} {} temas", alb.year, alb.track_count)
                                };
                                g.text(&sub_alb, Rect::new(row_r.x + 32.0, row_r.y + 16.0, info_w, 12.0), &f.tiny, T3.fade(ca), Align::Left);

                                g.icon('\u{E76C}', Rect::new(row_r.x + row_r.w - 22.0, row_r.y + 8.0, 14.0, 14.0), &f.icon14, (if is_hot_row { T1 } else { T3 }).fade(ca));
                            }
                        }
                    });

                    // Scrollbar
                    if total_content_h > list_h {
                        let sb_x = sx + sw - 6.0;
                        let sb_track = Rect::new(sb_x, list_y, 3.0, list_h);
                        g.fill_rrect(sb_track, 1.5, Color::white(0.04 * ca));
                        let bar_h = ((list_h / total_content_h) * list_h).max(18.0);
                        let max_scroll = total_content_h - list_h;
                        let scroll_frac = if max_scroll > 0.0 { (a.spotify_detail_scroll / max_scroll).clamp(0.0, 1.0) } else { 0.0 };
                        let bar_y = list_y + scroll_frac * (list_h - bar_h);
                        let thumb = Rect::new(sb_x, bar_y, 3.0, bar_h);
                        g.fill_rrect(thumb, 1.5, Color::white(0.25 * ca));
                    }
                }
                crate::spotify::DetailViewKind::Playlist { name, owner, is_liked, tracks, .. } => {
                    // Header Card
                    let header_r = Rect::new(sx + 4.0, 36.0, sw - 8.0, 42.0);
                    g.fill_rrect(header_r, 8.0, Color::white(0.04 * ca));

                    let icon_r = Rect::new(header_r.x + 6.0, header_r.y + 6.0, 30.0, 30.0);
                    g.fill_rrect(icon_r, 6.0, Color(0.11, 0.84, 0.38, 0.20 * ca));
                    g.icon(if *is_liked { '\u{EB52}' } else { '\u{E8F1}' }, icon_r, &f.icon18, Color(0.11, 0.84, 0.38, 1.0).fade(ca));

                    let title_w = header_r.w - 150.0;
                    g.text(name, Rect::new(header_r.x + 42.0, header_r.y + 4.0, title_w, 16.0), &f.body, T1.fade(ca), Align::Left);
                    let sub_str = if *is_liked {
                        format!("{} \u{2022} {} canciones", owner, tracks.len())
                    } else {
                        format!("{} \u{2022} {} canciones", owner, tracks.len())
                    };
                    g.text(&sub_str, Rect::new(header_r.x + 42.0, header_r.y + 22.0, title_w, 14.0), &f.tiny, T3.fade(ca), Align::Left);

                    // Green "Reproducir" button
                    let play_all_r = Rect::new(header_r.x + header_r.w - 100.0, header_r.y + 8.0, 94.0, 26.0);
                    hits.push(Hit { r: play_all_r, act: Act::SpotifyPlayDetail });
                    let is_hot_play_all = hot(a, Act::SpotifyPlayDetail);
                    g.fill_rrect(play_all_r, 13.0, Color(0.11, 0.84, 0.38, if is_hot_play_all { 0.95 } else { 0.85 } * ca));
                    g.icon('\u{E768}', Rect::new(play_all_r.x + 8.0, play_all_r.y + 6.0, 14.0, 14.0), &f.icon14, Color(0.0, 0.0, 0.0, 1.0));
                    g.text("Reproducir", Rect::new(play_all_r.x + 24.0, play_all_r.y + 5.0, 64.0, 16.0), &f.tiny, Color(0.0, 0.0, 0.0, 1.0), Align::Left);

                    // Tracklist
                    let list_y = 82.0;
                    let list_h = 106.0;
                    let list_r = Rect::new(sx + 4.0, list_y, sw - 8.0, list_h);

                    if tracks.is_empty() {
                        g.text("No se encontraron canciones en esta playlist", Rect::new(sx, 122.0, sw, 20.0), &f.small, T3.fade(ca), Align::Center);
                    } else {
                        let row_h = 30.0;
                        let row_step = 33.0;
                        let total_content_h = (tracks.len() as f32 * row_step - 3.0).max(0.0);
                        let row_w = if total_content_h > list_h { sw - 14.0 } else { sw - 8.0 };

                        g.with_clip(list_r, || {
                            for (idx, track) in tracks.iter().enumerate() {
                                let ry = list_y - a.spotify_detail_scroll + idx as f32 * row_step;
                                if ry + row_h < list_r.y || ry > list_r.y + list_r.h {
                                    continue;
                                }
                                let row_r = Rect::new(sx + 4.0, ry, row_w, row_h);
                                let is_hot_row = hot(a, Act::SpotifyPlayDetailTrack(idx));
                                let is_cur = a.spotify_state.track_id.as_deref() == Some(track.id.as_str());
                                g.fill_rrect(row_r, 5.0, Color::white(if is_hot_row { 0.09 } else if is_cur { 0.06 } else { 0.02 } * ca));

                                let hit_top = ry.max(list_r.y);
                                let hit_bot = (ry + row_h).min(list_r.y + list_r.h);
                                if hit_bot > hit_top {
                                    hits.push(Hit { r: Rect::new(row_r.x, hit_top, row_r.w, hit_bot - hit_top), act: Act::SpotifyPlayDetailTrack(idx) });
                                }

                                // Track number or Play icon on hover
                                if is_hot_row {
                                    g.icon('\u{E768}', Rect::new(row_r.x + 6.0, row_r.y + 8.0, 14.0, 14.0), &f.icon14, Color(0.11, 0.84, 0.38, 1.0).fade(ca));
                                } else {
                                    let num_str = format!("{}", idx + 1);
                                    g.text(&num_str, Rect::new(row_r.x + 4.0, row_r.y + 7.0, 20.0, 16.0), &f.tiny, (if is_cur { Color(0.11, 0.84, 0.38, 1.0) } else { T3 }).fade(ca), Align::Center);
                                }

                                // Track Title & Artist
                                let info_w = row_r.w - 80.0;
                                g.text(&track.name, Rect::new(row_r.x + 28.0, row_r.y + 2.0, info_w, 14.0), &f.small, (if is_cur { Color(0.11, 0.84, 0.38, 1.0) } else { T1 }).fade(ca), Align::Left);
                                g.text(&track.artist, Rect::new(row_r.x + 28.0, row_r.y + 16.0, info_w, 12.0), &f.tiny, T3.fade(ca), Align::Left);

                                // Duration
                                let dur_str = fmt_time(track.duration_s as f64);
                                g.text(&dur_str, Rect::new(row_r.x + row_r.w - 55.0, row_r.y + 7.0, 48.0, 16.0), &f.tiny, T3.fade(ca), Align::Right);
                            }
                        });

                        // Scrollbar
                        if total_content_h > list_h {
                            let sb_x = sx + sw - 6.0;
                            let sb_track = Rect::new(sb_x, list_y, 3.0, list_h);
                            g.fill_rrect(sb_track, 1.5, Color::white(0.04 * ca));
                            let bar_h = ((list_h / total_content_h) * list_h).max(18.0);
                            let max_scroll = total_content_h - list_h;
                            let scroll_frac = if max_scroll > 0.0 { (a.spotify_detail_scroll / max_scroll).clamp(0.0, 1.0) } else { 0.0 };
                            let bar_y = list_y + scroll_frac * (list_h - bar_h);
                            let thumb = Rect::new(sb_x, bar_y, 3.0, bar_h);
                            g.fill_rrect(thumb, 1.5, Color::white(0.25 * ca));
                        }
                    }
                }
            }
            return;
        }
        SpotifyView::Current => {}
    }

    let cy = 113.0;
    let stage_clip = Rect::new(sx, 38.0, sw, 150.0);

    if !m.has_track() {
        g.icon('\u{E8D6}', Rect::new(sx, cy - 26.0, sw, 26.0), &f.icon22, T3.fade(ca));
        g.text("Sin reproducci\u{00F3}n activa", Rect::new(sx, cy + 2.0, sw, 20.0), &f.body, T2.fade(ca), Align::Center);
        g.text("Inici\u{00E1} Spotify o busc\u{00E1} un tema arriba", Rect::new(sx, cy + 22.0, sw, 16.0), &f.tiny, T3.fade(ca), Align::Center);
        let diag_r = Rect::new(sx + sw * 0.5 - 75.0, cy + 42.0, 150.0, 22.0);
        hits.push(Hit { r: diag_r, act: Act::LyricsCopyDiag });
        let hot = a.hot == Some(Act::LyricsCopyDiag);
        let bg_a = if hot { 0.26 } else { 0.12 };
        g.fill_rrect(diag_r, 11.0, Color::white(bg_a * ca));
        g.text("\u{E8C8} Diagn\u{00F3}stico SMTC", diag_r, &f.tiny, if hot { Color::white(1.0 * ca) } else { T2.fade(ca) }, Align::Center);
    } else if a.lyrics_data.loading {
        spinner(g, sx + sw * 0.5, cy - 12.0, 18.0, a.spin_t, a.accent, ca);
        g.text("Sincronizando letra con LRCLIB...", Rect::new(sx, cy + 12.0, sw, 20.0), &f.small, T2.fade(ca), Align::Center);
    } else if a.lyrics_data.not_found {
        g.icon('\u{E8D6}', Rect::new(sx, cy - 26.0, sw, 26.0), &f.icon22, T3.fade(ca));
        g.text("Letra no disponible para esta canci\u{00F3}n", Rect::new(sx, cy + 2.0, sw, 20.0), &f.body, T2.fade(ca), Align::Center);
        let diag_r = Rect::new(sx + sw * 0.5 - 75.0, cy + 26.0, 150.0, 22.0);
        hits.push(Hit { r: diag_r, act: Act::LyricsCopyDiag });
        let hot = a.hot == Some(Act::LyricsCopyDiag);
        let bg_a = if hot { 0.26 } else { 0.12 };
        g.fill_rrect(diag_r, 11.0, Color::white(bg_a * ca));
        g.text("\u{E8C8} Copiar diagn\u{00F3}stico", diag_r, &f.tiny, if hot { Color::white(1.0 * ca) } else { T2.fade(ca) }, Align::Center);
    } else if !a.lyrics_data.synced.is_empty() {
        let lines = &a.lyrics_data.synced;
        let n = lines.len();
        let scroll = a.lyrics_scroll.clamp(0.0, (n.saturating_sub(1)) as f32);
        let is_manual = a.lyrics_manual_scroll_until.map(|t| std::time::Instant::now() < t).unwrap_or(false);
        let max_chars = ((sw - 34.0) / 8.8).floor().max(24.0) as usize;

        let min_i = ((scroll - 4.0).floor() as isize).max(0) as usize;
        let max_i = ((scroll + 4.0).ceil() as isize).min((n - 1) as isize) as usize;

        // Precompute wrapped sublines and exact block heights for the visible window so lines NEVER overlap
        let mut items: Vec<(usize, Vec<String>, f32, f32, bool)> = Vec::with_capacity(max_i - min_i + 1);
        for i in min_i..=max_i {
            let dist = (i as f32 - scroll).abs();
            let is_active = dist < 0.55;
            let wrapped = wrap_lyric_line(lines[i].text.trim(), max_chars);
            let n_sub = wrapped.len().max(1);
            let sub_h = if is_active {
                if n_sub <= 1 { 24.0 } else { 20.5 }
            } else if n_sub <= 1 {
                20.0
            } else {
                17.5
            };
            let gap = if is_active { 10.0 } else { 8.0 };
            let block_h = n_sub as f32 * sub_h + gap;
            items.push((i, wrapped, sub_h, block_h, is_active));
        }

        // Compute cumulative Y centers from min_i..=max_i, then shift so `scroll` sits at `cy`
        let mut centers = vec![0.0f32; items.len()];
        for idx in 1..items.len() {
            centers[idx] = centers[idx - 1] + 0.5 * items[idx - 1].3 + 0.5 * items[idx].3;
        }
        let s_floor = (scroll.floor() as usize).clamp(min_i, max_i) - min_i;
        let s_ceil = (scroll.ceil() as usize).clamp(min_i, max_i) - min_i;
        let frac = scroll - scroll.floor();
        let scroll_center = centers[s_floor] + (centers[s_ceil] - centers[s_floor]) * frac;
        let y_shift = cy - scroll_center;

        g.with_clip(stage_clip, || {
            for (k, (i, wrapped, sub_h, block_h, is_active)) in items.iter().enumerate() {
                let i = *i;
                let sub_h = *sub_h;
                let y = centers[k] + y_shift;
                let dist = (i as f32 - scroll).abs();
                let n_sub = wrapped.len();
                let content_h = n_sub as f32 * sub_h;
                let start_y = y - content_h * 0.5;

                if y + *block_h * 0.5 < stage_clip.y || y - *block_h * 0.5 > stage_clip.y + stage_clip.h {
                    continue;
                }

                let line_rect = Rect::new(sx + 8.0, start_y - 2.0, sw - 16.0, content_h + 4.0);
                if line_rect.y + line_rect.h > stage_clip.y + 2.0 && line_rect.y < stage_clip.y + stage_clip.h - 2.0 {
                    hits.push(Hit { r: line_rect, act: Act::SeekLyric(i) });
                }
                let is_hot = a.hot == Some(Act::SeekLyric(i));

                if is_hot {
                    g.fill_rrect(line_rect, 6.0, Color::white(0.09 * ca));
                }

                if *is_active {
                    let font = if n_sub <= 2 { &f.lyric_active } else { &f.lyric_near };
                    for (j, sub_text) in wrapped.iter().enumerate() {
                        let ry = start_y + j as f32 * sub_h;
                        g.text(sub_text, Rect::new(sx + 14.0, ry, sw - 28.0, sub_h), font, Color::white(0.98 * ca), Align::Left);
                    }
                } else {
                    let base_alpha = ((2.3 - dist) / 1.75).clamp(0.0, 1.0) * 0.44;
                    let alpha = if is_hot { 0.90 } else { base_alpha };
                    if alpha > 0.04 {
                        let font = if dist < 1.45 || is_hot { &f.lyric_near } else { &f.lyric_far };
                        for (j, sub_text) in wrapped.iter().enumerate() {
                            let ry = start_y + j as f32 * sub_h;
                            g.text(sub_text, Rect::new(sx + 14.0, ry, sw - 28.0, sub_h), font, Color::white(alpha * ca), Align::Left);
                        }
                    }
                }
            }
        });

        if is_manual {
            let sync_r = Rect::new(sx + sw - 96.0, stage_clip.y + stage_clip.h - 22.0, 90.0, 20.0);
            hits.push(Hit { r: sync_r, act: Act::ResumeLyricsSync });
            let hot_sync = a.hot == Some(Act::ResumeLyricsSync);
            let bg_a = if hot_sync { 0.28 } else { 0.16 };
            g.fill_rrect(sync_r, 10.0, Color::white(bg_a * ca));
            g.text("Sincronizar", sync_r, &f.tiny, if hot_sync { Color::white(1.0 * ca) } else { T2.fade(ca) }, Align::Center);
        }
    } else if !a.lyrics_data.plain.is_empty() {
        let max_chars = ((sw - 34.0) / 8.5).floor().max(24.0) as usize;
        g.with_clip(stage_clip, || {
            let mut y = stage_clip.y + 10.0;
            for line in a.lyrics_data.plain.iter().take(6) {
                for sub in wrap_lyric_line(line, max_chars) {
                    if y + 20.0 > stage_clip.y + stage_clip.h {
                        break;
                    }
                    g.text(&sub, Rect::new(sx + 14.0, y, sw - 28.0, 20.0), &f.lyric_near, T2.fade(ca), Align::Left);
                    y += 22.0;
                }
            }
        });
    }
}
