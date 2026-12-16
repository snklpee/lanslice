//! The Rune view: warm cream + ink + signal orange, matching the web UI.

use std::path::PathBuf;

use lanslice::quick::TransferView;
use lanslice::util::human_size;
use rune::tok::motion;
use rune::{col, el, row, text, text_input, Color, Cursor, Cx, El, ScrollSpec, TextStyle, Tx};

use crate::settings::display_path;
use crate::{
    choose_folder, quick_cancel, quick_choose_files, quick_discover, quick_send, quick_stop,
    refresh_listing, start_share, stop_share, Banner, Busy, QuickPending, State,
};

// ---------------------------------------------------------------------------
// Palette + small style helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Palette {
    bg: Color,
    card: Color,
    card_border: Color,
    ink: Color,
    cream: Color,
    text: Color,
    muted: Color,
    orange: Color,
    orange_hover: Color,
    orange_dark: Color,
    orange_soft: Color,
    green: Color,
    green_dark: Color,
    green_soft: Color,
    red: Color,
    red_soft: Color,
    amber: Color,
    amber_soft: Color,
    code_bg: Color,
    row_bg: Color,
    hover: Color,
    press: Color,
    track: Color,
    shadow: Color,
}

fn palette() -> Palette {
    Palette {
        bg: Color::srgb(0xF2E9DA),
        card: Color::srgb(0xFBF6EC),
        card_border: Color::srgb(0xE0D3BE),
        ink: Color::srgb(0x1D1712),
        cream: Color::srgb(0xF8F1E4),
        text: Color::srgb(0x201913),
        muted: Color::srgb(0x706356),
        orange: Color::srgb(0xFF5A2B),
        orange_hover: Color::srgb(0xFF744F),
        orange_dark: Color::srgb(0xC9411A),
        orange_soft: Color::srgb(0xFFE4D6),
        green: Color::srgb(0x2F7D5B),
        green_dark: Color::srgb(0x245F46),
        green_soft: Color::srgb(0xE1EFE6),
        red: Color::srgb(0xB93A2B),
        red_soft: Color::srgb(0xF9E2DC),
        amber: Color::srgb(0x8A5A12),
        amber_soft: Color::srgb(0xF8EBCF),
        code_bg: Color::srgb(0xEEE4D3),
        row_bg: Color::srgb(0xF5EEE2),
        hover: Color::srgb(0xF1E8D9),
        press: Color::srgb(0xEADFCC),
        track: Color::srgb(0xE9DECC),
        shadow: Color::srgb(0x1D1712).alpha(0.08),
    }
}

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
    Light,
    GhostLight,
    Danger,
}

fn button<F>(key: &str, label: &str, kind: Btn, enabled: bool, height: f32, on_press: F) -> El
where
    F: Fn(&mut State, &mut Tx) + 'static,
{
    let t = palette();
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
                t.orange,
                t.ink,
                Color::TRANSPARENT,
                t.orange_hover,
                Color::srgb(0xEA4B1E),
            ),
            Btn::Secondary => (t.card, t.text, t.card_border, t.hover, t.press),
            Btn::Ghost => (
                Color::TRANSPARENT,
                t.muted,
                Color::TRANSPARENT,
                t.hover,
                t.press,
            ),
            Btn::Light => (
                t.cream,
                t.ink,
                Color::TRANSPARENT,
                Color::WHITE,
                Color::srgb(0xEADFCC),
            ),
            Btn::GhostLight => (
                Color::TRANSPARENT,
                t.cream,
                t.cream.alpha(0.28),
                t.cream.alpha(0.12),
                t.cream.alpha(0.18),
            ),
            Btn::Danger => (
                t.red_soft,
                t.red,
                t.red.alpha(0.20),
                Color::srgb(0xF3D3CB),
                Color::srgb(0xEDC5BB),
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
        .child(text(label).font(sans(12.5, 650.0)).color(fg));
    if border != Color::TRANSPARENT {
        b = b.border(1.0, border);
    }
    if enabled {
        b = b
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State, tx: &mut Tx| on_press(s, tx));
    } else {
        b = b.disabled(true);
    }
    b
}

fn chip(label: &str, fg: Color, bg: Color, dot: Option<Color>) -> El {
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
    r.child(text(label).font(sans(10.5, 650.0)).color(fg))
}

fn card_head(title: &str, right: Option<El>, t: &Palette) -> El {
    let mut r = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(10.0)
        .child(text(title).font(sans(15.0, 750.0)).color(t.text));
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

fn notice(text_value: impl Into<String>, fg: Color, bg: Color, t: &Palette) -> El {
    row()
        .w_full()
        .role("status")
        .padding(10.0)
        .gap(8.0)
        .radius(10.0)
        .items_start()
        .fill(bg)
        .child(el().size(7.0, 7.0).radius(3.5).fill(fg).mt(5.0))
        .child(
            text(text_value.into())
                .font(sans(12.0, 550.0))
                .color(fg)
                .grow(1.0)
                .wrap(),
        )
        .child(el().size(0.1, 0.1).fill(t.card))
}

fn field_label(label: &str, t: &Palette) -> El {
    text(label).font(mono(9.5, 650.0)).color(t.muted)
}

fn input_box(input: &rune::TextEdit, key: &str, label: &str, placeholder: &str, t: &Palette) -> El {
    text_input(input, sans(12.5, 500.0))
        .key(key)
        .label(label)
        .single_line()
        .placeholder(placeholder, t.muted.alpha(0.65))
        .color(t.text)
        .w_full()
        .h(38.0)
        .px(11.0)
        .radius(10.0)
        .fill(t.row_bg)
        .border(1.0, t.card_border)
}

fn toggle_visual(on: bool, t: &Palette) -> El {
    let (w, h, k) = (38.0, 22.0, 16.0);
    let inset = (h - k) / 2.0;
    el().key("switch")
        .size(w, h)
        .radius(h / 2.0)
        .fill(if on { t.orange } else { Color::srgb(0xCFC3B0) })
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
    let mut body = col().gap(1.0).grow(1.0).min_w(0.0).child(
        text(title)
            .font(sans(12.5, 600.0))
            .color(if enabled { t.text } else { t.muted }),
    );
    if !subtitle.is_empty() {
        body = body.child(text(subtitle).font(sans(10.5, 500.0)).color(t.muted).wrap());
    }
    let mut r = row()
        .key(key)
        .w_full()
        .px(11.0)
        .py(9.0)
        .gap(10.0)
        .radius(12.0)
        .items_center()
        .justify_between()
        .fill(t.row_bg)
        .role("switch")
        .label(title)
        .role_description(subtitle)
        .checked(on)
        .child(body)
        .child(toggle_visual(on, t));
    if enabled {
        r = r
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(t.hover)
            .on_press(move |s: &mut State| flip(s));
    } else {
        r = r.disabled(true);
    }
    r
}

// ---------------------------------------------------------------------------
// Top level
// ---------------------------------------------------------------------------

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = palette();
    let [top, right, bottom, left] = cx.safe_area();

    let mut content = col()
        .key("content")
        .w_full()
        .max_w(1080.0)
        .px(26.0)
        .pt(14.0)
        .pb(30.0)
        .gap(16.0);
    if let Some(banner) = &s.banner {
        content = content.child(banner_view(banner, &t));
    }
    content = content
        .child(hero(s, &t))
        .child(
            row()
                .w_full()
                .gap(16.0)
                .items_start()
                .child(
                    col()
                        .key("left-column")
                        .grow(1.15)
                        .min_w(0.0)
                        .gap(16.0)
                        .child(share_card(s, &t))
                        .child(files_card(s, &t)),
                )
                .child(
                    col()
                        .key("right-column")
                        .grow(0.85)
                        .min_w(0.0)
                        .gap(16.0)
                        .child(settings_card(s, &t))
                        .children(send_card(s, &t)),
                ),
        )
        .child(footer(&t));

    col()
        .key("window")
        .role("window")
        .w_full()
        .h_full()
        .fill(t.bg)
        .pt(top)
        .pr(right)
        .pb(bottom)
        .pl(left)
        .child(header(s, &t))
        .child(
            col()
                .key("scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .scroll(ScrollSpec::default())
                .child(content),
        )
}

fn banner_view(banner: &Banner, t: &Palette) -> El {
    let (fg, bg) = if banner.is_error {
        (t.red, t.red_soft)
    } else {
        (t.green_dark, t.green_soft)
    };
    row()
        .key("banner")
        .role("alert")
        .w_full()
        .padding(11.0)
        .gap(8.0)
        .radius(12.0)
        .border(1.0, fg.alpha(0.22))
        .fill(bg)
        .items_start()
        .child(el().size(7.0, 7.0).radius(3.5).fill(fg).mt(5.0))
        .child(
            text(banner.text.clone())
                .font(sans(12.0, 600.0))
                .color(fg)
                .grow(1.0)
                .wrap(),
        )
}

fn header(s: &State, t: &Palette) -> El {
    let status = if s.sharing.is_some() {
        chip("Sharing", t.green_dark, t.green_soft, Some(t.green))
    } else {
        chip("Idle", t.muted, t.row_bg, Some(t.muted.alpha(0.6)))
    };
    row()
        .key("header")
        .w_full()
        .px(28.0)
        .pt(14.0)
        .pb(12.0)
        .items_center()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.card_border.alpha(0.65))
        .child(
            row()
                .gap(11.0)
                .items_center()
                .child(
                    el().size(34.0, 34.0)
                        .radius(11.0)
                        .fill(t.ink)
                        .center()
                        .child(
                            el().size(18.0, 18.0)
                                .radius(9.0)
                                .border(2.0, t.cream)
                                .center()
                                .child(el().size(6.0, 6.0).radius(3.0).fill(t.orange)),
                        ),
                )
                .child(text("lanslice").font(sans(20.0, 800.0)).color(t.text))
                .child(
                    text(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .font(mono(10.5, 500.0))
                        .color(t.muted.alpha(0.75))
                        .ml(2.0),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(chip(
                    "Local network only",
                    t.green_dark,
                    t.green_soft,
                    Some(t.green),
                ))
                .child(status),
        )
}

fn footer(t: &Palette) -> El {
    row()
        .w_full()
        .justify_between()
        .items_center()
        .px(4.0)
        .pt(2.0)
        .child(
            text("Direct over your local network · No cloud, no account")
                .font(sans(10.5, 500.0))
                .color(t.muted),
        )
        .child(
            text("Settings are saved automatically")
                .font(mono(9.5, 500.0))
                .color(t.muted.alpha(0.7)),
        )
}

fn hero(s: &State, t: &Palette) -> El {
    let (files, dirs, size) = s.counts();
    let sharing = s.sharing.is_some();
    let stat = |value: String, label: &str| {
        col()
            .gap(0.0)
            .child(text(value).font(sans(19.0, 760.0)).color(t.cream))
            .child(text(label).font(mono(9.0, 650.0)).color(t.cream.alpha(0.5)))
    };
    let stats = row()
        .gap(24.0)
        .pt(4.0)
        .child(stat(files.to_string(), "FILES"))
        .child(stat(dirs.to_string(), "FOLDERS"))
        .child(stat(human_size(size), "SIZE"));

    let mut actions = row().gap(9.0).pt(8.0);
    if sharing {
        let label = if s.busy == Busy::Stopping {
            "Stopping…"
        } else {
            "Stop sharing"
        };
        actions = actions.child(button(
            "stop-share",
            label,
            Btn::Light,
            s.busy == Busy::Idle,
            40.0,
            stop_share,
        ));
    } else {
        let label = if s.busy == Busy::Starting {
            "Starting…"
        } else {
            "Start sharing"
        };
        actions = actions.child(button(
            "start-share",
            label,
            Btn::Primary,
            s.busy == Busy::Idle,
            40.0,
            start_share,
        ));
    }
    actions = actions.child(button(
        "hero-choose-folder",
        "Choose folder…",
        Btn::GhostLight,
        true,
        40.0,
        choose_folder,
    ));

    let right = col()
        .items_end()
        .gap(8.0)
        .min_w(150.0)
        .max_w(210.0)
        .child(if sharing {
            chip("Sharing", t.green_dark, t.cream, Some(t.green))
        } else {
            chip(
                "Not sharing",
                t.muted,
                t.cream.alpha(0.9),
                Some(t.muted.alpha(0.55)),
            )
        })
        .child(
            text(if sharing {
                match &s.sharing {
                    Some(info) if info.quick_ready => {
                        "Quick Share is ready for nearby Android devices.".to_string()
                    }
                    _ => "Browser and QR sharing only.".to_string(),
                }
            } else {
                "Nothing is listening until you start a share.".to_string()
            })
            .font(sans(11.0, 500.0))
            .color(t.cream.alpha(0.6))
            .wrap(),
        );

    row()
        .key("hero")
        .w_full()
        .padding(24.0)
        .gap(20.0)
        .items_center()
        .radius(24.0)
        .fill(t.ink)
        .clip_rounded(24.0)
        .drop_shadow(0.0, 10.0, 28.0, t.ink.alpha(0.18))
        .child(
            col()
                .gap(6.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    row()
                        .gap(7.0)
                        .items_center()
                        .child(el().size(7.0, 7.0).radius(3.5).fill(t.orange))
                        .child(
                            text("SHARED FOLDER")
                                .font(mono(10.0, 650.0))
                                .color(t.orange),
                        ),
                )
                .child(
                    text(s.active_folder_name())
                        .font(sans(32.0, 800.0))
                        .color(t.cream)
                        .truncate(),
                )
                .child(
                    text(s.active_path_label())
                        .font(mono(11.5, 500.0))
                        .color(t.cream.alpha(0.58))
                        .truncate_middle(),
                )
                .child(stats)
                .child(actions),
        )
        .child(right)
}

// ---------------------------------------------------------------------------
// Share card
// ---------------------------------------------------------------------------

fn share_card(s: &State, t: &Palette) -> El {
    match &s.sharing {
        None => idle_share_card(s, t),
        Some(info) => active_share_card(s, info, t),
    }
}

fn idle_share_card(s: &State, t: &Palette) -> El {
    let start_label = if s.busy == Busy::Starting {
        "Starting…"
    } else {
        "Start sharing"
    };
    let bullet = |title: &str, detail: &str| {
        row()
            .gap(9.0)
            .items_start()
            .child(el().size(6.0, 6.0).radius(3.0).fill(t.orange).mt(5.0))
            .child(
                col()
                    .gap(0.0)
                    .grow(1.0)
                    .child(text(title).font(sans(12.0, 650.0)).color(t.text))
                    .child(text(detail).font(sans(11.0, 500.0)).color(t.muted).wrap()),
            )
    };
    let mut bullets = col().gap(9.0).pt(2.0).child(bullet(
        "QR + browser for anything",
        "Scan with a phone camera — no app on the remote device.",
    ));
    if s.quick_share && !s.read_only {
        bullets = bullets.child(bullet(
            "Native Android Quick Share",
            "Receive files from the share sheet (auto-accepted) and send files back to nearby phones.",
        ));
    } else {
        bullets = bullets.child(bullet(
            "Quick Share is off",
            "Turn it on in Settings to receive from and send to nearby Android devices.",
        ));
    }
    bullets = bullets.child(bullet(
        "Works offline",
        "A normal LAN, a phone hotspot, or this computer's Internet Sharing.",
    ));
    card(
        "share-card",
        t,
        vec![
            card_head(
                "Share with any device",
                Some(chip("Not sharing", t.muted, t.row_bg, None)),
                t,
            ),
            text(
                "Choose a folder in Settings, then start a share. A QR code and a short link appear here for phones, tablets and computers on this network.",
            )
            .font(sans(12.5, 500.0))
            .color(t.muted)
            .wrap(),
            bullets,
            row().gap(9.0).pt(2.0).child(button(
                "idle-start",
                start_label,
                Btn::Primary,
                s.busy == Busy::Idle,
                40.0,
                start_share,
            )),
        ],
    )
}

fn active_share_card(s: &State, info: &lanslice::session::ShareInfo, t: &Palette) -> El {
    let qr_size = 188.0;
    let qr_box = el()
        .key("qr-box")
        .size(qr_size, qr_size)
        .radius(18.0)
        .fill(Color::WHITE)
        .border(1.0, t.card_border)
        .padding(9.0)
        .center();
    let qr_box = if let Some(img) = &s.qr_image {
        if img.size().is_some() {
            qr_box.child(
                el().key("qr-image")
                    .w_full()
                    .h_full()
                    .pixels(img.pixels())
                    .radius(10.0),
            )
        } else if s.qr_settled {
            qr_box.child(
                text("Couldn't render the QR code")
                    .font(sans(10.5, 600.0))
                    .color(t.red)
                    .wrap(),
            )
        } else {
            qr_box.child(text("Rendering QR…").font(sans(11.0, 500.0)).color(t.muted))
        }
    } else if s.qr_settled {
        qr_box.child(
            text("Couldn't render the QR code")
                .font(sans(10.5, 600.0))
                .color(t.red)
                .wrap(),
        )
    } else {
        qr_box.child(text("Rendering QR…").font(sans(11.0, 500.0)).color(t.muted))
    };

    let url = info.url.clone();
    let open_url = info.url.clone();
    let actions = row()
        .gap(8.0)
        .flex_wrap()
        .child(button(
            "copy-link",
            "Copy link",
            Btn::Primary,
            true,
            38.0,
            move |s, tx| {
                tx.copy(url.clone());
                s.copy_status = Some("Link copied to clipboard".to_string());
            },
        ))
        .child(button(
            "open-browser",
            "Open in browser",
            Btn::Secondary,
            true,
            38.0,
            move |s, tx| {
                if let Err(e) = tx.open_url(&open_url) {
                    s.banner = Some(Banner::error(format!("Could not open the browser: {e}")));
                }
            },
        ));

    let mut details = col()
        .gap(9.0)
        .grow(1.0)
        .min_w(0.0)
        .child(
            text("Scan with any phone camera to browse, download and upload.")
                .font(sans(12.5, 550.0))
                .color(t.muted)
                .wrap(),
        )
        .child(
            col()
                .w_full()
                .padding(10.0)
                .radius(10.0)
                .fill(t.code_bg)
                .border(1.0, t.card_border.alpha(0.7))
                .child(
                    text(info.url.clone())
                        .font(mono(12.0, 550.0))
                        .color(t.text)
                        .wrap_anywhere(),
                ),
        )
        .child(actions);

    if let Some(status) = &s.copy_status {
        details = details.child(
            text(status.clone())
                .font(sans(11.0, 600.0))
                .color(t.green_dark),
        );
    }

    let quick_line = if info.quick_ready {
        row()
            .gap(7.0)
            .items_center()
            .child(el().size(7.0, 7.0).radius(3.5).fill(t.green))
            .child(
                text("Quick Share ready — nearby Android devices can send files here; incoming transfers are accepted automatically.")
                    .font(sans(11.5, 550.0))
                    .color(t.green_dark)
                    .wrap(),
            )
    } else {
        row()
            .gap(7.0)
            .items_center()
            .child(el().size(7.0, 7.0).radius(3.5).fill(t.muted.alpha(0.5)))
            .child(
                text(if info.read_only {
                    "Quick Share is off for read-only shares."
                } else {
                    "Quick Share is off — browser and QR sharing only."
                })
                .font(sans(11.5, 550.0))
                .color(t.muted)
                .wrap(),
            )
    };
    details = details.child(quick_line);

    let via = match &info.iface {
        Some(iface) => format!("via {iface} · {}", info.ip),
        None => format!("{}", info.ip),
    };
    details = details.child(
        row()
            .gap(8.0)
            .items_center()
            .child(text(via).font(mono(10.5, 500.0)).color(t.muted))
            .child(el().size(3.0, 3.0).radius(1.5).fill(t.muted.alpha(0.5)))
            .child(
                text(format!("port {}", info.port))
                    .font(mono(10.5, 500.0))
                    .color(t.muted),
            )
            .children(info.read_only.then(|| {
                row()
                    .ml(4.0)
                    .child(chip("Read-only", t.amber, t.amber_soft, None))
            })),
    );

    let mut children = vec![
        card_head(
            "Scan to open",
            Some(chip(
                if info.quick_ready {
                    "Browser + Quick Share"
                } else {
                    "Browser only"
                },
                t.green_dark,
                t.green_soft,
                Some(t.green),
            )),
            t,
        ),
        row().gap(16.0).items_start().child(qr_box).child(details),
    ];
    if info.fallback_loopback {
        children.push(notice(
            "No LAN address was found, so this link only works on this computer. Join Wi-Fi or a phone hotspot, then start again.",
            t.amber,
            t.amber_soft,
            t,
        ));
    }
    if let Some(warning) = &info.quick_warning {
        children.push(notice(warning.clone(), t.amber, t.amber_soft, t));
    }
    card("share-card", t, children)
}

// ---------------------------------------------------------------------------
// Files card
// ---------------------------------------------------------------------------

fn files_card(s: &State, t: &Palette) -> El {
    let count = s.items.len();
    let count_label = if count == 1 {
        "1 item".to_string()
    } else {
        format!("{count} items")
    };
    let mut head_right =
        row()
            .gap(8.0)
            .items_center()
            .child(chip(&count_label, t.muted, t.row_bg, None));
    let reveal_root = s.active_root();
    let can_reveal =
        s.sharing.is_some() || (!reveal_root.as_os_str().is_empty() && reveal_root.exists());
    head_right = head_right.child(button(
        "reveal-folder",
        "Reveal",
        Btn::Ghost,
        can_reveal,
        30.0,
        move |s, tx| {
            if let Err(e) = tx.reveal_path(&reveal_root) {
                s.banner = Some(Banner::error(format!("Could not reveal the folder: {e}")));
            }
        },
    ));
    head_right = head_right.child(button(
        "refresh-files",
        "Refresh",
        Btn::Ghost,
        true,
        30.0,
        |s, _| refresh_listing(s),
    ));

    let mut body = col().gap(6.0);
    if let Some(err) = &s.items_error {
        body = body.child(notice(err.clone(), t.red, t.red_soft, t));
    } else if s.items.is_empty() {
        body = body.child(
            col()
                .w_full()
                .padding(22.0)
                .gap(4.0)
                .radius(14.0)
                .fill(t.row_bg)
                .items_center()
                .child(
                    text("This folder is empty")
                        .font(sans(13.0, 650.0))
                        .color(t.text),
                )
                .child(
                    text("Files uploaded from a phone or sent with Quick Share will appear here.")
                        .font(sans(11.0, 500.0))
                        .color(t.muted)
                        .wrap(),
                ),
        );
    } else {
        let mut list = col().gap(5.0);
        for item in &s.items {
            list = list.child(file_row(item, t));
        }
        body = body.child(
            col()
                .w_full()
                .max_h(342.0)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    }

    let hint = if s.sharing.is_some() {
        "Updates automatically while sharing."
    } else {
        "Files in the folder you are about to share."
    };
    card(
        "files-card",
        t,
        vec![
            card_head("In this folder", Some(head_right), t),
            body,
            text(hint)
                .font(sans(10.5, 500.0))
                .color(t.muted.alpha(0.85)),
        ],
    )
}

fn file_category(name: &str, is_dir: bool, t: &Palette) -> (Color, Color, String) {
    if is_dir {
        return (t.orange_dark, t.orange_soft, "DIR".to_string());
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
        "JPG" | "JPEG" | "PNG" | "HEIC" | "GIF" | "WEBP" | "SVG" => {
            (Color::srgb(0x1F6F6B), Color::srgb(0xDDF0EE))
        }
        "PDF" => (Color::srgb(0xB23A2A), Color::srgb(0xF9E2DC)),
        "ZIP" | "TAR" | "GZ" | "7Z" | "RAR" => (Color::srgb(0x8A5A12), Color::srgb(0xF8EBCF)),
        "MP4" | "MOV" | "MKV" | "WEBM" => (Color::srgb(0x8A3B6B), Color::srgb(0xF4E0EC)),
        "MP3" | "WAV" | "M4A" | "FLAC" | "OGG" => (Color::srgb(0x5A4A9E), Color::srgb(0xE8E4F7)),
        "MD" | "TXT" => (Color::srgb(0x3E5F8A), Color::srgb(0xE1EAF4)),
        _ => (t.muted, t.code_bg),
    };
    (fg, bg, tag)
}

fn file_row(item: &lanslice::session::FolderItem, t: &Palette) -> El {
    let (fg, bg, tag) = file_category(&item.name, item.is_dir, t);
    let meta = if item.is_dir {
        format!("Folder{}", date_suffix(item.modified_ms))
    } else {
        format!("{}{}", human_size(item.size), date_suffix(item.modified_ms))
    };
    row()
        .key(format!("file-{}", item.name))
        .w_full()
        .px(8.0)
        .py(6.0)
        .gap(10.0)
        .radius(11.0)
        .items_center()
        .fill(t.row_bg)
        .child(
            el().size(32.0, 32.0)
                .radius(9.0)
                .fill(bg)
                .center()
                .child(text(tag).font(mono(8.5, 750.0)).color(fg)),
        )
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(item.name.clone())
                        .font(sans(12.0, 600.0))
                        .color(t.text)
                        .truncate(),
                )
                .child(text(meta).font(mono(9.5, 500.0)).color(t.muted)),
        )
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

// ---------------------------------------------------------------------------
// Settings card
// ---------------------------------------------------------------------------

fn settings_card(s: &State, t: &Palette) -> El {
    let right = if s.sharing.is_some() {
        Some(chip("Applies on next start", t.amber, t.amber_soft, None))
    } else {
        None
    };

    let folder_name = {
        if s.folder.trim().is_empty() {
            "No folder selected".to_string()
        } else {
            PathBuf::from(&s.folder)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| "Shared folder".to_string())
        }
    };
    let folder_detail = {
        if s.folder.trim().is_empty() {
            "Choose a folder to share".to_string()
        } else {
            display_path(&PathBuf::from(&s.folder))
        }
    };
    let folder_row = row()
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .radius(12.0)
        .items_center()
        .fill(t.row_bg)
        .child(
            el().size(32.0, 32.0)
                .radius(9.0)
                .fill(t.orange_soft)
                .center()
                .child(text("DIR").font(mono(8.5, 750.0)).color(t.orange_dark)),
        )
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(folder_name)
                        .font(sans(12.5, 650.0))
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    text(folder_detail)
                        .font(mono(9.5, 500.0))
                        .color(t.muted)
                        .truncate_middle(),
                ),
        )
        .child(button(
            "choose-folder",
            "Choose…",
            Btn::Secondary,
            true,
            32.0,
            choose_folder,
        ));

    let device_input = input_box(
        &s.device_input,
        "device-name",
        "Quick Share device name",
        "lanslice (your-hostname)",
        t,
    )
    .on_edit(|s: &mut State| {
        s.dirty = true;
        &mut s.device_input
    });

    let port_input =
        input_box(&s.port_input, "port", "Port", "Auto", t).on_edit(|s: &mut State| {
            s.dirty = true;
            &mut s.port_input
        });
    let limit_input = input_box(
        &s.limit_input,
        "max-upload",
        "Upload limit per file",
        "Unlimited",
        t,
    )
    .on_edit(|s: &mut State| {
        s.dirty = true;
        &mut s.limit_input
    });

    let quick_subtitle = if s.read_only {
        "Off while read-only is on"
    } else {
        "Receive (auto-accepted) and send nearby"
    };

    card(
        "settings-card",
        t,
        vec![
            card_head("Settings", right, t),
            col()
                .gap(5.0)
                .child(field_label("SHARED FOLDER", t))
                .child(folder_row),
            col()
                .gap(5.0)
                .child(field_label("QUICK SHARE DEVICE NAME", t))
                .child(device_input),
            row()
                .gap(10.0)
                .items_end()
                .child(
                    col()
                        .gap(5.0)
                        .w(92.0)
                        .child(field_label("PORT", t))
                        .child(port_input),
                )
                .child(
                    col()
                        .gap(5.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(field_label("UPLOAD LIMIT PER FILE", t))
                        .child(limit_input),
                ),
            text("Examples: 500MB, 4GiB. Leave blank for unlimited; port blank picks a free port.")
                .font(sans(10.0, 500.0))
                .color(t.muted.alpha(0.85))
                .wrap(),
            col()
                .gap(6.0)
                .child(toggle_row(
                    "toggle-read-only",
                    "Read-only",
                    "No browser uploads and no Quick Share receive",
                    s.read_only,
                    true,
                    t,
                    |s| {
                        s.read_only = !s.read_only;
                        s.dirty = true;
                    },
                ))
                .child(toggle_row(
                    "toggle-hidden",
                    "Include hidden files",
                    "Serve dotfiles from the shared folder",
                    s.include_hidden,
                    true,
                    t,
                    |s| {
                        s.include_hidden = !s.include_hidden;
                        s.dirty = true;
                        s.items_fp = 0;
                        s.refresh_folder();
                    },
                ))
                .child(toggle_row(
                    "toggle-quick-share",
                    "Quick Share",
                    quick_subtitle,
                    s.quick_share,
                    true,
                    t,
                    |s| {
                        s.quick_share = !s.quick_share;
                        s.dirty = true;
                    },
                )),
        ],
    )
}

// ---------------------------------------------------------------------------
// Quick Share send card
// ---------------------------------------------------------------------------

fn send_card(s: &State, t: &Palette) -> Option<El> {
    let info = s.sharing.as_ref()?;
    if !info.quick_ready {
        return None;
    }
    let transfer = s.quick_state.transfer.as_ref();
    let status_chip = if let Some(tr) = transfer {
        let (label, fg, bg) = match tr.state {
            "finished" => ("Sent", t.green_dark, t.green_soft),
            "sending" | "waiting" | "connecting" => ("Sending", t.orange_dark, t.orange_soft),
            "cancelling" => ("Cancelling", t.amber, t.amber_soft),
            "cancelled" => ("Cancelled", t.muted, t.row_bg),
            "rejected" | "disconnected" | "failed" => ("Not sent", t.red, t.red_soft),
            _ => ("Transfer", t.muted, t.row_bg),
        };
        chip(label, fg, bg, None)
    } else if s.quick_state.discovering {
        chip("Discovering", t.orange_dark, t.orange_soft, Some(t.orange))
    } else {
        chip("Ready", t.green_dark, t.green_soft, Some(t.green))
    };

    let mut children = vec![card_head("Send via Quick Share", Some(status_chip), t)];
    if let Some(err) = &s.send_error {
        children.push(notice(err.clone(), t.red, t.red_soft, t));
    }
    if let Some(tr) = transfer {
        children.push(transfer_panel(s, tr, t));
    } else {
        children.push(devices_block(s, t));
        children.push(outbox_block(s, t));
    }
    Some(card("send-card", t, children))
}

fn devices_block(s: &State, t: &Palette) -> El {
    let mut block = col().w_full().gap(9.0);
    if s.quick_state.discovering {
        block = block.child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    row()
                        .gap(7.0)
                        .items_center()
                        .child(el().size(7.0, 7.0).radius(3.5).fill(t.orange))
                        .child(
                            text("Looking for nearby devices…")
                                .font(sans(12.0, 600.0))
                                .color(t.orange_dark),
                        ),
                )
                .child(button(
                    "quick-stop",
                    "Stop",
                    Btn::Ghost,
                    s.quick_pending.is_none(),
                    30.0,
                    |s, _| quick_stop(s),
                )),
        );

        if s.quick_state.devices.is_empty() {
            block = block.child(
                text("No devices yet. Open Quick Share → Receive on the Android phone, or show a QR code for a phone that is not visible on the network.")
                    .font(sans(11.0, 500.0))
                    .color(t.muted)
                    .wrap(),
            );
        } else {
            let mut list = col().gap(6.0);
            for device in &s.quick_state.devices {
                let selected = s.send_selected.as_deref() == Some(device.id.as_str());
                let id = device.id.clone();
                let kind_label = match device.kind {
                    "qr" => "QR",
                    "bluetooth" => "Bluetooth",
                    _ => "LAN",
                };
                let kind_fg = if device.kind == "qr" {
                    t.orange_dark
                } else {
                    t.muted
                };
                let kind_bg = if device.kind == "qr" {
                    t.orange_soft
                } else {
                    t.code_bg
                };
                let row_el = row()
                    .key(format!("device-{}", device.id))
                    .w_full()
                    .h(42.0)
                    .px(11.0)
                    .gap(8.0)
                    .radius(11.0)
                    .items_center()
                    .fill(if selected { t.orange_soft } else { t.row_bg })
                    .border(
                        if selected { 1.5 } else { 1.0 },
                        if selected { t.orange } else { t.card_border },
                    )
                    .role("radio")
                    .label(format!("Send to {}", device.name))
                    .checked(selected)
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .hover(t.hover)
                    .on_press(move |s: &mut State| {
                        s.send_selected = Some(id.clone());
                        s.send_error = None;
                    })
                    .child(
                        el().size(22.0, 22.0)
                            .radius(11.0)
                            .fill(if selected { t.orange } else { t.card })
                            .border(1.0, if selected { t.orange } else { t.card_border })
                            .center()
                            .children(selected.then(|| el().size(8.0, 8.0).radius(4.0).fill(t.ink)))
                            .a11y_hidden(),
                    )
                    .child(
                        text(device.name.clone())
                            .font(sans(12.5, 650.0))
                            .color(t.text)
                            .grow(1.0)
                            .truncate(),
                    )
                    .child(chip(kind_label, kind_fg, kind_bg, None));
                list = list.child(row_el);
            }
            block = block.child(list);
        }

        if s.quick_state.qr_url.is_some() {
            let qr = qr_thumb(s, t, 122.0);
            block = block.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .items_start()
                    .padding(10.0)
                    .radius(12.0)
                    .fill(t.card)
                    .border(1.0, t.card_border)
                    .child(qr)
                    .child(
                        col()
                            .gap(4.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .child(
                                text("Scan to make this phone discoverable")
                                    .font(sans(11.5, 650.0))
                                    .color(t.text),
                            )
                            .child(
                                text("Use the Android camera or Quick Share scanner. Keep both devices on the same Wi-Fi or hotspot.")
                                    .font(sans(10.5, 500.0))
                                    .color(t.muted)
                                    .wrap(),
                            )
                            .child(
                                text("quickshare.google")
                                    .font(mono(9.0, 500.0))
                                    .color(t.muted.alpha(0.7)),
                            ),
                    ),
            );
        }

        let mut actions = row().gap(8.0);
        actions = actions.child(button(
            "quick-show-qr",
            if s.quick_state.qr_url.is_some() {
                "New QR code"
            } else {
                "Show QR code"
            },
            Btn::Secondary,
            s.quick_pending.is_none(),
            34.0,
            |s, _| quick_discover(s, true),
        ));
        block = block.child(actions);
    } else {
        block = block.child(
            text("Push files to a nearby Android device with Quick Share. Discover devices already set to be visible, or show a QR code for a hidden phone.")
                .font(sans(11.5, 500.0))
                .color(t.muted)
                .wrap(),
        );
        block = block.child(
            row()
                .gap(8.0)
                .child(button(
                    "quick-discover",
                    "Find nearby devices",
                    Btn::Secondary,
                    s.quick_pending.is_none(),
                    36.0,
                    |s, _| quick_discover(s, false),
                ))
                .child(button(
                    "quick-qr-direct",
                    "Show QR code",
                    Btn::Ghost,
                    s.quick_pending.is_none(),
                    36.0,
                    |s, _| quick_discover(s, true),
                )),
        );
    }
    block
}

fn qr_thumb(s: &State, t: &Palette, size: f32) -> El {
    let base = el()
        .key("quick-qr")
        .size(size, size)
        .radius(12.0)
        .fill(Color::WHITE)
        .border(1.0, t.card_border)
        .padding(6.0)
        .center();
    if s.quick_qr_url.is_some() {
        if let Some(img) = &s.quick_qr_image {
            if img.size().is_some() {
                return base.child(
                    el().key("quick-qr-img")
                        .w_full()
                        .h_full()
                        .pixels(img.pixels())
                        .radius(8.0),
                );
            }
        }
        if s.quick_qr_settled {
            base.child(text("QR failed").font(sans(9.5, 600.0)).color(t.red).wrap())
        } else {
            base.child(text("Rendering…").font(sans(9.5, 500.0)).color(t.muted))
        }
    } else {
        base
    }
}

fn outbox_block(s: &State, t: &Palette) -> El {
    let mut block = col().w_full().gap(8.0);
    let total = s.send_total_bytes();
    let summary = if s.send_files.is_empty() {
        String::new()
    } else if s.send_files.len() == 1 {
        format!("1 file · {}", human_size(total))
    } else {
        format!("{} files · {}", s.send_files.len(), human_size(total))
    };
    let mut head = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(field_label("FILES TO SEND", t));
    if !summary.is_empty() {
        head = head.child(text(summary).font(mono(9.5, 500.0)).color(t.muted));
    }
    block = block.child(head);

    if s.send_files.is_empty() {
        block = block.child(
            text("No files selected yet.")
                .font(sans(11.0, 500.0))
                .color(t.muted),
        );
    } else {
        let editing_locked = s.quick_pending == Some(QuickPending::Send);
        let mut list = col().gap(5.0);
        for (idx, path) in s.send_files.iter().enumerate() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            let size = s.send_sizes.get(path).copied().unwrap_or(0);
            let (fg, bg, tag) = file_category(&name, false, t);
            let remove = if editing_locked {
                el().key(format!("remove-send-file-{idx}"))
                    .size(26.0, 26.0)
                    .center()
                    .disabled(true)
                    .child(text("×").font(sans(15.0, 600.0)).color(t.muted.alpha(0.35)))
            } else {
                el().key(format!("remove-send-file-{idx}"))
                    .role("button")
                    .label(format!("Remove {name} from files to send"))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .size(26.0, 26.0)
                    .radius(13.0)
                    .center()
                    .hover(t.press)
                    .on_press(move |s: &mut State| {
                        if idx < s.send_files.len() {
                            let removed = s.send_files.remove(idx);
                            s.send_sizes.remove(&removed);
                        }
                        s.send_error = None;
                    })
                    .child(text("×").font(sans(15.0, 600.0)).color(t.muted))
            };
            list = list.child(
                row()
                    .key(format!("send-file-{idx}"))
                    .w_full()
                    .px(8.0)
                    .py(5.0)
                    .gap(8.0)
                    .radius(10.0)
                    .items_center()
                    .fill(t.row_bg)
                    .child(
                        el().size(26.0, 26.0)
                            .radius(8.0)
                            .fill(bg)
                            .center()
                            .child(text(tag).font(mono(7.5, 750.0)).color(fg)),
                    )
                    .child(
                        text(name.clone())
                            .font(sans(11.5, 600.0))
                            .color(t.text)
                            .grow(1.0)
                            .truncate(),
                    )
                    .child(text(human_size(size)).font(mono(9.0, 500.0)).color(t.muted))
                    .child(remove),
            );
        }
        block = block.child(
            col()
                .w_full()
                .max_h(150.0)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    }

    let can_send = s.send_selected.is_some()
        && !s.send_files.is_empty()
        && s.quick_pending != Some(QuickPending::Send);
    let send_label = if s.quick_pending == Some(QuickPending::Send) {
        "Sending…".to_string()
    } else if s.send_files.len() == 1 {
        format!("Send 1 file ({})", human_size(total))
    } else {
        format!("Send {} files ({})", s.send_files.len(), human_size(total))
    };
    block = block.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(button(
                "quick-choose-files",
                "Choose files…",
                Btn::Secondary,
                s.quick_pending != Some(QuickPending::Send),
                36.0,
                quick_choose_files,
            ))
            .child(el().grow(1.0))
            .child(button(
                "quick-send",
                &send_label,
                Btn::Primary,
                can_send,
                36.0,
                |s, _| quick_send(s),
            )),
    );
    if s.send_selected.is_none() && !s.send_files.is_empty() {
        block = block.child(
            text("Pick a nearby device above to send these files.")
                .font(sans(10.5, 550.0))
                .color(t.muted),
        );
    }
    block
}

fn transfer_state_text(tr: &TransferView) -> String {
    match tr.state {
        "connecting" => "Connecting…".to_string(),
        "waiting" => "Confirm on the phone — check the PIN.".to_string(),
        "sending" => "Sending over the local network…".to_string(),
        "cancelling" => "Cancelling…".to_string(),
        "finished" => "Sent".to_string(),
        "rejected" => "The phone declined the transfer.".to_string(),
        "cancelled" => "Transfer cancelled.".to_string(),
        "disconnected" => "The connection closed before the transfer finished.".to_string(),
        "failed" => "The transfer failed.".to_string(),
        _ => tr.state.to_string(),
    }
}

fn transfer_panel(s: &State, tr: &TransferView, t: &Palette) -> El {
    let mut panel = col().w_full().gap(10.0);
    let sent = tr.sent_bytes.min(tr.total_bytes);
    let frac = if tr.total_bytes > 0 {
        (sent as f32 / tr.total_bytes as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pct = (frac * 100.0).round() as u32;
    let state_fg = match tr.state {
        "finished" => t.green_dark,
        "rejected" | "disconnected" | "failed" => t.red,
        _ => t.orange_dark,
    };

    panel = panel.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                el().size(32.0, 32.0)
                    .radius(9.0)
                    .fill(if tr.ok { t.green_soft } else { t.orange_soft })
                    .center()
                    .child(text("QS").font(mono(10.0, 750.0)).color(if tr.ok {
                        t.green_dark
                    } else {
                        t.orange_dark
                    })),
            )
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text(tr.device_name.clone())
                            .font(sans(13.0, 700.0))
                            .color(t.text)
                            .truncate(),
                    )
                    .child(
                        text(transfer_state_text(tr))
                            .font(sans(11.0, 550.0))
                            .color(state_fg)
                            .wrap(),
                    ),
            ),
    );

    if let Some(pin) = &tr.pin {
        if !tr.done {
            panel = panel.child(
                row()
                    .w_full()
                    .padding(10.0)
                    .gap(10.0)
                    .radius(12.0)
                    .items_center()
                    .fill(t.amber_soft)
                    .child(text("PIN").font(mono(9.5, 700.0)).color(t.amber))
                    .child(text(pin.clone()).font(mono(20.0, 750.0)).color(t.text))
                    .child(
                        text("Confirm this matches the number on the phone.")
                            .font(sans(10.5, 500.0))
                            .color(t.amber)
                            .grow(1.0)
                            .wrap(),
                    ),
            );
        }
    }

    let bar_fg = if tr.ok {
        t.green
    } else if tr.done {
        t.muted
    } else {
        t.orange
    };
    let bar = el()
        .key("transfer-bar")
        .h(8.0)
        .radius(4.0)
        .w_frac(frac)
        .fill(bar_fg);
    panel = panel.child(
        col()
            .w_full()
            .gap(5.0)
            .child(
                el().key("transfer-track")
                    .w_full()
                    .h(8.0)
                    .radius(4.0)
                    .fill(t.track)
                    .clip_rounded(4.0)
                    .child(bar),
            )
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(
                        text(format!(
                            "{} of {}",
                            human_size(sent),
                            human_size(tr.total_bytes)
                        ))
                        .font(mono(10.0, 500.0))
                        .color(t.muted),
                    )
                    .child(
                        text(format!("{pct}%"))
                            .font(mono(10.0, 600.0))
                            .color(t.muted),
                    ),
            ),
    );

    let mut files = col().gap(4.0);
    for file in &tr.files {
        files = files.child(
            row()
                .w_full()
                .justify_between()
                .gap(8.0)
                .child(
                    text(file.name.clone())
                        .font(sans(11.0, 550.0))
                        .color(t.text)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text(human_size(file.size))
                        .font(mono(9.5, 500.0))
                        .color(t.muted),
                ),
        );
    }
    panel = panel.child(
        col()
            .w_full()
            .max_h(120.0)
            .scroll(ScrollSpec::default())
            .child(files),
    );

    if tr.done {
        let (msg, fg, bg) = if tr.ok {
            (
                format!(
                    "Sent {} {} to {}.",
                    tr.files.len(),
                    if tr.files.len() == 1 { "file" } else { "files" },
                    tr.device_name
                ),
                t.green_dark,
                t.green_soft,
            )
        } else if let Some(err) = &tr.error {
            (err.clone(), t.red, t.red_soft)
        } else if tr.state == "cancelled" {
            ("Transfer cancelled.".to_string(), t.muted, t.row_bg)
        } else {
            (
                "The transfer did not finish.".to_string(),
                t.red,
                t.red_soft,
            )
        };
        panel = panel.child(notice(msg, fg, bg, t));
        panel = panel.child(row().w_full().justify_end().child(button(
            "quick-send-more",
            "Send more",
            Btn::Secondary,
            s.quick_pending.is_none(),
            34.0,
            |s, _| quick_discover(s, false),
        )));
    } else {
        let cancelling = tr.state == "cancelling" || s.quick_pending == Some(QuickPending::Cancel);
        panel = panel.child(row().w_full().justify_end().child(button(
            "quick-cancel",
            if cancelling {
                "Cancelling…"
            } else {
                "Cancel"
            },
            Btn::Danger,
            !cancelling,
            34.0,
            |s, _| quick_cancel(s),
        )));
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_category_handles_unicode_and_missing_extensions() {
        let t = palette();
        let (_, _, tag) = file_category("photo.éé", false, &t);
        assert_eq!(tag.chars().count(), 2);
        let (_, _, tag) = file_category("README", false, &t);
        assert_eq!(tag, "FILE");
        let (_, _, tag) = file_category("backup.tar.gz", false, &t);
        assert_eq!(tag, "GZ");
        let (_, _, tag) = file_category("Anything", true, &t);
        assert_eq!(tag, "DIR");
    }
}
