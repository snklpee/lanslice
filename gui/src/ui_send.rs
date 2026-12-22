use lanslice::quick::{DeviceView, TransferView};

use super::*;
use crate::{
    choose_files, open_settings, quick_cancel, quick_discover, quick_send, quick_stop,
    remove_send_file, retry_send, send_more, set_share_menu, QuickPending,
};

pub(super) fn drop_scrim(t: &Palette) -> El {
    el().key("drop-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(t.bg.alpha(0.86))
        .child(
            col()
                .padding(28.0)
                .px(48.0)
                .gap(6.0)
                .radius(22.0)
                .fill(t.card)
                .border(1.5, t.accent)
                .border_dash(8.0, 6.0)
                .items_center()
                .child(
                    text("Drop files to add")
                        .font(sans(20.0, 780.0))
                        .color(t.text),
                ),
        )
}

pub(super) fn send_tab(s: &State, t: &Palette, avail_h: f32) -> El {
    let transfer = s.active_transfer();
    if s.send_files.is_empty() && transfer.is_none() {
        return empty_state(s, t, avail_h);
    }
    staged_state(s, t, avail_h, transfer)
}

fn empty_state(s: &State, t: &Palette, avail_h: f32) -> El {
    let mut wrap = col()
        .w_full()
        .min_h((avail_h - 48.0).max(320.0))
        .items_center()
        .justify_center()
        .gap(14.0);
    if let Some(notice) = &s.send_notice {
        wrap = wrap.child(row().w_full().max_w(720.0).child(notice_box(notice, t)));
    }

    let pill = row()
        .h(40.0)
        .px(18.0)
        .radius(10.0)
        .items_center()
        .justify_center()
        .fill(t.accent)
        .hover(t.accent_hover)
        .press(t.accent_press())
        .motion(motion::SNAPPY)
        .cursor(Cursor::Pointer)
        .a11y_hidden()
        .on_press(|s: &mut State, tx: &mut Tx| choose_files(s, tx))
        .child(text("Add files…").font(sans(13.0, 650.0)).color(t.ink));

    let dropzone = col()
        .key("dropzone")
        .role("button")
        .label("Add files…")
        .w_full()
        .max_w(720.0)
        .min_h(320.0)
        .px(32.0)
        .py(28.0)
        .gap(14.0)
        .radius(22.0)
        .fill(t.card)
        .border(1.5, t.card_border.alpha(0.9))
        .border_dash(8.0, 6.0)
        .items_center()
        .justify_center()
        .motion(motion::SNAPPY)
        .hover(t.accent_soft.alpha(0.45))
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 2.0, t.text)
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut State, tx: &mut Tx| choose_files(s, tx))
        .child(
            el().size(54.0, 54.0)
                .radius(27.0)
                .fill(t.accent_soft)
                .center()
                .a11y_hidden()
                .child(text("↑").font(sans(24.0, 750.0)).color(t.accent_dark)),
        )
        .child(
            text("Drop files to send")
                .font(sans(22.0, 780.0))
                .color(t.text),
        )
        .child(
            text("Drop files anywhere on this tab, or choose them from Finder.")
                .font(sans(13.0, 500.0))
                .color(t.muted)
                .wrap(),
        )
        .child(pill);

    wrap = wrap.child(with_help(dropzone, "Add files", Some(Key::O)));
    if s.share_menu == crate::platform::ShareMenu::Off {
        wrap = wrap.child(button(
            t,
            "add-to-share-menu",
            "Add Lanslice to Finder's Share menu",
            Btn::Ghost,
            !s.share_menu_busy,
            30.0,
            |s, _| set_share_menu(s, true),
        ));
    }
    wrap
}

fn staged_state(s: &State, t: &Palette, avail_h: f32, transfer: Option<&TransferView>) -> El {
    let list_max = (avail_h - 250.0).clamp(168.0, 440.0);
    let left = files_card(s, t, transfer, list_max);
    let right = match transfer {
        Some(tr) => transfer_card(s, tr, t),
        None => devices_card(s, t),
    };
    let cols = row()
        .w_full()
        .gap(16.0)
        .items_start()
        .child(left.grow(1.05).min_w(0.0))
        .child(right.grow(0.95).min_w(0.0));
    let mut body = col().w_full().gap(16.0).child(cols);
    if transfer.is_none() {
        body = body.child(action_bar(s, t));
    }
    body
}

fn files_card(s: &State, t: &Palette, transfer: Option<&TransferView>, list_max: f32) -> El {
    let locked = transfer.is_some();
    let display: Vec<(String, u64)> = if !s.send_files.is_empty() {
        s.send_files
            .iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string_lossy().into_owned());
                let size = s.send_sizes.get(path).copied().unwrap_or(0);
                (name, size)
            })
            .collect()
    } else if let Some(tr) = transfer {
        tr.files.iter().map(|f| (f.name.clone(), f.size)).collect()
    } else {
        Vec::new()
    };
    let n = display.len();
    let total: u64 = display.iter().map(|(_, size)| *size).sum();
    let can_add = !locked && s.quick_pending != Some(QuickPending::Send) && n < 200;
    let add = with_help(
        button(
            t,
            "add-files",
            "Add files…",
            Btn::Secondary,
            can_add,
            32.0,
            choose_files,
        ),
        "Add files",
        Some(Key::O),
    );
    let head = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(10.0)
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text("Files").font(sans(16.0, 750.0)).color(t.text))
                .child(
                    text(file_summary(n, total))
                        .font(mono(11.0, 500.0))
                        .color(t.muted),
                ),
        )
        .child(add);

    let mut children = vec![head];
    if let Some(notice) = &s.send_notice {
        children.push(notice_box(notice, t));
    }

    let mut list = col().gap(6.0);
    for (idx, (name, size)) in display.into_iter().enumerate() {
        let (fg, bg, tag) = file_category(&name, false, t);
        let remove = if locked {
            el().key(format!("remove-send-file-{idx}"))
                .size(36.0, 36.0)
                .radius(10.0)
                .center()
                .disabled(true)
                .a11y_hidden()
                .child(text("×").font(sans(16.0, 600.0)).color(t.muted.alpha(0.35)))
        } else {
            with_help(
                el().key(format!("remove-send-file-{idx}"))
                    .role("button")
                    .label(format!("Remove {name}"))
                    .size(36.0, 36.0)
                    .radius(10.0)
                    .center()
                    .hover(t.press)
                    .motion(motion::SNAPPY)
                    .focusable(true)
                    .press_on_return()
                    .focus_ring(2.0, 2.0, t.text)
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut State| remove_send_file(s, idx))
                    .child(text("×").font(sans(16.0, 600.0)).color(t.muted)),
                format!("Remove {name}"),
                None,
            )
        };
        list = list.child(
            row()
                .key(format!("send-file-{idx}"))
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
                    text(name)
                        .font(sans(12.5, 600.0))
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(fmt_size(size)).font(mono(11.0, 500.0)).color(t.muted))
                .child(remove),
        );
    }
    if n == 0 {
        list = list.child(
            text("No files staged.")
                .font(sans(12.0, 500.0))
                .color(t.muted),
        );
    }
    children.push(
        col()
            .w_full()
            .max_h(list_max)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(list),
    );
    card("files-card", t, children)
}

fn kind_chip(kind: &str, t: &Palette) -> El {
    match kind {
        "qr" => chip("QR", t.accent_dark, t.accent_soft, None),
        "bluetooth" => chip("Bluetooth", t.blue, t.blue_soft, None),
        _ => chip("LAN", t.muted, t.code_bg, None),
    }
}

fn devices_card(s: &State, t: &Palette) -> El {
    let quick_on = match &s.sharing {
        Some(info) => info.quick_ready,
        None => s.quick_share_enabled(),
    };
    let mut children = vec![card_head("Nearby devices", None, t)];

    if !quick_on {
        let read_only = s
            .sharing
            .as_ref()
            .map(|info| info.read_only)
            .unwrap_or(s.read_only);
        let message = if read_only {
            "Quick Share is off while Read-only is on."
        } else {
            "Quick Share is off. Turn it on in Settings to send to Android devices."
        };
        children.push(callout(message, t.amber, t.amber_soft, "status", t));
        let open = with_help(
            button(
                t,
                "quick-open-settings",
                "Open Settings",
                Btn::Secondary,
                true,
                36.0,
                |s, _| open_settings(s),
            ),
            "Open Settings",
            Some(Key::Comma),
        );
        children.push(row().w_full().child(open));
        return card("devices-card", t, children);
    }

    let qs = &s.quick_state;
    let show_qr = s.quick_qr_url.is_some() || qs.qr_url.is_some();
    let engine_on = s.quick.is_some() || qs.available;

    if show_qr {
        children.push(qr_panel(s, t));
    }

    if qs.discovering {
        children.push(discovering_row(s, t));
        if !qs.devices.is_empty() {
            children.push(device_list(s, t, &qs.devices));
        }
        if !show_qr {
            let show = with_help(
                button(
                    t,
                    "quick-show-qr",
                    "Show QR code",
                    Btn::Ghost,
                    s.quick_pending.is_none(),
                    36.0,
                    |s, tx| quick_discover(s, true, tx),
                ),
                "Show QR code",
                None,
            );
            children.push(row().w_full().child(show));
        }
        return card("devices-card", t, children);
    }

    if !qs.devices.is_empty() {
        children.push(device_list(s, t, &qs.devices));
    } else if !show_qr {
        if engine_on {
            children.push(
                text("No devices found.")
                    .font(sans(13.0, 650.0))
                    .color(t.text),
            );
            children.push(
                text("Make sure Quick Share is on for the phone, then try again.")
                    .font(sans(12.0, 500.0))
                    .color(t.muted)
                    .wrap(),
            );
        } else {
            children.push(
                text("Find Android devices on your local network, or show a QR code.")
                    .font(sans(12.0, 500.0))
                    .color(t.muted)
                    .wrap(),
            );
        }
    }

    let mut actions = row().gap(8.0).flex_wrap().items_center();
    actions = actions.child(with_help(
        button(
            t,
            "quick-find",
            "Find nearby devices",
            Btn::Secondary,
            s.quick_pending.is_none(),
            36.0,
            |s, tx| quick_discover(s, false, tx),
        ),
        "Find nearby devices",
        Some(Key::D),
    ));
    if !show_qr {
        actions = actions.child(with_help(
            button(
                t,
                "quick-show-qr",
                "Show QR code",
                Btn::Ghost,
                s.quick_pending.is_none(),
                36.0,
                |s, tx| quick_discover(s, true, tx),
            ),
            "Show QR code",
            None,
        ));
    }
    children.push(actions);
    card("devices-card", t, children)
}

fn discovering_row(s: &State, t: &Palette) -> El {
    let spinner = el()
        .size(14.0, 14.0)
        .radius(7.0)
        .border(2.0, t.accent)
        .center()
        .a11y_hidden()
        .child(el().size(4.0, 4.0).radius(2.0).fill(t.accent_soft));
    let stop = with_help(
        button(
            t,
            "quick-stop",
            "Stop",
            Btn::Ghost,
            s.quick_pending.is_none(),
            30.0,
            quick_stop,
        ),
        "Stop looking for devices",
        None,
    );
    row()
        .w_full()
        .items_center()
        .gap(9.0)
        .child(spinner)
        .child(
            text("Looking for nearby devices…")
                .font(sans(12.5, 600.0))
                .color(t.accent_dark)
                .grow(1.0),
        )
        .child(stop)
}

fn device_list(s: &State, t: &Palette, devices: &[DeviceView]) -> El {
    let mut list = col()
        .key("device-list")
        .w_full()
        .role("radiogroup")
        .label("Nearby devices")
        .gap(6.0)
        .focus_group();
    for device in devices {
        let selected = s.send_selected.as_deref() == Some(device.id.as_str());
        let id = device.id.clone();
        let radio = el()
            .size(20.0, 20.0)
            .radius(10.0)
            .fill(if selected { t.accent } else { t.card })
            .border(1.0, if selected { t.accent } else { t.card_border })
            .center()
            .a11y_hidden()
            .children(selected.then(|| el().size(8.0, 8.0).radius(4.0).fill(t.text)));
        list = list.child(
            row()
                .key(format!("device-{}", device.id))
                .role("radio")
                .label(device.name.clone())
                .checked(selected)
                .w_full()
                .h(46.0)
                .px(12.0)
                .gap(10.0)
                .radius(12.0)
                .items_center()
                .fill(if selected { t.accent_soft } else { t.row_bg })
                .border(
                    if selected { 1.5 } else { 1.0 },
                    if selected { t.accent } else { t.card_border },
                )
                .motion(motion::SNAPPY)
                .focusable(true)
                .press_on_return()
                .focus_ring(2.0, 2.0, t.text)
                .cursor(Cursor::Pointer)
                .hover(t.hover)
                .on_press(move |s: &mut State| {
                    s.send_selected = Some(id.clone());
                })
                .child(radio)
                .child(
                    text(device.name.clone())
                        .font(sans(12.5, 650.0))
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(kind_chip(device.kind, t)),
        );
    }
    list
}

fn qr_panel(s: &State, t: &Palette) -> El {
    let new_qr = with_help(
        button(
            t,
            "quick-new-qr",
            "New QR code",
            Btn::Secondary,
            s.quick_pending.is_none(),
            32.0,
            |s, tx| quick_discover(s, true, tx),
        ),
        "New QR code",
        None,
    );
    row()
        .key("qr-panel")
        .w_full()
        .padding(12.0)
        .gap(14.0)
        .items_center()
        .radius(14.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(qr_thumb(s, t, 122.0))
        .child(
            col()
                .gap(6.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text("Scan to connect your phone")
                        .font(sans(13.0, 700.0))
                        .color(t.text),
                )
                .child(
                    text("Use the Android camera or Quick Share scanner.")
                        .font(sans(11.5, 500.0))
                        .color(t.muted)
                        .wrap(),
                )
                .child(new_qr),
        )
}

fn qr_thumb(s: &State, t: &Palette, size: f32) -> El {
    let base = el()
        .key("quick-qr")
        .size(size, size)
        .radius(14.0)
        .fill(Color::WHITE)
        .border(1.0, t.card_border)
        .padding(8.0)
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
            base.child(
                text("Couldn't render the QR code")
                    .font(sans(10.5, 600.0))
                    .color(t.red)
                    .wrap(),
            )
        } else {
            base.child(text("Rendering QR…").font(sans(10.5, 500.0)).color(t.muted))
        }
    } else if s.quick_qr_settled {
        base.child(
            text("Couldn't render the QR code")
                .font(sans(10.5, 600.0))
                .color(t.red)
                .wrap(),
        )
    } else {
        base.child(text("Rendering QR…").font(sans(10.5, 500.0)).color(t.muted))
    }
}

fn action_bar(s: &State, t: &Palette) -> El {
    let n = s.send_files.len();
    let total = s.send_total_bytes();
    let quick_on = match &s.sharing {
        Some(info) => info.quick_ready,
        None => s.quick_share_enabled(),
    };
    let listed = s
        .send_selected
        .as_ref()
        .is_some_and(|id| s.quick_state.devices.iter().any(|d| &d.id == id));
    let can_send = !s.send_files.is_empty()
        && listed
        && quick_on
        && !s.transfer_active()
        && !matches!(
            s.quick_pending,
            Some(QuickPending::Send | QuickPending::Cancel)
        );
    let send_label = if n == 1 {
        format!("Send 1 file ({})", fmt_size(total))
    } else {
        format!("Send {} files ({})", n, fmt_size(total))
    };
    let send = button(
        t,
        "quick-send",
        &send_label,
        Btn::Primary,
        can_send,
        40.0,
        quick_send,
    );
    let send = if can_send {
        let device = s
            .selected_device_name()
            .or_else(|| s.send_selected.clone())
            .unwrap_or_default();
        with_help(send, format!("Send to {device}"), Some(Key::Enter))
    } else {
        with_help(send, "Choose a device to send", None)
    };
    row()
        .key("send-action-bar")
        .w_full()
        .padding(12.0)
        .px(16.0)
        .gap(12.0)
        .radius(16.0)
        .items_center()
        .justify_between()
        .fill(t.card)
        .border(1.0, t.card_border)
        .drop_shadow(0.0, 6.0, 18.0, t.shadow)
        .child(
            text(file_summary(n, total))
                .font(sans(13.0, 600.0))
                .color(t.muted),
        )
        .child(send)
}

fn transfer_card(s: &State, tr: &TransferView, t: &Palette) -> El {
    let finished = tr.done
        || matches!(
            tr.state,
            "finished" | "rejected" | "cancelled" | "disconnected" | "failed"
        );
    let succeeded = tr.state == "finished" || (finished && tr.ok);
    let active = matches!(
        tr.state,
        "connecting" | "waiting" | "sending" | "cancelling"
    );

    let (chip_label, chip_fg, chip_bg, chip_dot) = match tr.state {
        "finished" => ("Sent", t.green_dark, t.green_soft, Some(t.green)),
        "connecting" => ("Connecting", t.accent_dark, t.accent_soft, Some(t.accent)),
        "sending" => ("Sending", t.accent_dark, t.accent_soft, Some(t.accent)),
        "waiting" => ("Waiting for PIN", t.amber, t.amber_soft, Some(t.amber)),
        "cancelling" => ("Cancelling", t.amber, t.amber_soft, Some(t.amber)),
        "cancelled" => ("Cancelled", t.muted, t.row_bg, Some(t.muted.alpha(0.55))),
        "rejected" | "disconnected" | "failed" => ("Not sent", t.red, t.red_soft, Some(t.red)),
        _ => {
            if tr.done && tr.ok {
                ("Sent", t.green_dark, t.green_soft, Some(t.green))
            } else if tr.done {
                ("Not sent", t.red, t.red_soft, Some(t.red))
            } else {
                ("Sending", t.accent_dark, t.accent_soft, Some(t.accent))
            }
        }
    };

    let state_line = match tr.state {
        "connecting" => Some("Connecting…"),
        "waiting" => Some("Waiting for confirmation…"),
        "sending" => Some("Sending…"),
        "cancelling" => Some("Cancelling…"),
        _ => None,
    };

    let mut name_col = col().gap(2.0).grow(1.0).min_w(0.0).child(
        text(tr.device_name.clone())
            .font(sans(14.5, 750.0))
            .color(t.text)
            .truncate(),
    );
    if let Some(line) = state_line {
        name_col = name_col.child(
            text(line)
                .font(sans(12.0, 550.0))
                .color(t.accent_dark)
                .wrap(),
        );
    }

    let mut children = vec![row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            el().size(34.0, 34.0)
                .radius(10.0)
                .fill(if succeeded {
                    t.green_soft
                } else {
                    t.accent_soft
                })
                .center()
                .a11y_hidden()
                .child(text("↗").font(sans(16.0, 750.0)).color(if succeeded {
                    t.green_dark
                } else {
                    t.accent_dark
                })),
        )
        .child(name_col)
        .child(chip(chip_label, chip_fg, chip_bg, chip_dot))];

    if tr.state == "waiting" && !tr.done {
        if let Some(pin) = &tr.pin {
            children.push(
                col()
                    .key("pin-block")
                    .w_full()
                    .padding(12.0)
                    .gap(5.0)
                    .radius(12.0)
                    .fill(t.amber_soft)
                    .role("status")
                    .label(format!("PIN {pin}"))
                    .child(
                        row()
                            .gap(10.0)
                            .items_center()
                            .child(text("PIN").font(mono(10.5, 700.0)).color(t.amber))
                            .child(text(pin.clone()).font(mono(24.0, 800.0)).color(t.text)),
                    )
                    .child(
                        text("Confirm this matches the PIN on your phone.")
                            .font(sans(11.5, 500.0))
                            .color(t.amber)
                            .wrap(),
                    ),
            );
        }
    }

    if tr.total_bytes > 0 {
        let sent = tr.sent_bytes.min(tr.total_bytes);
        let frac = (sent as f32 / tr.total_bytes as f32).clamp(0.0, 1.0);
        let pct = (frac * 100.0).round() as u32;
        let bar_fg = if succeeded {
            t.green
        } else if finished {
            t.muted
        } else {
            t.accent
        };
        let track = el()
            .key("transfer-track")
            .w_full()
            .h(8.0)
            .radius(4.0)
            .fill(t.track)
            .clip_rounded(4.0)
            .role("progressbar")
            .label("Transfer progress")
            .range_value(sent as f64, 0.0, tr.total_bytes as f64)
            .child(
                el().key("transfer-bar")
                    .h(8.0)
                    .radius(4.0)
                    .w_frac(frac)
                    .fill(bar_fg),
            );
        let mut progress = col().w_full().gap(5.0).child(track);
        if matches!(tr.state, "sending" | "cancelling") || succeeded {
            progress = progress.child(
                text(format!(
                    "{} of {} · {pct}%",
                    fmt_size(sent),
                    fmt_size(tr.total_bytes)
                ))
                .font(mono(11.0, 500.0))
                .color(t.muted),
            );
        }
        if matches!(tr.state, "sending" | "cancelling") {
            let stat = s.stats_snapshot.active.iter().find(|a| a.id == tr.id);
            let speed = stat
                .map(|a| a.speed_bps)
                .unwrap_or(s.stats_snapshot.current_bps);
            let eta = stat
                .and_then(|a| a.eta_secs)
                .map(fmt_eta)
                .unwrap_or_else(|| "—".to_string());
            progress = progress.child(
                text(format!("{} · ETA {eta}", fmt_rate(speed)))
                    .font(mono(11.0, 500.0))
                    .color(t.muted),
            );
        }
        children.push(progress);
    }

    if !tr.files.is_empty() {
        let mut files = col().gap(4.0);
        for file in &tr.files {
            files = files.child(
                row()
                    .w_full()
                    .justify_between()
                    .gap(8.0)
                    .child(
                        text(file.name.clone())
                            .font(sans(11.5, 550.0))
                            .color(t.text)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(fmt_size(file.size))
                            .font(mono(10.5, 500.0))
                            .color(t.muted),
                    ),
            );
        }
        children.push(
            col()
                .w_full()
                .max_h(120.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(files),
        );
    }

    if finished {
        let count = tr.files.len();
        let message = match tr.state {
            "finished" => format!(
                "Sent {} to {}.",
                plural(count, "file", "files"),
                tr.device_name
            ),
            "rejected" => "The phone declined the transfer.".to_string(),
            "cancelled" => "Transfer cancelled.".to_string(),
            "disconnected" => "The connection closed before the transfer finished.".to_string(),
            "failed" => tr
                .error
                .clone()
                .filter(|e| !e.trim().is_empty())
                .unwrap_or_else(|| "The transfer failed.".to_string()),
            _ if tr.done && tr.ok => format!(
                "Sent {} to {}.",
                plural(count, "file", "files"),
                tr.device_name
            ),
            _ => tr
                .error
                .clone()
                .filter(|e| !e.trim().is_empty())
                .unwrap_or_else(|| "The transfer failed.".to_string()),
        };
        let callout_el = if tr.state == "finished" || (tr.done && tr.ok) {
            callout(message, t.green_dark, t.green_soft, "status", t)
        } else if tr.state == "cancelled" {
            callout(message, t.muted, t.row_bg, "status", t)
        } else {
            callout(message, t.red, t.red_soft, "alert", t)
        };
        children.push(callout_el);

        if succeeded {
            children.push(row().w_full().justify_end().child(button(
                t,
                "quick-send-more",
                "Send more",
                Btn::Primary,
                s.quick_pending.is_none(),
                36.0,
                send_more,
            )));
        } else {
            children.push(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .items_center()
                    .child(button(
                        t,
                        "quick-done",
                        "Done",
                        Btn::Secondary,
                        true,
                        36.0,
                        send_more,
                    ))
                    .child(button(
                        t,
                        "quick-retry",
                        "Try again",
                        Btn::Primary,
                        s.quick_pending.is_none(),
                        36.0,
                        retry_send,
                    )),
            );
        }
    } else {
        let cancelling = tr.state == "cancelling" || s.quick_pending == Some(QuickPending::Cancel);
        let cancel = with_help(
            button(
                t,
                "quick-cancel",
                if cancelling {
                    "Cancelling…"
                } else {
                    "Cancel"
                },
                Btn::Danger,
                !cancelling && active,
                36.0,
                quick_cancel,
            ),
            "Cancel transfer",
            None,
        );
        children.push(row().w_full().justify_end().child(cancel));
    }

    card("transfer-card", t, children)
}
