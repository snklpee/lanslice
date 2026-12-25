//! The Rune view: themed palette (default warm cream + ink + signal orange).

use std::path::PathBuf;

use rune::tok::motion;
use rune::{
    col, el, row, text, text_input, Align, ChromeInsets, Color, Cursor, Cx, El, Orientation,
    ScrollSpec, TextEdit, TextStyle, Tx,
};

use crate::theme::Palette;
use crate::{
    drop_files, drop_hover, open_onboarding, open_settings, select_tab, toggle_quick_share, Banner,
    Busy, Notice, QuickPending, State, Tab,
};
use lanslice::stats::TransferKind;

#[path = "ui_activity.rs"]
mod activity_view;
#[path = "ui_incoming.rs"]
mod incoming_view;
#[path = "ui_settings.rs"]
mod overlay_view;
#[path = "ui_send.rs"]
mod send_view;
#[path = "ui_share.rs"]
mod share_view;

// ---------------------------------------------------------------------------
// Small style helpers
// ---------------------------------------------------------------------------

fn sans(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

fn mono(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).mono()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

fn button<F>(
    t: &Palette,
    key: &str,
    label: &str,
    kind: Btn,
    enabled: bool,
    height: f32,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut Tx) + 'static,
{
    let (fill, fg, border, hover, press) = if !enabled {
        (
            t.muted.alpha(0.10),
            t.muted.alpha(0.55),
            t.card_border.alpha(0.5),
            t.muted.alpha(0.10),
            t.muted.alpha(0.10),
        )
    } else {
        match kind {
            Btn::Primary => (
                t.accent,
                t.ink,
                Color::TRANSPARENT,
                t.accent_hover,
                t.accent_press(),
            ),
            Btn::Secondary => (t.card, t.text, t.card_border, t.hover, t.press),
            Btn::Ghost => (
                Color::TRANSPARENT,
                t.muted,
                Color::TRANSPARENT,
                t.hover,
                t.press,
            ),
            Btn::Danger => (
                t.red_soft,
                t.red,
                t.red.alpha(0.20),
                t.danger_hover(),
                t.danger_press(),
            ),
        }
    };
    let mut b = el()
        .key(key)
        .role("button")
        .label(label)
        .h(height)
        .px(14.0)
        .radius(10.0)
        .items_center()
        .justify_center()
        .fill(fill)
        .hover(hover)
        .press(press)
        .motion(motion::SNAPPY)
        .child(text(label).font(sans(13.0, 650.0)).color(fg).truncate());
    if border != Color::TRANSPARENT {
        b = b.border(1.0, border);
    }
    if enabled {
        b = b
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, t.text)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| on_press(s, tx));
    } else {
        b = b.disabled(true);
    }
    b
}

fn icon_button<F>(key: &str, label: &str, t: &Palette, on_press: F) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(label)
        .size(36.0, 36.0)
        .radius(10.0)
        .center()
        .fill(Color::TRANSPARENT)
        .hover(t.hover)
        .press(t.press)
        .motion(motion::SNAPPY)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 2.0, t.text)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State| on_press(s))
}

fn chip(label: impl Into<String>, fg: Color, bg: Color, dot: Option<Color>) -> El {
    let mut r = row()
        .px(9.0)
        .py(4.0)
        .radius(20.0)
        .gap(6.0)
        .items_center()
        .fill(bg);
    if let Some(c) = dot {
        r = r.child(el().size(6.0, 6.0).radius(3.0).fill(c));
    }
    r.child(text(label.into()).font(sans(11.0, 650.0)).color(fg))
}

fn card_head(title: &str, right: Option<El>, t: &Palette) -> El {
    let mut r = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(10.0)
        .child(text(title).font(sans(16.0, 750.0)).color(t.text));
    if let Some(x) = right {
        r = r.child(x);
    }
    r
}

fn card(key: &str, t: &Palette, children: Vec<El>) -> El {
    let mut c = col()
        .key(key)
        .w_full()
        .padding(20.0)
        .gap(14.0)
        .radius(20.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .drop_shadow(0.0, 8.0, 24.0, t.shadow);
    for ch in children {
        c = c.child(ch);
    }
    c
}

fn callout(
    message: impl Into<String>,
    fg: Color,
    bg: Color,
    role: &'static str,
    t: &Palette,
) -> El {
    row()
        .w_full()
        .role(role)
        .padding(10.0)
        .gap(8.0)
        .radius(10.0)
        .items_start()
        .fill(bg)
        .child(el().size(7.0, 7.0).radius(3.5).fill(fg).mt(5.0))
        .child(
            text(message.into())
                .font(sans(12.0, 550.0))
                .color(fg)
                .grow(1.0)
                .wrap(),
        )
        .child(el().size(0.1, 0.1).fill(t.card))
}

fn notice_box(n: &Notice, t: &Palette) -> El {
    if n.is_error {
        callout(n.text.clone(), t.red, t.red_soft, "alert", t)
    } else {
        callout(n.text.clone(), t.amber, t.amber_soft, "status", t)
    }
}

fn banner_view(banner: &Banner, t: &Palette) -> El {
    if banner.is_error {
        callout(banner.text.clone(), t.red, t.red_soft, "alert", t).key("banner")
    } else {
        callout(banner.text.clone(), t.green_dark, t.green_soft, "status", t).key("banner")
    }
}

fn field_label(label: &str, t: &Palette) -> El {
    text(label).font(sans(11.5, 650.0)).color(t.muted)
}

fn input_box(input: &TextEdit, key: &str, label: &str, placeholder: &str, t: &Palette) -> El {
    text_input(input, TextStyle::new(13.0, 500.0).lh(18.0))
        .key(key)
        .label(label)
        .single_line()
        .w_full()
        .h(38.0)
        .px(11.0)
        .radius(10.0)
        .align_y(Align::Center)
        .color(t.text)
        .placeholder(placeholder, t.muted)
        .fill(t.row_bg)
        .border(1.0, t.card_border)
}

fn toggle_visual(on: bool, t: &Palette) -> El {
    toggle_visual_sized(on, t, false, (38.0, 22.0, 16.0))
}

fn toggle_visual_sized(on: bool, t: &Palette, dim: bool, (w, h, k): (f32, f32, f32)) -> El {
    let inset = (h - k) / 2.0;
    let fill = if on {
        if dim {
            t.accent.alpha(0.45)
        } else {
            t.accent
        }
    } else {
        t.toggle_off()
    };
    el().key("switch")
        .size(w, h)
        .radius(h / 2.0)
        .fill(fill)
        .motion(motion::SNAPPY)
        .a11y_hidden()
        .child(
            el().key("knob")
                .size(k, k)
                .absolute(if on { w - k - inset } else { inset }, inset)
                .radius(k / 2.0)
                .fill(Color::WHITE)
                .motion(motion::SNAPPY)
                .a11y_hidden(),
        )
}

fn toggle_row<F>(
    key: &str,
    title: &str,
    subtitle: &str,
    on: bool,
    enabled: bool,
    t: &Palette,
    flip: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    let body = col()
        .gap(2.0)
        .grow(1.0)
        .min_w(0.0)
        .child(
            text(title)
                .font(sans(13.0, 650.0))
                .color(if enabled { t.text } else { t.muted }),
        )
        .child(text(subtitle).font(sans(11.5, 500.0)).color(t.muted).wrap());
    let mut r = row()
        .key(key)
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(12.0)
        .radius(12.0)
        .items_center()
        .justify_between()
        .fill(t.row_bg)
        .role("switch")
        .label(title)
        .description(subtitle)
        .checked(on)
        .child(body)
        .child(toggle_visual(on && enabled, t));
    if enabled {
        r = r
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, t.text)
            .cursor(Cursor::Pointer)
            .hover(t.hover)
            .on_press(move |s: &mut State| flip(s));
    } else {
        r = r.disabled(true);
    }
    r
}

// ---------------------------------------------------------------------------
// Shortcuts, tooltips, and formatting
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Key {
    Comma,
    Question,
    O,
    D,
    Enter,
    C,
    R,
    Esc,
}

fn key_label(key: Key) -> &'static str {
    if cfg!(target_os = "macos") {
        match key {
            Key::Comma => "⌘,",
            Key::Question => "⌘?",
            Key::O => "⌘O",
            Key::D => "⌘D",
            Key::Enter => "⌘↩",
            Key::C => "⌘C",
            Key::R => "⌘R",
            Key::Esc => "Esc",
        }
    } else {
        match key {
            Key::Comma => "Ctrl+,",
            Key::Question => "Ctrl+?",
            Key::O => "Ctrl+O",
            Key::D => "Ctrl+D",
            Key::Enter => "Ctrl+Enter",
            Key::C => "Ctrl+C",
            Key::R => "Ctrl+R",
            Key::Esc => "Esc",
        }
    }
}

fn key_caps(key: Key) -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        match key {
            Key::Comma => &["⌘", ","],
            Key::Question => &["⌘", "?"],
            Key::O => &["⌘", "O"],
            Key::D => &["⌘", "D"],
            Key::Enter => &["⌘", "↩"],
            Key::C => &["⌘", "C"],
            Key::R => &["⌘", "R"],
            Key::Esc => &["Esc"],
        }
    } else {
        match key {
            Key::Comma => &["Ctrl", ","],
            Key::Question => &["Ctrl", "?"],
            Key::O => &["Ctrl", "O"],
            Key::D => &["Ctrl", "D"],
            Key::Enter => &["Ctrl", "Enter"],
            Key::C => &["Ctrl", "C"],
            Key::R => &["Ctrl", "R"],
            Key::Esc => &["Esc"],
        }
    }
}

fn with_help(el: El, tip: impl Into<String>, key: Option<Key>) -> El {
    let tip = tip.into();
    match key {
        Some(k) => el
            .help(format!("{tip} ({})", key_label(k)))
            .help_keys(key_caps(k).iter().copied()),
        None => el.help(tip),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn file_summary(n: usize, bytes: u64) -> String {
    format!("{} · {}", plural(n, "file", "files"), fmt_size(bytes))
}

fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        1 => format!("{value:.1} KB"),
        _ => format!("{value:.1} {}", UNITS[unit]),
    }
}

fn fmt_rate(bps: f64) -> String {
    if !bps.is_finite() || bps <= 0.0 {
        return "0 B/s".to_string();
    }
    const UNITS: [&str; 4] = ["B/s", "KB/s", "MB/s", "GB/s"];
    let mut value = bps;
    let mut unit = 0usize;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    match unit {
        0 => format!("{value:.0} B/s"),
        1 => format!("{value:.0} KB/s"),
        _ => format!("{value:.1} {}", UNITS[unit]),
    }
}

fn fmt_eta(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "—".to_string();
    }
    let total = secs.ceil() as u64;
    if total < 60 {
        format!("{total}s")
    } else {
        format!("{}m {}s", total / 60, total % 60)
    }
}

fn fmt_duration(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs.round() as u64
    } else {
        0
    };
    if total < 60 {
        format!("{total}s")
    } else {
        format!("{}m {}s", total / 60, total % 60)
    }
}

fn folder_name_of(folder: &str) -> String {
    if folder.trim().is_empty() {
        "No folder selected".to_string()
    } else {
        PathBuf::from(folder)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| "Shared folder".to_string())
    }
}

fn dir_badge(t: &Palette) -> El {
    el().size(32.0, 32.0)
        .radius(9.0)
        .fill(t.accent_soft)
        .center()
        .a11y_hidden()
        .child(text("DIR").font(mono(10.0, 750.0)).color(t.accent_dark))
}

fn file_category(name: &str, is_dir: bool, t: &Palette) -> (Color, Color, String) {
    if is_dir {
        return (t.accent_dark, t.accent_soft, "DIR".to_string());
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_uppercase())
        .filter(|e| !e.is_empty())
        .unwrap_or_default();
    let tag = if ext.is_empty() {
        "FILE".to_string()
    } else {
        ext.chars().take(3).collect::<String>()
    };
    let (fg, bg) = match ext.as_str() {
        "JPG" | "JPEG" | "PNG" | "HEIC" | "GIF" | "WEBP" | "SVG" => (t.green, t.green_soft),
        "PDF" => (t.red, t.red_soft),
        "ZIP" | "TAR" | "GZ" | "7Z" | "RAR" => (t.amber, t.amber_soft),
        "MP4" | "MOV" | "MKV" | "WEBM" => (t.accent_dark, t.accent_soft),
        "MP3" | "WAV" | "M4A" | "FLAC" | "OGG" => (t.blue, t.blue_soft),
        "MD" | "TXT" => (t.blue, t.blue_soft),
        _ => (t.muted, t.code_bg),
    };
    (fg, bg, tag)
}

fn date_suffix(ms: Option<u64>) -> String {
    match ms {
        Some(ms) => format!(" · {}", short_date(ms)),
        None => String::new(),
    }
}

/// UTC calendar date from epoch milliseconds without pulling in a date crate.
fn short_date(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{} {}, {}", MONTHS[(m - 1) as usize], d, year)
}

fn brand(s: &State, t: &Palette) -> El {
    let mark = match &s.logo_image {
        Some(img) if img.size().is_some() => el()
            .key("brand-logo")
            .size(24.0, 24.0)
            .pixels(img.pixels())
            .a11y_hidden(),
        // Only a first-frame/failed-decode fallback; the settled header uses
        // the canonical SVG pixels above.
        _ => el()
            .key("brand-logo")
            .size(24.0, 24.0)
            .radius(7.0)
            .fill(t.ink)
            .center()
            .a11y_hidden()
            .child(
                el().size(13.0, 13.0)
                    .radius(7.0)
                    .border(1.6, Color::srgb(0xF7EFE2))
                    .center()
                    .child(el().size(4.5, 4.5).radius(2.25).fill(t.accent)),
            ),
    };
    row()
        .gap(9.0)
        .items_center()
        .child(mark)
        .child(text("lanslice").font(sans(17.0, 800.0)).color(t.text))
}

fn tabs(s: &State, t: &Palette) -> El {
    let item = |key: &str, label: &str, tab: Tab, active: bool| {
        row()
            .key(key)
            .role("tab")
            .label(label)
            .a11y_selected(active)
            .h(HEADER_HEIGHT)
            .px(13.0)
            .items_center()
            .justify_center()
            .border_sides(
                [0.0, 0.0, 2.0, 0.0],
                if active { t.accent } else { Color::TRANSPARENT },
            )
            .hover(t.hover)
            .motion(motion::SNAPPY)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, t.text)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| select_tab(s, tab))
            .child(
                text(label)
                    .font(sans(13.0, if active { 750.0 } else { 600.0 }))
                    .color(if active { t.text } else { t.muted }),
            )
    };
    row()
        .key("tabs")
        .role("tablist")
        .label("Sections")
        .orientation(Orientation::Horizontal)
        .focus_group()
        .focus_follows()
        .gap(2.0)
        .items_center()
        .child(item(
            "tab-send",
            "Send files",
            Tab::Send,
            s.tab == Tab::Send,
        ))
        .child(item(
            "tab-share",
            "Share link",
            Tab::ShareLink,
            s.tab == Tab::ShareLink,
        ))
        .child(item(
            "tab-activity",
            "Activity",
            Tab::Activity,
            s.tab == Tab::Activity,
        ))
}

fn header_status(s: &State, t: &Palette) -> Option<El> {
    let status = if !s.quick_state.incoming.is_empty() {
        chip("Approve transfer", t.amber, t.amber_soft, Some(t.amber))
    } else if s.sharing.is_some() {
        chip("Sharing", t.green_dark, t.green_soft, Some(t.green))
    } else if s.active_transfer().is_some_and(|tr| !tr.done) {
        chip("Sending", t.accent_dark, t.accent_soft, Some(t.accent))
    } else {
        return None;
    };
    Some(status.h(28.0))
}

/// A quick transfer is running: an outgoing send, a receive in progress, or
/// a pending inbound request.
fn quick_share_transfer_running(s: &State) -> bool {
    s.transfer_active()
        || matches!(
            s.quick_pending,
            Some(QuickPending::Send | QuickPending::Cancel)
        )
        || !s.quick_state.incoming.is_empty()
        || s.deck.receiving_quick()
        || s.stats_snapshot
            .active
            .iter()
            .any(|a| matches!(a.kind, TransferKind::QuickSend | TransferKind::QuickReceive))
}

pub(crate) fn header_switch_disabled_reason(s: &State) -> Option<&'static str> {
    if s.read_only {
        Some("Off while Read-only is on")
    } else if s.sharing.is_some() {
        Some("Stop sharing the link to change this")
    } else if quick_share_transfer_running(s) {
        Some("Wait for the transfer to finish")
    } else {
        None
    }
}

fn header_quick_share(s: &State, t: &Palette) -> El {
    let on = s.quick_share_enabled();
    let disabled_because = header_switch_disabled_reason(s);
    let dimmed = disabled_because.is_some();
    let label_color = if dimmed {
        t.muted.alpha(0.55)
    } else if on {
        t.text
    } else {
        t.muted
    };
    let mut sw = row()
        .key("header-quick-share")
        .role("switch")
        .label("Quick Share")
        .checked(on)
        .h(28.0)
        .px(9.0)
        .gap(7.0)
        .radius(14.0)
        .items_center()
        .fill(if dimmed {
            t.row_bg.alpha(0.55)
        } else {
            t.row_bg
        })
        .motion(motion::SNAPPY)
        .child(
            text("Quick Share")
                .font(sans(12.0, 650.0))
                .color(label_color),
        )
        .child(toggle_visual_sized(on, t, dimmed, (28.0, 16.0, 12.0)));
    if let Some(why) = disabled_because {
        sw = sw.disabled(true).help(why);
    } else {
        sw = sw
            .hover(t.hover)
            .press(t.press)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, t.text)
            .cursor(Cursor::Pointer)
            .help("Receive files from nearby Android devices")
            .on_press(|s: &mut State, _tx: &mut Tx| toggle_quick_share(s));
    }
    sw
}

fn header_settings_button(t: &Palette) -> El {
    with_help(
        el().key("settings-button")
            .role("button")
            .label("Settings")
            .h(28.0)
            .px(11.0)
            .radius(8.0)
            .items_center()
            .justify_center()
            .fill(t.card)
            .border(1.0, t.card_border)
            .hover(t.hover)
            .press(t.press)
            .motion(motion::SNAPPY)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, t.text)
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State, _tx: &mut Tx| open_settings(s))
            .child(
                text("Settings")
                    .font(sans(12.0, 650.0))
                    .color(t.text)
                    .truncate(),
            ),
        "Settings",
        Some(Key::Comma),
    )
}

fn header_guide_button(t: &Palette) -> El {
    with_help(
        el().key("guide-button")
            .role("button")
            .label("Quick guide")
            .size(28.0, 28.0)
            .radius(8.0)
            .center()
            .fill(Color::TRANSPARENT)
            .hover(t.hover)
            .press(t.press)
            .motion(motion::SNAPPY)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 2.0, t.text)
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut State| open_onboarding(s))
            .child(text("?").font(sans(15.0, 750.0)).color(t.text)),
        "Quick guide",
        Some(Key::Question),
    )
}

const HEADER_HEIGHT: f32 = 44.0;
#[cfg(not(target_os = "macos"))]
const WINDOW_CONTROL_SIZE: f32 = 14.0;
#[cfg(not(target_os = "macos"))]
const WINDOW_CONTROL_GAP: f32 = 9.0;

#[cfg(not(target_os = "macos"))]
fn window_control_button<F>(key: &str, label: &str, fill: Color, enabled: bool, on_press: F) -> El
where
    F: Fn(&mut State, &mut Tx) + 'static,
{
    let mut b = el()
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .size(WINDOW_CONTROL_SIZE, WINDOW_CONTROL_SIZE)
        .radius(WINDOW_CONTROL_SIZE / 2.0)
        .fill(if enabled { fill } else { fill.alpha(0.35) })
        .motion(motion::SNAPPY)
        .focusable(false);
    if enabled {
        b = b
            .hover_brightness(1.08)
            .press_brightness(0.92)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| on_press(s, tx));
    } else {
        b = b.disabled(true);
    }
    b
}

/// Self-drawn circular window controls (close, minimize, maximize) for
/// platforms that don't use the native macOS traffic lights.
#[cfg(not(target_os = "macos"))]
fn window_controls(
    _maximized: bool,
    can_minimize: bool,
    can_maximize: bool,
    can_close: bool,
) -> El {
    let close = window_control_button(
        "window-close",
        "Close window",
        Color::srgb(0xFF5F57),
        can_close,
        |_, tx| tx.close_window(),
    );
    let minimize = window_control_button(
        "window-minimize",
        "Minimize window",
        Color::srgb(0xFEBC2E),
        can_minimize,
        |_, tx| tx.minimize(),
    );
    let maximize = window_control_button(
        "window-maximize",
        if _maximized {
            "Restore window"
        } else {
            "Maximize window"
        },
        Color::srgb(0x28C840),
        can_maximize,
        |_, tx| tx.toggle_maximized(),
    );
    row()
        .key("window-controls")
        .gap(WINDOW_CONTROL_GAP)
        .items_center()
        .child(close)
        .child(minimize)
        .child(maximize)
}

fn header(s: &State, t: &Palette, insets: ChromeInsets, controls: Option<El>) -> El {
    // The header is the integrated titlebar: it starts at the window's top
    // edge, spans the full width (so the whole top band drags the window), and
    // vertically centres its controls with the circular window buttons.
    let leading = if insets.leading > 0.0 {
        insets.leading + 14.0
    } else if controls.is_some() {
        16.0
    } else {
        24.0
    };
    let trailing = if insets.trailing > 0.0 {
        insets.trailing + 12.0
    } else {
        24.0
    };
    let height = insets.height.max(HEADER_HEIGHT);
    let settings = header_settings_button(t);
    let guide = header_guide_button(t);
    // Each side holds its window inset as a spacer (padding would not share the
    // free space equally), so the tabs stay centred in the window. The right
    // side keeps its content width when space is tight.
    let inset = |w: f32| el().w(w.max(0.0)).min_w(w.max(0.0)).a11y_hidden();
    let mut actions = row().grow(1.0).items_center().justify_end().gap(8.0);
    if let Some(status) = header_status(s, t) {
        actions = actions.child(status);
    }
    let actions = actions
        .child(header_quick_share(s, t))
        .child(settings)
        .child(guide)
        .child(inset(trailing - 8.0));

    let mut left = row()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(14.0)
        .child(inset(leading - 14.0));
    if let Some(controls) = controls {
        left = left.child(controls);
    }
    left = left.child(brand(s, t));

    row()
        .key("header")
        .w_full()
        .h(height)
        .items_center()
        .gap(10.0)
        .window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.card_border.alpha(0.6))
        .child(left)
        .child(tabs(s, t))
        .child(actions)
}

// ---------------------------------------------------------------------------
// Top level
// ---------------------------------------------------------------------------

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = s.active_palette(cx.system_dark());
    let insets = cx.chrome_insets();
    let [sa_top, sa_right, sa_bottom, sa_left] = cx.safe_area();
    let (_win_w, win_h) = cx.window_size();
    #[cfg(not(target_os = "macos"))]
    let controls = {
        let actions = cx.window_actions();
        if insets.leading > 0.0 || insets.trailing > 0.0 {
            None
        } else {
            Some(window_controls(
                cx.is_maximized(),
                actions.minimize != Some(false),
                actions.maximize != Some(false),
                actions.close != Some(false),
            ))
        }
    };
    // macOS always uses its native traffic lights, also in full screen when
    // `insets.leading` drops to 0.
    #[cfg(target_os = "macos")]
    let controls: Option<El> = None;
    let header_h = insets.height.max(HEADER_HEIGHT);
    let body_h = (win_h - header_h - sa_top - sa_bottom - insets.top).max(320.0);

    let tab_content = match &s.tab {
        Tab::Send => send_view::send_tab(s, &t, body_h),
        Tab::ShareLink => share_view::share_tab(s, &t, body_h),
        Tab::Activity => activity_view::activity_tab(s, &t, body_h),
    };

    let mut content = col()
        .key("content")
        .w_full()
        .max_w(1036.0)
        .px(28.0)
        .pt(20.0)
        .pb(28.0)
        .gap(16.0);
    if let Some(banner) = &s.banner {
        content = content.child(banner_view(banner, &t));
    }
    content = content.child(tab_content);

    let scroll = col()
        .key("scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec::default())
        .child(content);

    let mut main = col()
        .key("main")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(scroll);
    if s.tab == Tab::Send && s.dropping_files {
        main = main.child(send_view::drop_scrim(&t));
    }

    let mut root = col()
        .key("window")
        .role("window")
        .w_full()
        .h_full()
        .fill(t.bg)
        .pt(insets.top)
        .pr(sa_right)
        .pb(sa_bottom)
        .pl(sa_left)
        .on_drop_files(|s: &mut State, files: &[PathBuf], tx: &mut Tx| drop_files(s, files, tx))
        .on_drop_hover(|s: &mut State, over: bool, tx: &mut Tx| drop_hover(s, over, tx))
        .child(header(s, &t, insets, controls))
        .child(main);

    if s.settings_open {
        root = root.child(overlay_view::settings_overlay(s, &t, win_h));
    }
    if let Some(step) = s.onboarding {
        root = root.child(overlay_view::onboarding_overlay(s, step, &t));
    }
    if let Some(incoming) = incoming_view::incoming_overlay(s, &t) {
        root = root.child(incoming);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_category_handles_unicode_and_missing_extensions() {
        let t = crate::theme::builtin_variant(crate::theme::DEFAULT_THEME, false).unwrap();
        let (_, _, tag) = file_category("photo.éé", false, &t);
        assert_eq!(tag.chars().count(), 2);
        let (_, _, tag) = file_category("README", false, &t);
        assert_eq!(tag, "FILE");
        let (_, _, tag) = file_category("backup.tar.gz", false, &t);
        assert_eq!(tag, "GZ");
        let (_, _, tag) = file_category("Anything", true, &t);
        assert_eq!(tag, "DIR");
    }

    #[test]
    fn sizes_and_rates_match_design_examples() {
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(254_812), "254.8 KB");
        assert_eq!(fmt_size(18_897_756), "18.9 MB");
        assert_eq!(fmt_size(248_600_000), "248.6 MB");
        assert_eq!(fmt_rate(0.0), "0 B/s");
        assert_eq!(fmt_rate(18_200_000.0), "18.2 MB/s");
        assert_eq!(fmt_rate(22_400_000.0), "22.4 MB/s");
        assert_eq!(fmt_eta(1.0), "1s");
        assert_eq!(fmt_eta(80.0), "1m 20s");
        assert_eq!(fmt_duration(2.1), "2s");
        assert_eq!(fmt_duration(80.0), "1m 20s");
    }

    #[test]
    fn shortcut_labels_include_keycaps() {
        let label = key_label(Key::Comma);
        if cfg!(target_os = "macos") {
            assert_eq!(label, "⌘,");
        } else {
            assert_eq!(label, "Ctrl+,");
        }
    }

    #[test]
    fn header_quick_share_switch_flips_setting_and_is_disabled_while_busy() {
        let mut s = State::default();
        crate::scene_idle(&mut s);
        assert_eq!(header_switch_disabled_reason(&s), None);
        assert!(s.quick_share);
        s.dirty = false;
        toggle_quick_share(&mut s);
        assert!(!s.quick_share);
        assert!(s.dirty);
        assert!(!s.quick_share_enabled());
        s.dirty = false;
        toggle_quick_share(&mut s);
        assert!(s.quick_share);
        assert!(s.dirty);

        // Read-only.
        s.read_only = true;
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Off while Read-only is on")
        );
        let before = s.quick_share;
        toggle_quick_share(&mut s);
        assert_eq!(s.quick_share, before);
        s.read_only = false;

        // A link share keeps the setting it started with.
        s.sharing = Some(crate::demo_share(true));
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Stop sharing the link to change this")
        );
        s.sharing = None;

        // An outgoing send.
        s.quick_state.transfer = Some(lanslice::quick::TransferView {
            id: "tx".into(),
            device_name: "Pixel 9".into(),
            label: "Pixel 9".into(),
            state: "sending",
            done: false,
            ok: false,
            pin: None,
            files: Vec::new(),
            total_bytes: 0,
            sent_bytes: 0,
            error: None,
        });
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Wait for the transfer to finish")
        );
        s.quick_state.transfer = None;

        // quick_pending Send/Cancel also blocks.
        s.quick_pending = Some(QuickPending::Send);
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Wait for the transfer to finish")
        );
        s.quick_pending = Some(QuickPending::Cancel);
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Wait for the transfer to finish")
        );
        s.quick_pending = None;

        // A Quick Share receive in progress from the stats snapshot.
        s.stats_snapshot
            .active
            .push(lanslice::stats::ActiveTransferView {
                id: "rx".into(),
                kind: TransferKind::QuickReceive,
                name: "Pixel 9".into(),
                files: 1,
                done_bytes: 10,
                total_bytes: Some(100),
                speed_bps: 10.0,
                eta_secs: Some(9.0),
                percent: Some(0.1),
                elapsed_secs: 1.0,
            });
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Wait for the transfer to finish")
        );
        s.stats_snapshot.active.clear();

        // A pending inbound approval.
        s.quick_state
            .incoming
            .push(lanslice::quick::IncomingRequestView {
                id: "req".into(),
                from: "Pixel 9".into(),
                files: vec!["a.jpg".into()],
                total_bytes: 12,
                pin: Some("1234".into()),
            });
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Wait for the transfer to finish")
        );
        s.quick_state.incoming.clear();
        assert_eq!(header_switch_disabled_reason(&s), None);

        // Just accepted: busy before the first progress snapshot arrives.
        assert!(s.deck.answered("req", true));
        assert_eq!(
            header_switch_disabled_reason(&s),
            Some("Wait for the transfer to finish")
        );
    }

    #[test]
    fn header_status_no_longer_shows_quick_share_on_chip() {
        let mut s = State::default();
        crate::scene_idle(&mut s);
        let t = s.active_palette(false);
        s.quick_state.available = true;
        assert!(header_status(&s, &t).is_none());
        s.sharing = Some(crate::demo_share(true));
        assert!(header_status(&s, &t).is_some());
    }
}
