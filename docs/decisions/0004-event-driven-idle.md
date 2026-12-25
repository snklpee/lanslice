# 0004 — Event-driven idle

Status: accepted (2026-12-25). The desktop app is idle most of the time, so it
must not poll while nothing happens.

## Decisions

- **Change counters instead of polling.** `QuickService::changes()` and
  `Stats::changes()` bump a `watch` counter on every write. The backend turns
  them into `Event::Changed`: at once, then at most one per 100 ms, never
  dropping the last.
- **One timer.** `next_wake` in `gui/src/main.rs` picks the earliest deadline.
  Anything that must happen later without a backend change needs a deadline
  there. While receiving is on a 60 s safety tick catches a missed change.
- **Network changes come from SCDynamicStore** (macOS); a 5 s check is the
  fallback. This only feeds the UI. The trusted-network decision for auto-accept
  still reads the live network for each request; never cache it.
- **mDNS announcements slow down:** 2 s, every 8 s for 2 minutes, then every
  30 s. A phone's own query is still answered at once.
- **Freed memory goes back to macOS** after the window closes and 5 s after the
  last transfer.

## Measured

Release builds side by side on an M-series Mac, per minute, 35-40 s samples:

| State | CPU before | CPU after | Energy before | Energy after |
| --- | --- | --- | --- | --- |
| Window visible | 441 ms | 33 ms | 995 mJ | 95 mJ |
| Window hidden | 303 ms | 51 ms | 1222 mJ | 71 mJ |
| No window | 114-187 ms | 16-27 ms | 484-640 mJ | 45-52 mJ |

Memory is unchanged when fresh (32 MB with a window, 16 MB without) and lower
after two 1.5 GB receives (37 to 28 MB). A request's card appears in 0.08 s,
was 0.74 s. Receive speed is unchanged.

## Left alone

App Nap exemption (receiving must answer promptly), thread priorities, Tokio
worker count, the `caffeinate` child, and mdns-sd's own 5 s interface check,
which `rqs_lib` does not expose.
