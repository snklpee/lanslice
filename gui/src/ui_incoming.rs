use super::*;
use crate::{accept_incoming, reject_incoming};

/// Approval dialog for an inbound Quick Share transfer. It sits above Settings
/// and onboarding so a request is never hidden behind another sheet; the PIN
/// must be checked against the sending phone before accepting.
pub(super) fn incoming_overlay(s: &State, t: &Palette) -> Option<El> {
    let first = s.quick_state.incoming.first()?;
    let extra = s.quick_state.incoming.len().saturating_sub(1);

    let accept_id = first.id.clone();
    let reject_id = first.id.clone();
    let accept = with_help(
        button(
            t,
            "incoming-accept",
            "Accept files",
            Btn::Primary,
            true,
            38.0,
            move |s: &mut State, _tx: &mut Tx| accept_incoming(s, &accept_id),
        ),
        "Save these files to your received-files folder",
        None,
    )
    .autofocus();
    let reject = with_help(
        button(
            t,
            "incoming-reject",
            "Decline",
            Btn::Secondary,
            true,
            38.0,
            move |s: &mut State, _tx: &mut Tx| reject_incoming(s, &reject_id),
        ),
        "Decline this transfer",
        None,
    );

    let count = first.files.len().max(1);
    let title = format!(
        "{} wants to send {}",
        first.from,
        plural(count, "file", "files")
    );
    let mut children = vec![
        text("Incoming Quick Share")
            .font(sans(11.5, 750.0))
            .color(t.accent_dark),
        text(title).font(sans(20.0, 800.0)).color(t.text).wrap(),
    ];

    let summary = format!(
        "{} · {}",
        plural(count, "file", "files"),
        fmt_size(first.total_bytes)
    );
    children.push(text(summary).font(mono(11.5, 550.0)).color(t.muted));

    if !first.files.is_empty() {
        let mut list = col().gap(3.0);
        for name in first.files.iter().take(5) {
            list = list.child(text(name).font(sans(12.0, 550.0)).color(t.text).truncate());
        }
        if first.files.len() > 5 {
            list = list.child(
                text(format!("and {} more", first.files.len() - 5))
                    .font(sans(11.5, 500.0))
                    .color(t.muted),
            );
        }
        children.push(
            col()
                .key("incoming-files")
                .w_full()
                .padding(10.0)
                .px(12.0)
                .gap(3.0)
                .radius(12.0)
                .fill(t.row_bg)
                .child(list),
        );
    }

    if let Some(pin) = &first.pin {
        children.push(
            col()
                .key("incoming-pin")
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
                        .child(text(pin.clone()).font(mono(26.0, 800.0)).color(t.text)),
                )
                .child(
                    text(format!(
                        "Confirm this matches the PIN shown on {}'s phone.",
                        first.from
                    ))
                    .font(sans(11.5, 500.0))
                    .color(t.amber)
                    .wrap(),
                ),
        );
    } else {
        children.push(
            text(format!(
                "Confirm with {} before accepting these files.",
                first.from
            ))
            .font(sans(12.0, 500.0))
            .color(t.muted)
            .wrap(),
        );
    }

    children.push(
        text(format!("Files are saved to {}.", s.active_folder_name()))
            .font(sans(12.0, 500.0))
            .color(t.muted)
            .wrap(),
    );

    if extra > 0 {
        children.push(
            text(format!(
                "{extra} more request{} waiting.",
                if extra == 1 { "" } else { "s" }
            ))
            .font(sans(11.5, 550.0))
            .color(t.muted),
        );
    }

    children.push(
        row()
            .w_full()
            .justify_end()
            .gap(8.0)
            .items_center()
            .child(reject)
            .child(accept),
    );

    let card = col()
        .key("incoming-request")
        .role("dialog")
        .label("Incoming Quick Share transfer")
        .w(520.0)
        .padding(24.0)
        .gap(12.0)
        .radius(22.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .drop_shadow(0.0, 18.0, 48.0, t.modal_shadow())
        .modal(true, |_s: &mut State| {})
        .children(children);

    Some(
        el().key("incoming-overlay")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .center()
            .fill(t.scrim())
            .child(card),
    )
}
