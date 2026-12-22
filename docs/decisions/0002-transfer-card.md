# 0002 — Transfer card (desktop)

Status: accepted (2026-12-22). Product contract:
[SPEC.md — Transfer card (desktop)](../../SPEC.md#transfer-card-desktop).

## Context

Incoming Quick Share approvals and progress need to be visible and actionable
without opening the window. On macOS, system notifications put secondary actions
behind an **Options** menu and have no progress bar, so sender/PIN details are
hidden and an Accept button is not always visible. The card should also never
weaken the approval rule or surprise the user with an accidental accept.

## Decisions

- **Own overlay card.** Lanslice draws its own card in the top-right corner,
  below the menu bar, on the display under the pointer. It never takes keyboard
  focus and follows the `notifications` setting.
- **Silent notification alongside.** System notifications are still posted so
  Notification Center keeps a history, but silently (no banner) while the card
  shows the same thing. Normal banners return when the card is hidden or
  unavailable.
- **One card at a time.** Priority order: oldest unanswered approval, fresh
  result, running receive. A line says how many more requests are waiting.
- **Approval stays explicit.** Sender, PIN, file names, count and size with
  **Decline** and **Accept** always visible. Only a press on Accept accepts.
  Accept is ignored for the first 600 ms after the card appears or changes to
  another request. × hides the card and leaves the request waiting; pressing
  the body opens the app.
- **Live progress and results.** Receiving shows a progress bar, percent, bytes,
  speed, and time left until the transfer ends or × hides it (a hidden transfer
  does not return; its result arrives as an ordinary notification). Received
  shows who, what, and size with **Show in Finder**, hiding after 15 s unless
  the pointer is over it. Failed uses the same timeout; declined or cancelled
  shows nothing. Browser uploads are grouped into one card.
- **Untrusted text is sanitized.** Sender and file names have control and bidi
  characters removed and lengths capped, as in notifications. Saved paths stay
  in memory only and are never serialized or sent to a web client.

## Consequences and trade-offs

- The card is not part of the system notification UI: it does not honour Focus
  or Do Not Disturb and does not appear on the lock screen.
- Only one card shows at a time; additional requests wait and are counted.
- Lanslice carries extra drawing and hit-testing code for the card, including
  the 600 ms Accept guard and pointer-hover pause.

## Alternatives rejected

- **System notifications only:** buttons are hidden behind Options and there is
  no live progress bar.
- **A separate helper window per transfer:** heavier, steals focus, and
  duplicates the overlay drawing.
- **Auto-accepting after a timeout:** violates the explicit-approval rule.
