use std::path::PathBuf;

use super::*;
use crate::{
    add_current_network, choose_folder, close_settings, dismiss_onboarding, onboarding_back,
    onboarding_next, open_login_settings, open_notification_settings, remove_trusted_network,
    select_settings_section, select_theme, select_theme_mode, set_control_tile, set_share_menu,
    set_start_at_login, settings::display_path, theme, toggle_quick_share, use_custom_theme_file,
    SettingsSection,
};

use crate::platform::ShareMenu;

fn scrim(t: &Palette) -> El {
    el().key("overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(t.scrim())
}

fn mode_segment(key: &str, mode: theme::ThemeMode, t: &Palette, selected: bool) -> El {
    let id = mode.id().to_string();
    el().key(key)
        .role("radio")
        .label(format!("{} appearance", mode.label()))
        .description(mode.tooltip())
        .a11y_selected(selected)
        .grow(1.0)
        .min_w(0.0)
        .h(38.0)
        .radius(10.0)
        .center()
        .fill(if selected { t.accent_soft } else { t.row_bg })
        .border(
            if selected { 2.0 } else { 1.0 },
            if selected { t.accent } else { t.card_border },
        )
        .hover(t.hover)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 2.0, t.text)
        .cursor(Cursor::Pointer)
        .help(mode.tooltip())
        .on_press(move |s: &mut State| select_theme_mode(s, &id))
        .child(
            text(mode.label())
                .font(sans(12.5, if selected { 750.0 } else { 600.0 }))
                .color(t.text),
        )
}

fn theme_tile(
    label: &str,
    subtitle: &str,
    preview: &Palette,
    t: &Palette,
    selected: bool,
    theme_id: &str,
    hint: Option<String>,
) -> El {
    let swatch = |color: Color, radius: f32, border: Color| {
        let mut s = el().size(11.0, 11.0).radius(radius).fill(color);
        if border != Color::TRANSPARENT {
            s = s.border(1.0, border);
        }
        s.a11y_hidden()
    };
    let swatches = row()
        .gap(4.0)
        .items_center()
        .child(swatch(preview.bg, 3.0, preview.card_border))
        .child(swatch(preview.card, 3.0, preview.card_border))
        .child(swatch(preview.accent, 5.5, Color::TRANSPARENT))
        .child(swatch(preview.text, 5.5, Color::TRANSPARENT));
    let id = theme_id.to_string();
    let mut tile = col()
        .key(format!("theme-{theme_id}"))
        .role("radio")
        .label(format!("{label} theme"))
        .description(subtitle)
        .a11y_selected(selected)
        .grow(1.0)
        .min_w(0.0)
        .padding(9.0)
        .px(10.0)
        .gap(5.0)
        .radius(12.0)
        .fill(if selected { t.card } else { t.row_bg })
        .border(
            if selected { 2.0 } else { 1.0 },
            if selected { t.accent } else { t.card_border },
        )
        .hover(t.hover)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 2.0, t.text)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State| select_theme(s, &id))
        .child(swatches)
        .child(text(label).font(sans(12.5, 700.0)).color(t.text).truncate())
        .child(
            text(subtitle)
                .font(sans(10.5, 500.0))
                .color(t.muted)
                .truncate(),
        );
    if let Some(hint) = hint {
        tile = tile.help(hint);
    }
    tile
}

fn appearance_section(s: &State, t: &Palette) -> El {
    let selected_builtin = |id: &str| s.theme.trim().eq_ignore_ascii_case(id);
    let custom_selected = !theme::BUILTIN_IDS.iter().any(|id| selected_builtin(id));
    let current_mode = theme::ThemeMode::from_setting(&s.theme_mode);
    let effective_dark = t.dark;

    let mut modes = row()
        .key("theme-mode-picker")
        .role("radiogroup")
        .label("Theme mode")
        .w_full()
        .gap(8.0)
        .items_center();
    for mode in [
        theme::ThemeMode::Light,
        theme::ThemeMode::Dark,
        theme::ThemeMode::Auto,
    ] {
        modes = modes.child(mode_segment(
            &format!("theme-mode-{}", mode.id()),
            mode,
            t,
            current_mode == mode,
        ));
    }

    let mut tiles = row()
        .key("theme-picker")
        .role("radiogroup")
        .label("Theme")
        .w_full()
        .gap(8.0)
        .items_start();
    for id in theme::BUILTIN_IDS {
        let Some(preview) = theme::builtin_variant(id, effective_dark) else {
            continue;
        };
        let label = theme::builtin_label(id).unwrap_or(id);
        let summary = theme::builtin_summary(id).unwrap_or("");
        tiles = tiles.child(theme_tile(
            label,
            summary,
            &preview,
            t,
            selected_builtin(id),
            id,
            None,
        ));
    }

    let custom_path = theme::custom_theme_path();
    let custom_path_label = custom_path
        .as_deref()
        .map(display_path)
        .unwrap_or_else(|| "theme.json".to_string());
    let custom_exists = custom_path.as_deref().is_some_and(|p| p.is_file());
    let custom_button_label = if custom_exists {
        "Reload theme.json"
    } else {
        "Create theme.json"
    };
    let custom_tooltip = format!(
        "Custom theme file: {custom_path_label}. Click Create to write a starter JSON, or edit the file and click Reload. JSON keys: name, base (cream or ocean), and optional light/dark sections, each with colors overriding any palette key (bg, card, card_border, ink, text, muted, accent, accent_hover, accent_dark, accent_soft, green, green_dark, green_soft, red, red_soft, amber, amber_soft, blue, blue_soft, code_bg, row_bg, hover, press, track, shadow)."
    );
    let fallback_preview =
        theme::builtin_variant(theme::DEFAULT_THEME, effective_dark).unwrap_or(*t);
    let custom_preview = if custom_selected {
        *t
    } else {
        fallback_preview
    };
    tiles = tiles.child(theme_tile(
        "Custom",
        "theme.json",
        &custom_preview,
        t,
        custom_selected,
        theme::CUSTOM_THEME,
        Some(custom_tooltip.clone()),
    ));

    let active_name = theme::BUILTIN_IDS
        .iter()
        .find(|id| selected_builtin(id))
        .and_then(|id| theme::builtin_variant_name(id, effective_dark))
        .map(str::to_owned)
        .unwrap_or_else(|| s.theme_name.clone());
    let appearance = if effective_dark { "Dark" } else { "Light" };

    let mut section = col()
        .key("appearance")
        .w_full()
        .gap(14.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(field_label("Mode", t))
                .child(modes),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(field_label("Theme", t))
                .child(tiles),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    col().grow(1.0).min_w(0.0).gap(1.0).child(
                        text(format!("Active: {active_name} · {appearance}"))
                            .font(sans(11.5, 650.0))
                            .color(t.text)
                            .truncate(),
                    ),
                )
                .child(with_help(
                    button(
                        t,
                        "theme-custom-file",
                        custom_button_label,
                        Btn::Secondary,
                        true,
                        30.0,
                        |s: &mut State, _tx: &mut Tx| use_custom_theme_file(s),
                    ),
                    custom_tooltip,
                    None,
                )),
        );
    if let Some(err) = &s.theme_error {
        section =
            section.child(callout(err.clone(), t.red, t.red_soft, "alert", t).key("theme-error"));
    }
    section
}

fn settings_tab(key: &str, label: &str, section: SettingsSection, active: bool, t: &Palette) -> El {
    el().key(key)
        .role("tab")
        .label(label)
        .a11y_selected(active)
        .h(34.0)
        .px(12.0)
        .radius(9.0)
        .center()
        .fill(if active {
            t.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .hover(t.hover)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 2.0, t.text)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State| select_settings_section(s, section))
        .child(
            text(label)
                .font(sans(12.5, if active { 750.0 } else { 600.0 }))
                .color(if active { t.accent_dark } else { t.muted }),
        )
}

pub(super) fn settings_overlay(s: &State, t: &Palette, win_h: f32) -> El {
    let max_h = (win_h - 64.0).max(360.0);
    let body_max = (max_h - 226.0).max(200.0);

    let close = with_help(
        icon_button("close-settings", "Close settings", t, close_settings)
            .child(text("×").font(sans(18.0, 600.0)).color(t.muted)),
        "Close settings",
        Some(Key::Esc),
    );
    let head = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(text("Settings").font(sans(20.0, 800.0)).color(t.text))
        .child(el().grow(1.0))
        .child(close);

    let tabs = row()
        .key("settings-tabs")
        .role("tablist")
        .label("Settings sections")
        .w_full()
        .gap(4.0)
        .items_center()
        .child(settings_tab(
            "settings-tab-appearance",
            "Appearance",
            SettingsSection::Appearance,
            s.settings_section == SettingsSection::Appearance,
            t,
        ))
        .child(settings_tab(
            "settings-tab-share",
            "Share link",
            SettingsSection::ShareLink,
            s.settings_section == SettingsSection::ShareLink,
            t,
        ))
        .child(settings_tab(
            "settings-tab-quick",
            "Quick Share",
            SettingsSection::QuickShare,
            s.settings_section == SettingsSection::QuickShare,
            t,
        ))
        .child(settings_tab(
            "settings-tab-background",
            "Background",
            SettingsSection::Background,
            s.settings_section == SettingsSection::Background,
            t,
        ))
        .child(settings_tab(
            "settings-tab-advanced",
            "Advanced",
            SettingsSection::Advanced,
            s.settings_section == SettingsSection::Advanced,
            t,
        ));

    let folder_name = folder_name_of(&s.folder);
    let folder_path = if s.folder.trim().is_empty() {
        "Choose a folder to share".to_string()
    } else {
        display_path(&PathBuf::from(&s.folder))
    };
    let folder_row = row()
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .radius(12.0)
        .items_center()
        .fill(t.row_bg)
        .child(dir_badge(t))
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
                    text(folder_path)
                        .font(mono(11.0, 500.0))
                        .color(t.muted)
                        .truncate_middle(),
                ),
        )
        .child(with_help(
            button(
                t,
                "choose-folder",
                "Choose folder…",
                Btn::Secondary,
                true,
                34.0,
                choose_folder,
            ),
            "Choose a folder to share",
            None,
        ));

    let port_input = with_help(
        input_box(&s.port_input, "port", "Port", "Auto", t).on_edit(|s: &mut State| {
            s.dirty = true;
            &mut s.port_input
        }),
        "Leave blank for a random free port",
        None,
    );
    let limit_input = with_help(
        input_box(
            &s.limit_input,
            "max-upload",
            "Upload limit per file",
            "Unlimited",
            t,
        )
        .on_edit(|s: &mut State| {
            s.dirty = true;
            &mut s.limit_input
        }),
        "Per-file limit, e.g. 500MB or 4GiB. Leave blank for unlimited.",
        None,
    );
    let device_input = with_help(
        input_box(
            &s.device_input,
            "device-name",
            "Device name",
            "lanslice (your-hostname)",
            t,
        )
        .on_edit(|s: &mut State| {
            s.dirty = true;
            &mut s.device_input
        }),
        "Name shown to nearby Android devices",
        None,
    );

    let quick_subtitle = if s.read_only {
        "Off while Read-only is on."
    } else {
        "Receive from and send to nearby Android devices."
    };

    let share_section = col()
        .key("share-link-section")
        .w_full()
        .gap(10.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(field_label("Received files folder", t))
                .child(folder_row),
        )
        .child(
            text("Quick Share receives and browser uploads are saved here. The default folder is created at startup; change it anytime.")
                .font(sans(11.5, 500.0))
                .color(t.muted)
                .wrap(),
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(toggle_row(
                    "toggle-hidden",
                    "Include hidden files",
                    "Share dotfiles and hidden folders.",
                    s.include_hidden,
                    true,
                    t,
                    |s| {
                        s.include_hidden = !s.include_hidden;
                        s.dirty = true;
                        s.refresh_folder();
                    },
                ))
                .child(toggle_row(
                    "toggle-read-only",
                    "Read-only",
                    "Turn off browser uploads and Quick Share.",
                    s.read_only,
                    true,
                    t,
                    |s| {
                        s.read_only = !s.read_only;
                        s.dirty = true;
                    },
                )),
        );

    let advanced_section = col()
        .key("advanced-section")
        .w_full()
        .gap(10.0)
        .child(
            text("Browser and QR share link server settings. Leave fields blank for defaults.")
                .font(sans(11.5, 500.0))
                .color(t.muted)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(
                    col()
                        .w(110.0)
                        .gap(6.0)
                        .child(field_label("Port", t))
                        .child(port_input),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .child(field_label("Upload limit per file", t))
                        .child(limit_input),
                ),
        )
        .child(
            text("Blank port picks a free port; blank limit means unlimited.")
                .font(sans(11.5, 500.0))
                .color(t.muted)
                .wrap(),
        );

    let current_networks = lanslice::net::current_subnet_cidrs();
    let current_network = current_networks.first().cloned();
    let current_is_trusted = current_network.as_ref().is_some_and(|cur| {
        s.trusted_networks.iter().any(|saved| {
            lanslice::net::normalize_ipv4_cidr(saved).ok().as_deref()
                == lanslice::net::normalize_ipv4_cidr(cur).ok().as_deref()
        })
    });

    let mut trusted_list = col().key("trusted-network-list").w_full().gap(6.0);
    if s.trusted_networks.is_empty() {
        trusted_list = trusted_list.child(
            text("No trusted networks. Every incoming transfer asks for approval.")
                .font(sans(11.5, 500.0))
                .color(t.muted)
                .wrap(),
        );
    } else {
        for (idx, network) in s.trusted_networks.iter().enumerate() {
            let key = format!("trusted-remove-{idx}");
            trusted_list = trusted_list.child(
                row()
                    .key(format!("trusted-network-{idx}"))
                    .w_full()
                    .padding(8.0)
                    .px(10.0)
                    .gap(8.0)
                    .radius(10.0)
                    .items_center()
                    .fill(t.row_bg)
                    .child(el().size(7.0, 7.0).radius(3.5).fill(t.green).a11y_hidden())
                    .child(
                        text(network.clone())
                            .font(mono(11.5, 600.0))
                            .color(t.text)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(with_help(
                        button(
                            t,
                            &key,
                            "Remove",
                            Btn::Ghost,
                            true,
                            28.0,
                            move |s: &mut State, _tx: &mut Tx| remove_trusted_network(s, idx),
                        ),
                        "Stop auto-accepting transfers on this network",
                        None,
                    )),
            );
        }
    }

    let add_current = with_help(
        button(
            t,
            "trusted-add-current",
            "Add current network",
            Btn::Secondary,
            current_network.is_some() && !current_is_trusted,
            32.0,
            |s: &mut State, _tx: &mut Tx| add_current_network(s),
        ),
        "Auto-accept incoming Quick Share files while connected to this network",
        None,
    );
    let current_label = match (&current_network, current_is_trusted) {
        (Some(net), true) => format!("Current network: {net} (trusted)"),
        (Some(net), false) => format!("Current network: {net}"),
        (None, _) => "No Wi-Fi/Ethernet network detected.".to_string(),
    };
    let trusted_section = col()
        .key("trusted-networks")
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .radius(12.0)
        .fill(t.row_bg)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(10.0)
                .child(
                    col()
                        .gap(1.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text("Trusted networks").font(sans(12.5, 650.0)).color(t.text))
                        .child(
                            text("Auto-accept incoming files only while connected to a trusted network.")
                                .font(sans(11.0, 500.0))
                                .color(t.muted)
                                .wrap(),
                        ),
                )
                .child(add_current),
        )
        .child(
            text(current_label)
                .font(mono(10.5, 500.0))
                .color(t.muted)
                .truncate(),
        )
        .child(trusted_list);

    let quick_section = col()
        .key("quick-share-section")
        .w_full()
        .gap(10.0)
        .child(toggle_row(
            "toggle-quick-share",
            "Quick Share",
            quick_subtitle,
            s.quick_share && !s.read_only,
            !s.read_only,
            t,
            toggle_quick_share,
        ))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(field_label("Device name", t))
                .child(device_input),
        )
        .child(trusted_section)
        .child(
            text("Quick Share receive stays on while Lanslice is running, including in the menu bar after you close the window. Incoming files are saved to the received-files folder above; untrusted senders wait for your approval.")
                .font(sans(11.5, 500.0))
                .color(t.muted)
                .wrap(),
        );

    use rune::login_item::LoginItemStatus;
    use rune_notify::Permission;

    let login_status = s.login_item;
    let login_on = matches!(
        login_status,
        Some(LoginItemStatus::Enabled | LoginItemStatus::RequiresApproval)
    );
    let login_enabled = !s.login_item_busy
        && login_status.is_some_and(|status| status != LoginItemStatus::Unsupported);

    let mut background_section = col()
        .key("background-section")
        .w_full()
        .gap(10.0)
        .child(toggle_row(
            "toggle-run-in-background",
            "Keep running when closed",
            "Closing the window leaves Lanslice in the menu bar, still receiving files.",
            s.run_in_background,
            true,
            t,
            |s| {
                s.run_in_background = !s.run_in_background;
                s.dirty = true;
            },
        ))
        .child(toggle_row(
            "toggle-start-at-login",
            "Start at login",
            "Open Lanslice in the menu bar at login, without a window.",
            login_on,
            login_enabled,
            t,
            move |s| set_start_at_login(s, !login_on),
        ));

    if login_status == Some(LoginItemStatus::RequiresApproval) {
        background_section = background_section.child(
            row()
                .key("login-approval-note")
                .w_full()
                .gap(8.0)
                .items_center()
                .justify_between()
                .child(
                    text("Allow Lanslice in System Settings → Login Items")
                        .font(sans(11.5, 500.0))
                        .color(t.muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(with_help(
                    button(
                        t,
                        "open-login-settings",
                        "Open Login Items",
                        Btn::Secondary,
                        true,
                        30.0,
                        |s: &mut State, _tx: &mut Tx| open_login_settings(s),
                    ),
                    "Open Login Items in System Settings",
                    None,
                )),
        );
    }
    // macOS also reports `NotFound` for an installed app that never registered.
    let installed = std::env::current_exe().is_ok_and(|exe| exe.starts_with("/Applications"));
    if login_status == Some(LoginItemStatus::NotFound) && !installed {
        background_section = background_section.child(
            text("Move Lanslice to the Applications folder to start at login.")
                .key("login-not-found-hint")
                .font(sans(11.5, 500.0))
                .color(t.muted)
                .wrap(),
        );
    }
    if let Some(err) = &s.login_item_error {
        background_section = background_section.child(
            text(err.clone())
                .key("login-item-error")
                .font(sans(11.5, 550.0))
                .color(t.red)
                .wrap(),
        );
    }

    if s.share_menu != ShareMenu::Unavailable {
        let shown = s.share_menu == ShareMenu::On;
        background_section = background_section.child(toggle_row(
            "toggle-share-menu",
            "Show in the Share menu",
            "Right-click a file in Finder, then Share, to send it with Lanslice.",
            shown,
            !s.share_menu_busy,
            t,
            move |s| set_share_menu(s, !shown),
        ));
    }

    if s.control_tile != ShareMenu::Unavailable {
        let shown = s.control_tile == ShareMenu::On;
        background_section = background_section.child(toggle_row(
            "toggle-control-tile",
            "Offer a Control Center tile",
            "Add it yourself in Control Center: Edit Controls, then search for Lanslice.",
            shown,
            !s.control_tile_busy,
            t,
            move |s| set_control_tile(s, !shown),
        ));
    }

    background_section = background_section.child(toggle_row(
        "toggle-notifications",
        "Notifications",
        "When someone sends you a file.",
        s.notifications,
        true,
        t,
        |s| {
            s.notifications = !s.notifications;
            s.dirty = true;
        },
    ));

    if s.notifications {
        match s.notify_permission {
            Some(Permission::Denied) => {
                background_section = background_section.child(
                    row()
                        .key("notification-denied-note")
                        .w_full()
                        .gap(8.0)
                        .items_center()
                        .justify_between()
                        .child(
                            text("Notifications are turned off for Lanslice in System Settings.")
                                .font(sans(11.5, 500.0))
                                .color(t.muted)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                        .child(with_help(
                            button(
                                t,
                                "open-notification-settings",
                                "Open Notifications",
                                Btn::Secondary,
                                true,
                                30.0,
                                |s: &mut State, _tx: &mut Tx| open_notification_settings(s),
                            ),
                            "Open Notifications in System Settings",
                            None,
                        )),
                );
            }
            Some(Permission::Unavailable) => {
                background_section = background_section.child(
                    text("Notifications need the installed Lanslice app.")
                        .key("notification-unavailable-note")
                        .font(sans(11.5, 500.0))
                        .color(t.muted)
                        .wrap(),
                );
            }
            _ => {}
        }
    }

    if cfg!(target_os = "macos") {
        background_section = background_section.child(toggle_row(
            "toggle-keep-awake",
            "Keep Mac awake while plugged in",
            "Stops idle sleep so nearby devices can find this Mac. The display can still turn off.",
            s.keep_awake,
            true,
            t,
            |s| {
                s.keep_awake = !s.keep_awake;
                s.dirty = true;
            },
        ));
    }

    background_section = background_section.child(
        text("A sleeping Mac, or one with its lid closed, is not visible to other devices.")
            .key("background-footer")
            .font(sans(11.5, 500.0))
            .color(t.muted)
            .wrap(),
    );

    let body_content = match s.settings_section {
        SettingsSection::Appearance => appearance_section(s, t),
        SettingsSection::ShareLink => share_section,
        SettingsSection::QuickShare => quick_section,
        SettingsSection::Background => background_section,
        SettingsSection::Advanced => advanced_section,
    };
    let timing = match s.settings_section {
        SettingsSection::ShareLink if s.sharing.is_some() =>
            Some("Changes to the current link apply the next time you start sharing. Quick Share receive updates when you close Settings."),
        SettingsSection::ShareLink | SettingsSection::QuickShare =>
            Some("Quick Share receive updates when you close Settings."),
        SettingsSection::Advanced if s.sharing.is_some() =>
            Some("Changes apply the next time you start sharing."),
        _ => None,
    };
    let mut body = col()
        .key("settings-body")
        .w_full()
        .max_h(body_max)
        .min_h(0.0)
        .gap(16.0)
        .scroll(ScrollSpec::default());
    if let Some(timing) = timing {
        body = body.child(text(timing).font(sans(12.0, 500.0)).color(t.muted).wrap());
    }
    let body = body.child(body_content);

    let footer = row().w_full().justify_end().items_center().child(button(
        t,
        "settings-done",
        "Done",
        Btn::Primary,
        true,
        38.0,
        |s, _| close_settings(s),
    ));

    let sheet = col()
        .key("sheet")
        .role("dialog")
        .label("Settings")
        .w(600.0)
        .max_h(max_h)
        .padding(24.0)
        .gap(12.0)
        .radius(22.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .drop_shadow(0.0, 18.0, 48.0, t.modal_shadow())
        .modal(true, |s: &mut State| close_settings(s))
        .child(head)
        .child(tabs)
        .child(body)
        .child(footer);

    scrim(t).child(sheet)
}

const ONBOARDING_TITLES: [&str; 4] = [
    "Send files",
    "Share a link",
    "Receive from Android",
    "Track every transfer",
];

const ONBOARDING_BODIES: [&str; 4] = [
    "Drop files anywhere on the Send files tab, or choose them from Finder. Then pick a nearby Android device and send.",
    "Choose the folder for received files and shared links. Anyone on your network can scan the QR code to upload or download.",
    "Quick Share receive stays on while Lanslice is running. Closing the window leaves Lanslice in the menu bar. Incoming transfers ask for approval unless you trust the current network.",
    "Open Activity for live speed, ETA, and transfer history. Press ? anytime to replay this guide.",
];

pub(super) fn onboarding_overlay(s: &State, step: usize, t: &Palette) -> El {
    let step = step.min(3);
    let progress_text = format!("Step {} of 4", step + 1);
    let mut dots = row().gap(6.0).items_center();
    for i in 0..4 {
        let dot = if i < step {
            el().size(8.0, 8.0).radius(4.0).fill(t.text)
        } else if i == step {
            el().size(8.0, 8.0).radius(4.0).fill(t.accent)
        } else {
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(Color::TRANSPARENT)
                .border(1.5, t.muted.alpha(0.45))
        };
        dots = dots.child(dot.a11y_hidden());
    }
    let progress = row()
        .key("onboarding-progress")
        .w_full()
        .items_center()
        .justify_between()
        .label(progress_text.clone())
        .child(
            text(progress_text.clone())
                .font(sans(11.5, 650.0))
                .color(t.muted),
        )
        .child(dots);

    let mut content = col()
        .w_full()
        .gap(10.0)
        .child(
            text(ONBOARDING_TITLES[step])
                .font(sans(22.0, 800.0))
                .color(t.text),
        )
        .child(
            text(ONBOARDING_BODIES[step])
                .font(sans(13.5, 500.0))
                .color(t.muted)
                .wrap(),
        );

    if step == 1 {
        let name = folder_name_of(&s.folder);
        let path = if s.folder.trim().is_empty() {
            "Choose a folder to share".to_string()
        } else {
            display_path(&PathBuf::from(&s.folder))
        };
        content = content.child(
            col()
                .w_full()
                .gap(6.0)
                .pt(4.0)
                .child(field_label("Folder to share", t))
                .child(
                    row()
                        .w_full()
                        .padding(10.0)
                        .gap(10.0)
                        .radius(12.0)
                        .items_center()
                        .fill(t.row_bg)
                        .child(dir_badge(t))
                        .child(
                            col()
                                .gap(1.0)
                                .grow(1.0)
                                .min_w(0.0)
                                .child(text(name).font(sans(12.5, 650.0)).color(t.text).truncate())
                                .child(
                                    text(path)
                                        .font(mono(11.0, 500.0))
                                        .color(t.muted)
                                        .truncate_middle(),
                                ),
                        )
                        .child(with_help(
                            button(
                                t,
                                "onboarding-choose-folder",
                                "Choose folder…",
                                Btn::Secondary,
                                true,
                                34.0,
                                choose_folder,
                            ),
                            "Choose a folder to share",
                            None,
                        )),
                ),
        );
    }

    let mut footer_right = row().gap(8.0).items_center();
    if step > 0 {
        footer_right = footer_right.child(button(
            t,
            "onboarding-back",
            "Back",
            Btn::Secondary,
            true,
            38.0,
            |s, _| onboarding_back(s),
        ));
    }
    let primary_label = if step == 3 {
        if s.onboarding_replay {
            "Done"
        } else {
            "Get started"
        }
    } else {
        "Next"
    };
    footer_right = footer_right.child(button(
        t,
        "onboarding-next",
        primary_label,
        Btn::Primary,
        true,
        38.0,
        |s, _| {
            if s.onboarding.map(|step| step >= 3).unwrap_or(false) {
                dismiss_onboarding(s);
            } else {
                onboarding_next(s);
            }
        },
    ));

    let footer = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(if step < 3 {
            with_help(
                button(
                    t,
                    "onboarding-skip",
                    "Skip",
                    Btn::Ghost,
                    true,
                    38.0,
                    |s, _| dismiss_onboarding(s),
                ),
                "Skip guide",
                Some(Key::Esc),
            )
        } else {
            el().size(0.1, 0.1)
        })
        .child(footer_right);

    let card = col()
        .key("onboarding")
        .role("dialog")
        .label("Quick guide")
        .w(560.0)
        .padding(26.0)
        .gap(18.0)
        .radius(22.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .drop_shadow(0.0, 18.0, 48.0, t.modal_shadow())
        .modal(true, |s: &mut State| dismiss_onboarding(s))
        .child(progress)
        .child(content)
        .child(footer);

    scrim(t).child(card)
}
