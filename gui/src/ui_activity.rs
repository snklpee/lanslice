use lanslice::stats::{StatsSnapshot, TransferKind};

use super::*;
use crate::reset_stats;

pub(super) fn activity_tab(s: &State, t: &Palette, avail_h: f32) -> El {
    let stats = &s.stats_snapshot;
    let has_activity = stats.total_files > 0
        || stats.total_bytes > 0
        || !stats.active.is_empty()
        || !stats.history.is_empty()
        || stats.current_bps > 0.0
        || stats.peak_bps > 0.0
        || stats.series.iter().any(|&v| v > 0.0);

    let toolbar = toolbar(s, t, has_activity);
    if !has_activity {
        return col()
            .w_full()
            .gap(16.0)
            .child(toolbar)
            .child(empty_card(t, avail_h));
    }

    col()
        .w_full()
        .gap(16.0)
        .child(toolbar)
        .child(live_card(stats, t))
        .child(metric_grid(stats, t))
        .child(direction_card(stats, t))
        .child(speed_card(stats, t))
        .child(history_card(stats, t))
}

fn toolbar(s: &State, t: &Palette, has_activity: bool) -> El {
    let label = if s.reset_confirm {
        "Confirm reset"
    } else {
        "Reset stats"
    };
    let tip = if s.reset_confirm {
        "Click again to clear stats and history"
    } else {
        "Clear session stats and history"
    };
    let reset = with_help(
        button(
            t,
            "reset-stats",
            label,
            Btn::Danger,
            has_activity,
            34.0,
            reset_stats,
        ),
        tip,
        None,
    );
    row()
        .key("activity-toolbar")
        .w_full()
        .items_center()
        .justify_between()
        .child(text("This session").font(sans(12.5, 600.0)).color(t.muted))
        .child(reset)
}

fn empty_card(t: &Palette, avail_h: f32) -> El {
    col()
        .w_full()
        .min_h((avail_h - 110.0).max(240.0))
        .items_center()
        .justify_center()
        .child(
            col()
                .key("activity-empty")
                .w_full()
                .max_w(480.0)
                .padding(32.0)
                .gap(6.0)
                .radius(20.0)
                .fill(t.card)
                .border(1.0, t.card_border)
                .drop_shadow(0.0, 8.0, 24.0, t.shadow)
                .items_center()
                .child(
                    text("No activity yet")
                        .font(sans(18.0, 780.0))
                        .color(t.text),
                )
                .child(
                    text("Send files or start a share link to see live stats here.")
                        .font(sans(12.5, 500.0))
                        .color(t.muted)
                        .wrap(),
                ),
        )
}

fn live_card(stats: &StatsSnapshot, t: &Palette) -> El {
    let active = &stats.active;
    let value = fmt_rate(stats.current_bps);
    let eta_text = if stats.current_bps > 0.0 && !active.is_empty() {
        match stats.overall_eta_secs() {
            Some(secs) => format!("ETA {}", fmt_eta(secs)),
            None => "ETA —".to_string(),
        }
    } else {
        "ETA —".to_string()
    };
    let subtext = match active.first() {
        Some(first) => format!(
            "{} · {} · {}",
            plural(active.len(), "active transfer", "active transfers"),
            direction_label(first.kind),
            first.name
        ),
        None => "No active transfers".to_string(),
    };
    card(
        "live-card",
        t,
        vec![
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(10.0)
                .child(
                    text("Active transfer speed")
                        .font(sans(12.5, 650.0))
                        .color(t.muted),
                )
                .child(text(eta_text).font(mono(11.5, 600.0)).color(t.muted)),
            text(value).font(sans(30.0, 800.0)).color(t.text),
            text(subtext).font(sans(12.5, 500.0)).color(t.muted).wrap(),
        ],
    )
}

fn slug(label: &str) -> String {
    label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

fn metric_card(label: &str, value: String, sub: &str, tip: &str, t: &Palette) -> El {
    col()
        .key(format!("metric-{}", slug(label)))
        .grow(1.0)
        .min_w(0.0)
        .min_h(98.0)
        .padding(16.0)
        .gap(4.0)
        .radius(16.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .drop_shadow(0.0, 6.0, 18.0, t.shadow)
        .help(tip)
        .child(
            text(label)
                .font(sans(11.5, 600.0))
                .color(t.muted)
                .truncate(),
        )
        .child(text(value).font(sans(22.0, 800.0)).color(t.text).truncate())
        .child(text(sub).font(sans(11.5, 500.0)).color(t.muted).truncate())
}

fn metric_grid(stats: &StatsSnapshot, t: &Palette) -> El {
    let active_sub = match stats.active.first() {
        Some(first) => format!("{} · {}", direction_label(first.kind), first.name),
        None => "No active transfers".to_string(),
    };
    let mut cards = vec![
        metric_card(
            "Files",
            stats.total_files.to_string(),
            "completed",
            "Completed files since launch or last reset.",
            t,
        ),
        metric_card(
            "Transferred",
            fmt_size(stats.total_bytes),
            "completed",
            "Total size of completed files since launch or last reset.",
            t,
        ),
        metric_card(
            "Average speed",
            fmt_rate(stats.average_bps),
            "while transferring",
            "Completed bytes divided by active transfer time (when bytes were moving).",
            t,
        ),
        metric_card(
            "Peak observed speed",
            fmt_rate(stats.peak_bps),
            "1 s peak",
            "Highest 1-second throughput observed this session, including active and failed transfers. This is observed throughput, not your link capacity.",
            t,
        ),
    ];
    if stats.total_files >= 10 {
        cards.push(metric_card(
            "Files per second",
            format!("{:.2} files/s", stats.files_per_sec),
            &format!("{} files", stats.total_files),
            "Completed files divided by active transfer time (when bytes were moving). Shown after 10 completed files.",
            t,
        ));
    }
    cards.push(metric_card(
        "Active transfers",
        stats.active.len().to_string(),
        &active_sub,
        "Transfers moving right now, across all directions.",
        t,
    ));

    let mut grid = col().w_full().gap(12.0);
    let mut iter = cards.into_iter();
    loop {
        let chunk: Vec<El> = iter.by_ref().take(3).collect();
        if chunk.is_empty() {
            break;
        }
        let missing = 3 - chunk.len();
        let mut r = row().w_full().gap(12.0);
        for c in chunk {
            r = r.child(c);
        }
        for _ in 0..missing {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }
    grid
}

fn direction_label(kind: TransferKind) -> &'static str {
    match kind {
        TransferKind::BrowserUpload => "Browser upload",
        TransferKind::BrowserDownload => "Browser download",
        TransferKind::QuickSend => "Quick Share send",
        TransferKind::QuickReceive => "Quick Share receive",
    }
}

fn direction_tooltip(kind: TransferKind) -> &'static str {
    match kind {
        TransferKind::BrowserUpload => "Files uploaded from a browser into the shared folder.",
        TransferKind::BrowserDownload => "Files downloaded from the shared folder in a browser.",
        TransferKind::QuickSend => "Files sent from this Mac to an Android device.",
        TransferKind::QuickReceive => {
            "Files received from an Android device while link sharing is active."
        }
    }
}

fn direction_color(kind: TransferKind, t: &Palette) -> Color {
    match kind {
        TransferKind::BrowserUpload => t.green,
        TransferKind::BrowserDownload => t.blue,
        TransferKind::QuickSend => t.accent,
        TransferKind::QuickReceive => t.amber,
    }
}

fn direction_key(kind: TransferKind) -> &'static str {
    match kind {
        TransferKind::BrowserUpload => "upload",
        TransferKind::BrowserDownload => "download",
        TransferKind::QuickSend => "quick-send",
        TransferKind::QuickReceive => "quick-receive",
    }
}

fn direction_card(stats: &StatsSnapshot, t: &Palette) -> El {
    let total: u64 = stats.directions.iter().map(|d| d.bytes).sum();
    let mut rows = col().w_full().gap(12.0);
    for kind in [
        TransferKind::BrowserUpload,
        TransferKind::BrowserDownload,
        TransferKind::QuickSend,
        TransferKind::QuickReceive,
    ] {
        let dir = stats.directions.iter().find(|d| d.kind == kind);
        let files = dir.map(|d| d.files).unwrap_or(0);
        let bytes = dir.map(|d| d.bytes).unwrap_or(0);
        let share = if total > 0 {
            (bytes as f32 / total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let color = direction_color(kind, t);
        let mut track = el()
            .w_full()
            .h(6.0)
            .radius(3.0)
            .fill(t.track)
            .clip_rounded(3.0)
            .a11y_hidden();
        if bytes > 0 {
            track = track.child(el().h(6.0).radius(3.0).w_frac(share).fill(color));
        }
        rows = rows.child(
            col()
                .key(format!("direction-{}", direction_key(kind)))
                .w_full()
                .gap(5.0)
                .help(direction_tooltip(kind))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(el().size(8.0, 8.0).radius(4.0).fill(color).a11y_hidden())
                        .child(
                            text(direction_label(kind))
                                .font(sans(12.5, 600.0))
                                .color(t.text)
                                .grow(1.0),
                        )
                        .child(
                            text(format!(
                                "{} · {}",
                                plural(files as usize, "file", "files"),
                                fmt_size(bytes)
                            ))
                            .font(mono(11.0, 500.0))
                            .color(t.muted),
                        ),
                )
                .child(track),
        );
    }
    card(
        "direction-card",
        t,
        vec![card_head("By direction", None, t), rows],
    )
}

fn speed_card(stats: &StatsSnapshot, t: &Palette) -> El {
    let newest: &[f64] = if stats.series.len() > 60 {
        &stats.series[stats.series.len() - 60..]
    } else {
        &stats.series
    };
    let mut bars: Vec<f64> = vec![0.0; 60 - newest.len()];
    bars.extend_from_slice(newest);
    let series_peak = bars.iter().cloned().fold(0.0_f64, f64::max);
    let peak = stats.peak_bps.max(series_peak);
    let waiting = series_peak <= 0.0 && stats.peak_bps <= 0.0;
    let max_val = series_peak.max(1.0);

    let mut bar_row = row()
        .key("speed-bars")
        .w_full()
        .h(110.0)
        .items_end()
        .gap(2.0)
        .a11y_hidden();
    for v in bars {
        let height = if v > 0.0 {
            ((v / max_val) * 104.0).max(2.0) as f32
        } else {
            2.0
        };
        bar_row = bar_row.child(
            el().grow(1.0)
                .min_w(1.0)
                .h(height)
                .radius(2.0)
                .fill(if v > 0.0 { t.accent } else { t.track }),
        );
    }

    let label = format!(
        "Combined transfer speed over the last 60 seconds, peak {}",
        fmt_rate(peak)
    );
    let plot = col()
        .key("speed-chart")
        .w_full()
        .gap(6.0)
        .role("img")
        .label(label)
        .help("Combined bytes per second across all directions. Each bar is one second.")
        .child(
            text(fmt_rate(peak))
                .font(mono(11.0, 650.0))
                .color(t.muted)
                .a11y_hidden(),
        )
        .child(bar_row);
    let caption = if waiting {
        "Last 60 seconds · waiting for activity".to_string()
    } else {
        format!("Last 60 seconds · combined speed · peak {}", fmt_rate(peak))
    };
    card(
        "speed-card",
        t,
        vec![
            card_head("Speed", None, t),
            plot,
            text(caption).font(sans(11.5, 500.0)).color(t.muted),
        ],
    )
}

fn history_card(stats: &StatsSnapshot, t: &Palette) -> El {
    let mut body = col().w_full().gap(6.0);
    if stats.history.is_empty() {
        body = body.child(
            col()
                .w_full()
                .padding(22.0)
                .gap(4.0)
                .radius(14.0)
                .fill(t.row_bg)
                .items_center()
                .child(
                    text("No transfers yet.")
                        .font(sans(13.0, 650.0))
                        .color(t.text),
                )
                .child(
                    text("Completed and failed transfers will show up here.")
                        .font(sans(11.5, 500.0))
                        .color(t.muted)
                        .wrap(),
                ),
        );
    } else {
        let mut list = col().gap(6.0);
        for (idx, entry) in stats.history.iter().enumerate() {
            let (chip_label, fg, bg) = if entry.cancelled {
                ("Cancelled", t.muted, t.row_bg)
            } else if !entry.ok {
                ("Failed", t.red, t.red_soft)
            } else {
                match entry.kind {
                    TransferKind::BrowserUpload => ("Uploaded", t.green_dark, t.green_soft),
                    TransferKind::BrowserDownload => ("Downloaded", t.green_dark, t.green_soft),
                    TransferKind::QuickSend => ("Sent", t.green_dark, t.green_soft),
                    TransferKind::QuickReceive => ("Received", t.green_dark, t.green_soft),
                }
            };
            let main_line = format!("{} · {}", direction_label(entry.kind), entry.name);
            let sub_line = format!(
                "{} · {} · {}",
                plural(entry.files as usize, "file", "files"),
                fmt_size(entry.bytes),
                fmt_duration(entry.duration_secs)
            );
            list = list.child(
                row()
                    .key(format!("history-{idx}-{}", entry.id))
                    .w_full()
                    .padding(10.0)
                    .gap(10.0)
                    .radius(12.0)
                    .items_center()
                    .fill(t.row_bg)
                    .child(
                        col()
                            .gap(2.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .child(
                                text(main_line)
                                    .font(sans(12.5, 650.0))
                                    .color(t.text)
                                    .truncate(),
                            )
                            .child(text(sub_line).font(mono(11.0, 500.0)).color(t.muted)),
                    )
                    .child(
                        row()
                            .gap(8.0)
                            .items_center()
                            .child(chip(chip_label, fg, bg, None))
                            .child(
                                text(local_hhmm(entry.finished_unix_ms))
                                    .font(mono(11.0, 500.0))
                                    .color(t.muted),
                            ),
                    ),
            );
        }
        body = body.child(list);
    }
    card("history-card", t, vec![card_head("History", None, t), body])
}

/// Format a Unix timestamp as local `HH:MM` (UTC fallback when localtime is unavailable).
fn local_hhmm(unix_ms: u64) -> String {
    if unix_ms == 0 {
        return "--:--".to_string();
    }
    #[cfg(unix)]
    {
        let secs = (unix_ms / 1000) as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
        if ok {
            return format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
        }
    }
    let secs = (unix_ms / 1000) % 86_400;
    format!("{:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

#[cfg(test)]
mod tests {
    use super::local_hhmm;

    #[test]
    fn hhmm_handles_zero_timestamp() {
        assert_eq!(local_hhmm(0), "--:--");
        assert_eq!(local_hhmm(1_797_430_000_000).len(), 5);
    }
}
