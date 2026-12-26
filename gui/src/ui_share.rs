use lanslice::session::{FolderItem, ShareInfo};

use super::*;
use crate::{
    copy_link, open_browser, refresh_listing, reveal_folder, select_settings_section, start_share,
    stop_share, SettingsSection,
};

pub(super) fn share_tab(s: &State, t: &Palette, _avail_h: f32) -> El {
    let mut content = col().w_full().gap(16.0);
    match &s.sharing {
        None => {
            content = content.child(idle_folder_card(s, t));
        }
        Some(info) => {
            content = content.child(active_folder_card(s, t));
            content = content.child(active_body(s, info, t));
        }
    }
    content
}

fn folder_badge(t: &Palette) -> El {
    el().size(42.0, 42.0)
        .radius(12.0)
        .fill(t.accent_soft)
        .center()
        .a11y_hidden()
        .child(text("DIR").font(mono(11.0, 750.0)).color(t.accent_dark))
}

fn open_share_settings(s: &mut State, _: &mut Tx) {
    select_settings_section(s, SettingsSection::ShareLink);
    open_settings(s);
}

fn change_in_settings(t: &Palette) -> El {
    with_help(
        button(
            t,
            "share-change-settings",
            "Change in Settings",
            Btn::Ghost,
            true,
            36.0,
            open_share_settings,
        ),
        "Open Settings to change the shared folder",
        None,
    )
}

fn idle_folder_card(s: &State, t: &Palette) -> El {
    let empty = s.folder.trim().is_empty();
    let name = if empty {
        "No folder selected".to_string()
    } else {
        s.active_folder_name()
    };
    let path = if empty {
        "Choose a folder in Settings.".to_string()
    } else {
        s.active_path_label()
    };
    let starting = s.busy == Busy::Starting;

    let control = if empty {
        with_help(
            button(
                t,
                "share-open-settings",
                "Open Settings",
                Btn::Primary,
                s.busy == Busy::Idle,
                40.0,
                open_share_settings,
            ),
            "Open Settings",
            Some(Key::Comma),
        )
    } else if starting {
        button(
            t,
            "start-share",
            "Starting…",
            Btn::Primary,
            false,
            40.0,
            start_share,
        )
    } else {
        with_help(
            button(
                t,
                "start-share",
                "Start sharing",
                Btn::Primary,
                s.busy == Busy::Idle,
                40.0,
                start_share,
            ),
            "Start sharing",
            Some(Key::Enter),
        )
    };

    let mut right = row().gap(8.0).items_center();
    if !empty {
        right = right.child(change_in_settings(t));
    }
    right = right.child(control);

    let mut children = vec![row()
        .w_full()
        .gap(14.0)
        .items_center()
        .child(folder_badge(t))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .min_w(0.0)
                .child(field_label("Folder", t))
                .child(text(name).font(sans(24.0, 780.0)).color(t.text).truncate())
                .child(
                    text(path)
                        .font(mono(12.0, 500.0))
                        .color(t.muted)
                        .truncate_middle(),
                ),
        )
        .child(right)];

    if !empty {
        let receive_note = if s.quick_share_enabled() {
            "Quick Share receive stays on while Lanslice is open, saving incoming files here. Start to show a browser QR code and link."
        } else {
            "Start to show a QR code and link for this folder. Quick Share receive is off in Settings."
        };
        children.push(
            text(receive_note)
                .font(sans(12.5, 500.0))
                .color(t.muted)
                .wrap(),
        );
    }
    if starting {
        children.push(
            text("Opening your link…")
                .font(sans(12.5, 600.0))
                .color(t.accent_dark),
        );
    }
    card("folder-card", t, children)
}

fn active_folder_card(s: &State, t: &Palette) -> El {
    let name = s.active_folder_name();
    let path = s.active_path_label();
    let stopping = s.busy == Busy::Stopping;
    let stop_label = if stopping {
        "Stopping…"
    } else {
        "Stop sharing"
    };
    let stop = with_help(
        button(
            t,
            "stop-share",
            stop_label,
            Btn::Primary,
            s.busy == Busy::Idle,
            40.0,
            stop_share,
        ),
        "Stop sharing",
        Some(Key::Enter),
    );
    let right = row()
        .gap(8.0)
        .items_center()
        .child(change_in_settings(t))
        .child(stop);
    card(
        "folder-card",
        t,
        vec![row()
            .w_full()
            .gap(14.0)
            .items_center()
            .child(folder_badge(t))
            .child(
                col()
                    .gap(2.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(field_label("Folder", t))
                    .child(text(name).font(sans(24.0, 780.0)).color(t.text).truncate())
                    .child(
                        text(path)
                            .font(mono(12.0, 500.0))
                            .color(t.muted)
                            .truncate_middle(),
                    ),
            )
            .child(right)],
    )
}

fn active_body(s: &State, info: &ShareInfo, t: &Palette) -> El {
    let top = row()
        .w_full()
        .gap(16.0)
        .items_start()
        .child(qr_card(s, info, t).grow(1.05).min_w(0.0))
        .child(link_status_card(info, t).grow(0.95).min_w(0.0));
    col().w_full().gap(16.0).child(top).child(files_card(s, t))
}

fn qr_card(s: &State, info: &ShareInfo, t: &Palette) -> El {
    let qr_size = 188.0;
    let qr_box = el()
        .key("qr-box")
        .size(qr_size, qr_size)
        .radius(18.0)
        .fill(Color::WHITE)
        .border(1.0, t.card_border)
        .padding(9.0)
        .center()
        .role("img")
        .label("QR code to open the share link");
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

    let copy = with_help(
        button(
            t,
            "copy-link",
            "Copy link",
            Btn::Primary,
            true,
            38.0,
            copy_link,
        ),
        "Copy link",
        Some(Key::C),
    );
    let open = with_help(
        button(
            t,
            "open-browser",
            "Open in browser",
            Btn::Secondary,
            true,
            38.0,
            open_browser,
        ),
        "Open in browser",
        None,
    );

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
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .items_center()
                .child(copy)
                .child(open),
        );
    if let Some(status) = &s.copy_status {
        details = details.child(
            text(status.clone())
                .key("copy-status")
                .role("status")
                .font(sans(11.5, 600.0))
                .color(t.green_dark),
        );
    }

    card(
        "qr-card",
        t,
        vec![
            text("Scan to open").font(sans(16.0, 750.0)).color(t.text),
            row()
                .w_full()
                .gap(16.0)
                .items_start()
                .child(qr_box)
                .child(details),
        ],
    )
}

fn format_cert_fingerprint(raw: &str) -> String {
    let hex: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.is_empty() {
        return raw.trim().to_string();
    }
    let chars: Vec<char> = hex.chars().collect();
    chars
        .chunks(32)
        .map(|line| {
            line.chunks(4)
                .map(|group| group.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn link_status_card(info: &ShareInfo, t: &Palette) -> El {
    let mode_chip = if info.quick_ready {
        chip(
            "Browser + Quick Share",
            t.green_dark,
            t.green_soft,
            Some(t.green),
        )
    } else {
        chip("Browser only", t.muted, t.row_bg, None)
    };
    let mut chips = row().gap(6.0).items_center().child(mode_chip);
    if info.read_only {
        chips = chips.child(chip("Read-only", t.amber, t.amber_soft, None));
    }

    let addr = if info.fallback_loopback || info.iface.is_none() {
        format!("{} · port {}", info.ip, info.port)
    } else {
        format!(
            "via {} · {} · port {}",
            info.iface.as_deref().unwrap_or_default(),
            info.ip,
            info.port
        )
    };

    let (quick_text, quick_fg, quick_dot) = if info.quick_ready {
        (
            "Quick Share receive is on while this link is running. Incoming files are saved to this folder; untrusted senders wait for your approval.",
            t.green_dark,
            t.green,
        )
    } else if info.read_only {
        (
            "Quick Share is off while Read-only is on. Browser uploads are off too.",
            t.muted,
            t.muted.alpha(0.6),
        )
    } else {
        (
            "Quick Share is off. Browser and QR sharing only.",
            t.muted,
            t.muted.alpha(0.6),
        )
    };

    let mut children = vec![
        card_head("Link status", Some(chips), t),
        text(addr).font(mono(11.5, 500.0)).color(t.muted).wrap(),
        row()
            .w_full()
            .gap(8.0)
            .items_start()
            .child(el().size(7.0, 7.0).radius(3.5).fill(quick_dot).mt(5.0))
            .child(
                text(quick_text)
                    .font(sans(12.5, 500.0))
                    .color(quick_fg)
                    .grow(1.0)
                    .wrap(),
            ),
    ];
    children.push(
        col()
            .w_full()
            .padding(10.0)
            .gap(5.0)
            .radius(10.0)
            .fill(t.code_bg)
            .border(1.0, t.card_border.alpha(0.7))
            .child(
                text("Certificate SHA-256")
                    .font(sans(11.5, 650.0))
                    .color(t.text),
            )
            .child(
                text(format_cert_fingerprint(&info.fingerprint))
                    .key("cert-fingerprint")
                    .font(mono(11.0, 550.0))
                    .color(t.text)
                    .wrap(),
            )
            .child(
                text("Each share has a new self-signed certificate. Compare this fingerprint with the one in your browser before continuing.")
                    .font(sans(11.5, 500.0))
                    .color(t.muted)
                    .wrap(),
            ),
    );
    if info.fallback_loopback {
        children.push(callout(
            "No LAN address found. This link only works on this computer.",
            t.amber,
            t.amber_soft,
            "status",
            t,
        ));
    }
    if let Some(warning) = &info.quick_warning {
        children.push(callout(warning.clone(), t.amber, t.amber_soft, "status", t));
    }
    card("link-status-card", t, children)
}

fn files_card(s: &State, t: &Palette) -> El {
    let count_label = plural(s.items.len(), "item", "items");
    let reveal_tip = if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Reveal folder"
    };
    let reveal = with_help(
        button(
            t,
            "reveal-folder",
            "Reveal",
            Btn::Ghost,
            true,
            30.0,
            reveal_folder,
        ),
        reveal_tip,
        None,
    );
    let refresh = with_help(
        button(
            t,
            "refresh-files",
            "Refresh folder list",
            Btn::Ghost,
            true,
            30.0,
            |s, _| refresh_listing(s),
        ),
        "Refresh folder list",
        Some(Key::R),
    );
    let right = row()
        .gap(8.0)
        .items_center()
        .child(chip(count_label, t.muted, t.row_bg, None))
        .child(reveal)
        .child(refresh);

    let mut body = col().w_full().gap(6.0);
    if let Some(err) = &s.items_error {
        let message = if err.starts_with("Cannot read this folder") {
            err.clone()
        } else {
            format!("Cannot read this folder: {err}")
        };
        body = body.child(callout(message, t.red, t.red_soft, "alert", t));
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
                    text("This folder is empty.")
                        .font(sans(13.0, 650.0))
                        .color(t.text),
                )
                .child(
                    text("Files uploaded from a phone or received with Quick Share will appear here.")
                        .font(sans(11.5, 500.0))
                        .color(t.muted)
                        .wrap(),
                ),
        );
    } else {
        let mut list = col().gap(6.0);
        for item in &s.items {
            list = list.child(folder_row(item, t));
        }
        body = body.child(
            col()
                .w_full()
                .max_h(320.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    }

    card(
        "files-card",
        t,
        vec![card_head("Folder contents", Some(right), t), body],
    )
}

fn folder_row(item: &FolderItem, t: &Palette) -> El {
    let (fg, bg, tag) = file_category(&item.name, item.is_dir, t);
    let meta = if item.is_dir {
        format!("Folder{}", date_suffix(item.modified_ms))
    } else {
        format!("{}{}", fmt_size(item.size), date_suffix(item.modified_ms))
    };
    row()
        .key(format!("file-{}", item.name))
        .w_full()
        .px(10.0)
        .py(6.0)
        .gap(10.0)
        .radius(12.0)
        .items_center()
        .fill(t.row_bg)
        .child(
            el().size(32.0, 32.0)
                .radius(9.0)
                .fill(bg)
                .center()
                .a11y_hidden()
                .child(text(tag).font(mono(10.0, 750.0)).color(fg)),
        )
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(item.name.clone())
                        .font(sans(12.5, 600.0))
                        .color(t.text)
                        .truncate(),
                )
                .child(text(meta).font(mono(11.0, 500.0)).color(t.muted)),
        )
}
