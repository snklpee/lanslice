//! Background Tokio runtime that owns the lanslice share session.
//!
//! The UI thread talks to it with [`Command`]s and drains [`Event`]s in its
//! `poll` hook; the backend wakes Rune with the `Waker` after every event.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

use lanslice::quick::{QuickReceiver, QuickSender, QuickService, QuickStateView, SendFileSpec};
use lanslice::session::{
    start_receiver_with_stats, start_share_with_stats, ReceiveSettings, ShareHandle, ShareInfo,
    ShareSettings,
};
use lanslice::stats::{Stats, StatsSnapshot, TransferKind};
use rune::Waker;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;
use tokio::time::Instant;

pub enum Command {
    Start(ShareSettings),
    Stop,
    /// Start, update, or stop the always-on Quick Share receiver. `None`
    /// disables it (Quick Share off or read-only).
    ConfigureReceiver(Option<ReceiveSettings>),
    /// Restart the always-on receiver with its current settings (after wake or a
    /// network change). Deferred while a transfer or approval is in progress.
    RefreshReceiver,
    /// Approve/decline an inbound request queued by the GUI receiver.
    IncomingAccept(String),
    IncomingReject(String),
    QuickDiscover {
        with_qr: bool,
        device_name: Option<String>,
    },
    QuickStop,
    QuickCancel,
    QuickSend {
        device_id: String,
        paths: Vec<PathBuf>,
    },
    StopSendOnly,
    ResetStats,
}

pub enum Event {
    Started {
        info: Box<ShareInfo>,
        quick: Option<Arc<QuickService>>,
        stats: Arc<Stats>,
    },
    StartFailed(String),
    Stopped,
    /// Emitted when a send-only Quick Share sender is started or replaced.
    QuickReady {
        quick: Arc<QuickService>,
        stats: Arc<Stats>,
    },
    /// An idle/send-only engine was stopped (staging cleared / share stopped).
    QuickStopped,
    /// The always-on receiver could not start (non-fatal; UI shows a banner).
    ReceiverFailed(String),
    /// Result of a Quick Share action; `Ok(())` means the action was accepted.
    QuickResult(Result<(), String>),
    StatsReset,
    /// A receiver or session changed its snapshot-visible state (coalesced).
    Changed,
}

pub struct Backend {
    cmds: UnboundedSender<Command>,
    pub events: Receiver<Event>,
}

impl Backend {
    pub fn send(&self, cmd: Command) {
        let _ = self.cmds.send(cmd);
    }
}

const BUSY_CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// At most one `Changed` event per this interval after the first one.
const CHANGE_COALESCE: Duration = Duration::from_millis(100);
/// After a wake or network change, a transfer with no progress for this long is
/// a dead connection.
const REFRESH_STALL_TIMEOUT: Duration = Duration::from_secs(120);
/// People may take a while to answer an approval or pick a device; senders give
/// up well before this.
const REFRESH_WAITING_TIMEOUT: Duration = Duration::from_secs(600);

/// Delay before retrying a failed idle-receiver start. `failures` is the
/// 1-based count of consecutive failures: 5, 10, 20, 40, then 60 s (cap).
fn retry_delay(failures: u32) -> Duration {
    let secs = match failures {
        0 | 1 => 5,
        2 => 10,
        3 => 20,
        4 => 40,
        _ => 60,
    };
    Duration::from_secs(secs)
}

fn is_terminal_transfer_state(state: &str) -> bool {
    matches!(
        state,
        "finished" | "failed" | "cancelled" | "rejected" | "disconnected"
    )
}

fn quick_state_is_busy(state: &QuickStateView) -> bool {
    state.discovering
        || !state.incoming.is_empty()
        || state
            .transfer
            .as_ref()
            .is_some_and(|t| !t.done && !is_terminal_transfer_state(t.state))
}

fn stats_has_quick_transfer(state: &StatsSnapshot) -> bool {
    state.active.iter().any(|transfer| {
        matches!(
            transfer.kind,
            TransferKind::QuickReceive | TransferKind::QuickSend
        )
    })
}

fn cancel_active_quick_transfers(stats: &Stats) {
    for transfer in stats.snapshot().active {
        if matches!(
            transfer.kind,
            TransferKind::QuickReceive | TransferKind::QuickSend
        ) {
            stats.cancel(&transfer.id);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RefreshProgress {
    active_quick: Vec<(String, u64)>,
    incoming: Vec<String>,
    outbound: Option<(String, &'static str, u64)>,
    discovering: bool,
}

fn refresh_progress(state: &QuickStateView, stats: &StatsSnapshot) -> RefreshProgress {
    let mut active_quick: Vec<(String, u64)> = stats
        .active
        .iter()
        .filter(|transfer| {
            matches!(
                transfer.kind,
                TransferKind::QuickReceive | TransferKind::QuickSend
            )
        })
        .map(|transfer| (transfer.id.clone(), transfer.done_bytes))
        .collect();
    active_quick.sort();
    let mut incoming: Vec<String> = state.incoming.iter().map(|req| req.id.clone()).collect();
    incoming.sort();
    let outbound = state
        .transfer
        .as_ref()
        .map(|transfer| (transfer.id.clone(), transfer.state, transfer.sent_bytes));
    RefreshProgress {
        active_quick,
        incoming,
        outbound,
        discovering: state.discovering,
    }
}

fn refresh_is_stalled(
    previous: &RefreshProgress,
    current: &RefreshProgress,
    unchanged_for: Duration,
) -> bool {
    let limit = if current.discovering || !current.incoming.is_empty() {
        REFRESH_WAITING_TIMEOUT
    } else {
        REFRESH_STALL_TIMEOUT
    };
    previous == current && unchanged_for >= limit
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefreshDecision {
    Ignore,
    Defer,
    Now,
}

fn refresh_decision(handle_active: bool, desired_present: bool, busy: bool) -> RefreshDecision {
    if handle_active || !desired_present {
        RefreshDecision::Ignore
    } else if busy {
        RefreshDecision::Defer
    } else {
        RefreshDecision::Now
    }
}

fn next_wake(retry_at: Option<Instant>, refresh_check_at: Option<Instant>) -> Option<Instant> {
    match (retry_at, refresh_check_at) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Sleep until `at` when one is armed; otherwise never wake (no timer runs in
/// an idle backend).
async fn sleep_until_opt(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending::<()>().await,
    }
}

/// Wait for a change notification, or forever when this source is absent.
async fn changed_or_pending(rx: Option<&mut watch::Receiver<u64>>) -> bool {
    match rx {
        Some(rx) => rx.changed().await.is_ok(),
        None => std::future::pending().await,
    }
}

/// Subscription to a change counter that is replaced when the underlying
/// object is replaced and dropped when there is no object to watch.
#[derive(Default)]
struct ChangeWatch {
    key: Option<usize>,
    rx: Option<watch::Receiver<u64>>,
}

impl ChangeWatch {
    fn sync(&mut self, key: Option<usize>, subscribe: impl FnOnce() -> watch::Receiver<u64>) {
        if self.key != key {
            self.key = key;
            self.rx = key.map(|_| subscribe());
        }
    }

    fn receiver(&mut self) -> Option<&mut watch::Receiver<u64>> {
        self.rx.as_mut()
    }

    fn clear(&mut self) {
        self.key = None;
        self.rx = None;
    }
}

/// Emit the first change at once, then at most one per `CHANGE_COALESCE`;
/// later changes stay pending until the timer established by the last emit.
fn note_change(last_emit: &mut Option<Instant>, pending: &mut bool, emit: &mut impl FnMut(Event)) {
    let now = Instant::now();
    let eager = last_emit.is_none_or(|at| now >= at + CHANGE_COALESCE);
    if eager {
        emit(Event::Changed);
        *last_emit = Some(now);
        *pending = false;
    } else {
        *pending = true;
    }
}

struct ReceiverRuntime {
    idle: Option<(QuickReceiver, ReceiveSettings)>,
    desired: Option<ReceiveSettings>,
    retry_failures: u32,
    retry_at: Option<Instant>,
    refresh_pending: bool,
    refresh_check_at: Option<Instant>,
    refresh_progress: Option<(RefreshProgress, Instant)>,
}

impl ReceiverRuntime {
    fn new() -> Self {
        Self {
            idle: None,
            desired: None,
            retry_failures: 0,
            retry_at: None,
            refresh_pending: false,
            refresh_check_at: None,
            refresh_progress: None,
        }
    }

    fn clear_retry(&mut self) {
        self.retry_failures = 0;
        self.retry_at = None;
    }

    fn clear_refresh(&mut self) {
        self.refresh_pending = false;
        self.refresh_check_at = None;
        self.refresh_progress = None;
    }

    fn engine_busy(&self, send_only: Option<&QuickSender>, stats: &Stats) -> bool {
        let quick = self
            .idle
            .as_ref()
            .map(|(q, _)| q.service())
            .or_else(|| send_only.map(|q| q.service()));
        quick.is_some_and(|svc| quick_state_is_busy(&svc.snapshot()))
            || stats_has_quick_transfer(&stats.snapshot())
    }

    /// Stop a send-only engine that is doing nothing, so that it cannot keep a
    /// wanted receiver from starting.
    async fn release_idle_sender(
        &self,
        handle_active: bool,
        send_only: &mut Option<QuickSender>,
        stats: &Stats,
    ) {
        if handle_active || self.desired.is_none() || self.engine_busy(send_only.as_ref(), stats) {
            return;
        }
        if let Some(old) = send_only.take() {
            old.stop().await;
        }
    }

    fn current_progress(&self, send_only: Option<&QuickSender>, stats: &Stats) -> RefreshProgress {
        let quick = self
            .idle
            .as_ref()
            .map(|(q, _)| q.service())
            .or_else(|| send_only.map(|q| q.service()));
        let snapshot = quick
            .map(|svc| svc.snapshot())
            .unwrap_or_else(QuickStateView::unavailable);
        refresh_progress(&snapshot, &stats.snapshot())
    }

    fn defer_refresh(&mut self, send_only: Option<&QuickSender>, stats: &Stats, now: Instant) {
        let progress = self.current_progress(send_only, stats);
        self.refresh_pending = true;
        self.refresh_check_at = Some(now + BUSY_CHECK_INTERVAL);
        self.refresh_progress = Some((progress, now));
    }

    /// Bring the idle receiver in line with `desired`. `force` restarts an
    /// already-matching receiver (refresh); `send_only_running` prevents
    /// starting the idle receiver over a send-only engine.
    async fn sync(
        &mut self,
        force: bool,
        send_only_running: bool,
        stats: &Arc<Stats>,
        emit: &mut impl FnMut(Event),
        quick_watch: &mut ChangeWatch,
        stats_watch: &mut ChangeWatch,
    ) {
        if !force
            && self
                .idle
                .as_ref()
                .is_some_and(|(_, cfg)| Some(cfg) == self.desired.as_ref())
        {
            self.clear_retry();
            return;
        }
        if self.desired.is_none() {
            let had_idle = if let Some((old, _)) = self.idle.take() {
                old.stop().await;
                true
            } else {
                false
            };
            self.clear_refresh();
            self.clear_retry();
            if had_idle {
                cancel_active_quick_transfers(stats);
                emit(Event::QuickStopped);
            }
            return;
        }
        if send_only_running {
            // Wait for the send-only engine to stop; check back periodically.
            if self.idle.is_none() && self.retry_at.is_none() {
                self.retry_at = Some(Instant::now() + BUSY_CHECK_INTERVAL);
            }
            return;
        }
        if let Some((old, _)) = self.idle.take() {
            old.stop().await;
        }
        cancel_active_quick_transfers(stats);
        // Any real restart or disable drops a remembered refresh.
        self.clear_refresh();
        let Some(cfg) = self.desired.clone() else {
            return;
        };
        match start_receiver_with_stats(cfg.clone(), Some(stats.clone())).await {
            Ok(receiver) => {
                let quick = receiver.service();
                self.idle = Some((receiver, cfg));
                self.clear_retry();
                // Subscribe before the event is visible: a receiver change
                // triggered by the UI right after QuickReady must be caught.
                quick_watch.sync(Some(Arc::as_ptr(&quick) as usize), || quick.changes());
                stats_watch.sync(Some(Arc::as_ptr(stats) as usize), || stats.changes());
                emit(Event::QuickReady {
                    quick,
                    stats: stats.clone(),
                });
            }
            Err(e) => {
                if self.retry_failures == 0 {
                    emit(Event::ReceiverFailed(format!(
                        "Quick Share receive could not start: {e:#}"
                    )));
                }
                self.retry_failures = self.retry_failures.saturating_add(1);
                self.retry_at = Some(Instant::now() + retry_delay(self.retry_failures));
            }
        }
    }

    async fn on_tick(
        &mut self,
        handle_active: bool,
        send_only: Option<&QuickSender>,
        stats: &Arc<Stats>,
        emit: &mut impl FnMut(Event),
        quick_watch: &mut ChangeWatch,
        stats_watch: &mut ChangeWatch,
    ) {
        let now = Instant::now();

        if self.refresh_pending && self.refresh_check_at.is_some_and(|at| at <= now) {
            let busy = self.engine_busy(send_only, stats);
            match refresh_decision(handle_active, self.desired.is_some(), busy) {
                RefreshDecision::Now => {
                    self.clear_refresh();
                    self.sync(true, false, stats, emit, quick_watch, stats_watch)
                        .await;
                }
                RefreshDecision::Defer => {
                    let progress = self.current_progress(send_only, stats);
                    let stalled = match self.refresh_progress.as_mut() {
                        Some((previous, since)) => {
                            if previous != &progress {
                                *previous = progress.clone();
                                *since = now;
                                false
                            } else {
                                refresh_is_stalled(
                                    previous,
                                    &progress,
                                    now.saturating_duration_since(*since),
                                )
                            }
                        }
                        None => {
                            self.refresh_progress = Some((progress, now));
                            false
                        }
                    };
                    // A send-only engine still blocks the refresh, even if
                    // the tracked work looks dead.
                    if stalled && send_only.is_none() {
                        self.clear_refresh();
                        cancel_active_quick_transfers(stats);
                        self.sync(true, false, stats, emit, quick_watch, stats_watch)
                            .await;
                    } else {
                        self.refresh_check_at = Some(now + BUSY_CHECK_INTERVAL);
                    }
                }
                RefreshDecision::Ignore => self.clear_refresh(),
            }
        }

        if self.retry_at.is_some_and(|at| at <= now) {
            if handle_active || self.desired.is_none() || self.idle.is_some() {
                self.clear_retry();
            } else if send_only.is_some() {
                // Wait for the send-only engine to stop instead of starting
                // the idle receiver over it.
                self.retry_at = Some(now + BUSY_CHECK_INTERVAL);
            } else {
                self.retry_at = None;
                self.sync(false, false, stats, emit, quick_watch, stats_watch)
                    .await;
            }
        }
    }
}

pub fn spawn(waker: Waker) -> Backend {
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<Command>();
    let (event_tx, event_rx) = mpsc::channel::<Event>();

    let thread_waker = waker.clone();
    let spawned = std::thread::Builder::new()
        .name("lanslice-gui-backend".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = event_tx.send(Event::StartFailed(format!(
                        "Could not start the background runtime: {e}"
                    )));
                    thread_waker();
                    return;
                }
            };
            let mut emit = |ev: Event| {
                let _ = event_tx.send(ev);
                thread_waker();
            };
            rt.block_on(async move {
                let stats = Arc::new(Stats::new());
                let mut handle: Option<ShareHandle> = None;
                let mut receiver = ReceiverRuntime::new();
                let mut send_only: Option<QuickSender> = None;
                let mut send_only_name: Option<String> = None;
                let mut quick_watch = ChangeWatch::default();
                let mut stats_watch = ChangeWatch::default();
                let mut last_changed_emit: Option<Instant> = None;
                let mut changed_pending = false;
                loop {
                    let current_quick = handle
                        .as_ref()
                        .and_then(|h| h.quick())
                        .or_else(|| receiver.idle.as_ref().map(|(q, _)| q.service()))
                        .or_else(|| send_only.as_ref().map(|q| q.service()));
                    let session_or_receiver =
                        handle.is_some() || receiver.idle.is_some() || send_only.is_some();
                    quick_watch.sync(
                        current_quick.as_ref().map(|q| Arc::as_ptr(q) as usize),
                        || {
                            current_quick
                                .as_ref()
                                .expect("key implies a service")
                                .changes()
                        },
                    );
                    stats_watch.sync(
                        session_or_receiver.then_some(Arc::as_ptr(&stats) as usize),
                        || stats.changes(),
                    );

                    let now = Instant::now();
                    if changed_pending
                        && last_changed_emit.is_some_and(|at| now >= at + CHANGE_COALESCE)
                    {
                        emit(Event::Changed);
                        changed_pending = false;
                        last_changed_emit = Some(now);
                    }
                    let receiver_wake = next_wake(receiver.retry_at, receiver.refresh_check_at);
                    let coalesce_at = if changed_pending {
                        last_changed_emit.map(|at| at + CHANGE_COALESCE)
                    } else {
                        None
                    };
                    let wake_at = match (receiver_wake, coalesce_at) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    enum Wait {
                        Command(Option<Command>),
                        Timer,
                        QuickChanged(bool),
                        StatsChanged(bool),
                    }
                    let waited = {
                        let mut timer = std::pin::pin!(sleep_until_opt(wake_at));
                        let quick_fut = changed_or_pending(quick_watch.receiver());
                        let stats_fut = changed_or_pending(stats_watch.receiver());
                        tokio::pin!(quick_fut);
                        tokio::pin!(stats_fut);
                        tokio::select! {
                            cmd = cmd_rx.recv() => Wait::Command(cmd),
                            _ = &mut timer => Wait::Timer,
                            ok = &mut quick_fut => Wait::QuickChanged(ok),
                            ok = &mut stats_fut => Wait::StatsChanged(ok),
                        }
                    };
                    let cmd = match waited {
                        Wait::Command(None) => break,
                        Wait::Command(Some(cmd)) => cmd,
                        Wait::Timer => {
                            let now = Instant::now();
                            if receiver_wake.is_some_and(|at| at <= now) {
                                receiver
                                    .release_idle_sender(
                                        handle.is_some(),
                                        &mut send_only,
                                        &stats,
                                    )
                                    .await;
                                receiver
                                    .on_tick(
                                        handle.is_some(),
                                        send_only.as_ref(),
                                        &stats,
                                        &mut emit,
                                        &mut quick_watch,
                                        &mut stats_watch,
                                    )
                                    .await;
                            }
                            continue;
                        }
                        Wait::QuickChanged(true) | Wait::StatsChanged(true) => {
                            note_change(&mut last_changed_emit, &mut changed_pending, &mut emit);
                            continue;
                        }
                        Wait::QuickChanged(false) => {
                            quick_watch.clear();
                            continue;
                        }
                        Wait::StatsChanged(false) => {
                            stats_watch.clear();
                            continue;
                        }
                    };
                    match cmd {
                        Command::Start(settings) => {
                            if let Some(old) = handle.take() {
                                old.stop().await;
                            }
                            if let Some(old) = send_only.take() {
                                old.stop().await;
                            }
                            send_only_name = None;
                            if let Some((old, _)) = receiver.idle.take() {
                                old.stop().await;
                            }
                            cancel_active_quick_transfers(&stats);
                            receiver.clear_retry();
                            receiver.clear_refresh();
                            match start_share_with_stats(settings, Some(stats.clone())).await {
                                Ok(new_handle) => {
                                    let info = new_handle.info().clone();
                                    let quick = new_handle.quick();
                                    // Subscribe before Started is visible so a
                                    // change racing the UI event is not missed.
                                    quick_watch.sync(
                                        quick.as_ref().map(|q| Arc::as_ptr(q) as usize),
                                        || quick.as_ref().expect("key implies service").changes(),
                                    );
                                    stats_watch.sync(
                                        Some(Arc::as_ptr(&stats) as usize),
                                        || stats.changes(),
                                    );
                                    handle = Some(new_handle);
                                    emit(Event::Started {
                                        info: Box::new(info),
                                        quick,
                                        stats: stats.clone(),
                                    });
                                }
                                Err(e) => {
                                    emit(Event::StartFailed(format!("{e:#}")));
                                    // Browser sharing failed; keep the always-on
                                    // Quick Share receiver available.
                                    receiver
                                        .sync(
                                            false,
                                            false,
                                            &stats,
                                            &mut emit,
                                            &mut quick_watch,
                                            &mut stats_watch,
                                        )
                                        .await;
                                }
                            }
                        }
                        Command::Stop => {
                            let stopped_handle = if let Some(old) = handle.take() {
                                old.stop().await;
                                true
                            } else {
                                false
                            };
                            if stopped_handle {
                                cancel_active_quick_transfers(&stats);
                            }
                            emit(Event::Stopped);
                            receiver
                                .sync(
                                    false,
                                    send_only.is_some(),
                                    &stats,
                                    &mut emit,
                                    &mut quick_watch,
                                    &mut stats_watch,
                                )
                                .await;
                        }
                        Command::ConfigureReceiver(cfg) => {
                            receiver.desired = cfg;
                            if receiver.desired.is_none() {
                                receiver.clear_retry();
                                receiver.clear_refresh();
                            }
                            if handle.is_none() {
                                // The idle receiver replaces any transient
                                // invisible send-only engine.
                                if let Some(old) = send_only.take() {
                                    old.stop().await;
                                    cancel_active_quick_transfers(&stats);
                                }
                                send_only_name = None;
                                receiver
                                    .sync(
                                        false,
                                        false,
                                        &stats,
                                        &mut emit,
                                        &mut quick_watch,
                                        &mut stats_watch,
                                    )
                                    .await;
                            }
                        }
                        Command::RefreshReceiver => {
                            if handle.is_none() {
                                receiver
                                    .release_idle_sender(false, &mut send_only, &stats)
                                    .await;
                                let busy = receiver.engine_busy(send_only.as_ref(), &stats);
                                match refresh_decision(
                                    handle.is_some(),
                                    receiver.desired.is_some(),
                                    busy,
                                ) {
                                    RefreshDecision::Ignore => {
                                        receiver.clear_refresh();
                                        if receiver.desired.is_none() {
                                            receiver.clear_retry();
                                        }
                                    }
                                    RefreshDecision::Defer => {
                                        if !receiver.refresh_pending {
                                            receiver.defer_refresh(
                                                send_only.as_ref(),
                                                &stats,
                                                Instant::now(),
                                            );
                                        }
                                    }
                                    RefreshDecision::Now => {
                                        receiver.clear_refresh();
                                        receiver
                                            .sync(
                                                true,
                                                false,
                                                &stats,
                                                &mut emit,
                                                &mut quick_watch,
                                                &mut stats_watch,
                                            )
                                            .await;
                                    }
                                }
                            }
                        }
                        Command::IncomingAccept(id) => {
                            let service = handle
                                .as_ref()
                                .and_then(|h| h.quick())
                                .or_else(|| receiver.idle.as_ref().map(|(q, _)| q.service()));
                            if let Some(service) = service {
                                let _ = service.accept_incoming(&id);
                            }
                        }
                        Command::IncomingReject(id) => {
                            let service = handle
                                .as_ref()
                                .and_then(|h| h.quick())
                                .or_else(|| receiver.idle.as_ref().map(|(q, _)| q.service()));
                            if let Some(service) = service {
                                let _ = service.reject_incoming(&id);
                            }
                        }
                        Command::QuickDiscover {
                            with_qr,
                            device_name,
                        } => {
                            let service = if let Some(h) = handle.as_ref() {
                                match h.quick() {
                                    Some(svc) => svc,
                                    None => {
                                        emit(Event::QuickResult(Err(
                                            "Quick Share is not available while this link share is running."
                                                .to_string(),
                                        )));
                                        continue;
                                    }
                                }
                            } else if let Some((receiver, _)) = receiver.idle.as_ref() {
                                receiver.service()
                            } else {
                                let reuse = send_only.is_some() && send_only_name == device_name;
                                if !reuse {
                                    if let Some(old) = send_only.take() {
                                        old.stop().await;
                                        cancel_active_quick_transfers(&stats);
                                    }
                                    send_only_name = None;
                                    match QuickSender::start(
                                        device_name.clone(),
                                        Some(stats.clone()),
                                    )
                                    .await
                                    {
                                        Ok(q) => {
                                            let svc = q.service();
                                            send_only = Some(q);
                                            send_only_name = device_name.clone();
                                            quick_watch.sync(
                                                Some(Arc::as_ptr(&svc) as usize),
                                                || svc.changes(),
                                            );
                                            stats_watch.sync(
                                                Some(Arc::as_ptr(&stats) as usize),
                                                || stats.changes(),
                                            );
                                            emit(Event::QuickReady {
                                                quick: svc.clone(),
                                                stats: stats.clone(),
                                            });
                                            svc
                                        }
                                        Err(e) => {
                                            emit(Event::QuickResult(Err(format!(
                                                "Could not start Quick Share: {e:#}"
                                            ))));
                                            continue;
                                        }
                                    }
                                } else if let Some(q) = send_only.as_ref() {
                                    q.service()
                                } else {
                                    continue;
                                }
                            };
                            let result = service.start_discovery(with_qr).await.map(|_| ());
                            emit(Event::QuickResult(result));
                        }
                        Command::QuickStop => {
                            let service = handle
                                .as_ref()
                                .and_then(|h| h.quick())
                                .or_else(|| receiver.idle.as_ref().map(|(q, _)| q.service()))
                                .or_else(|| send_only.as_ref().map(|q| q.service()));
                            match service {
                                Some(service) => {
                                    let _ = service.stop_discovery().await;
                                    emit(Event::QuickResult(Ok(())));
                                }
                                None => emit(Event::QuickResult(Err(
                                    "Quick Share is not available in this share".to_string(),
                                ))),
                            }
                        }
                        Command::QuickCancel => {
                            if let Some(service) = handle
                                .as_ref()
                                .and_then(|h| h.quick())
                                .or_else(|| receiver.idle.as_ref().map(|(q, _)| q.service()))
                                .or_else(|| send_only.as_ref().map(|q| q.service()))
                            {
                                let _ = service.cancel();
                            }
                            emit(Event::QuickResult(Ok(())));
                        }
                        Command::QuickSend { device_id, paths } => {
                            let service = handle
                                .as_ref()
                                .and_then(|h| h.quick())
                                .or_else(|| receiver.idle.as_ref().map(|(q, _)| q.service()))
                                .or_else(|| send_only.as_ref().map(|q| q.service()));
                            let Some(service) = service else {
                                emit(Event::QuickResult(Err(
                                    "Find nearby devices first.".to_string()
                                )));
                                continue;
                            };
                            let specs_result =
                                tokio::task::spawn_blocking(move || build_specs(paths)).await;
                            let result = match specs_result {
                                Ok(Ok(specs)) => match service.send(&device_id, specs).await {
                                    Ok(_) => Ok(()),
                                    Err(e) => Err(e.message().to_string()),
                                },
                                Ok(Err(e)) => Err(e),
                                Err(_) => Err("Could not inspect the selected files.".to_string()),
                            };
                            emit(Event::QuickResult(result));
                        }
                        Command::StopSendOnly => {
                            if let Some(old) = send_only.take() {
                                old.stop().await;
                                cancel_active_quick_transfers(&stats);
                                // Only then: the UI drops its engine on this
                                // event, and the receiver may still be running.
                                emit(Event::QuickStopped);
                            }
                            send_only_name = None;
                        }
                        Command::ResetStats => {
                            stats.reset();
                            emit(Event::StatsReset);
                        }
                    }
                }
                // The UI dropped its command sender (app closing): clean up.
                if let Some(old) = handle.take() {
                    old.stop().await;
                }
                if let Some(old) = send_only.take() {
                    old.stop().await;
                }
                if let Some((old, _)) = receiver.idle.take() {
                    old.stop().await;
                }
            });
        });

    if let Err(e) = spawned {
        eprintln!("lanslice-gui: could not spawn backend thread: {e}");
    }

    Backend {
        cmds: cmd_tx,
        events: event_rx,
    }
}

fn build_specs(paths: Vec<PathBuf>) -> Result<Vec<SendFileSpec>, String> {
    if paths.is_empty() {
        return Err("Choose at least one file to send".to_string());
    }
    if paths.len() > 200 {
        return Err("Too many files for one Quick Share transfer (maximum 200)".to_string());
    }
    let mut specs = Vec::with_capacity(paths.len());
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        let md = std::fs::metadata(&path)
            .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
        if !md.is_file() {
            return Err(format!(
                "'{}' is not a regular file; Quick Share sends files, not folders",
                path.display()
            ));
        }
        let abs = std::fs::canonicalize(&path)
            .map_err(|e| format!("Cannot resolve '{}': {e}", path.display()))?;
        let name = abs
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| format!("Invalid file name: '{}'", path.display()))?;
        if !seen.insert(name.to_lowercase()) {
            return Err(format!(
                "Two selected files are both named '{name}'. Rename one or send them separately."
            ));
        }
        specs.push(SendFileSpec {
            rel_path: name.clone(),
            name,
            size: md.len(),
            abs_path: abs,
        });
    }
    Ok(specs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanslice::quick::{IncomingRequestView, QuickStateView, TransferView};
    use lanslice::stats::{ActiveTransferView, StatsSnapshot, TransferKind};

    fn touch(dir: &std::path::Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"hello").unwrap();
        path
    }

    fn read_only_settings(dir: &std::path::Path) -> ShareSettings {
        ShareSettings {
            dir: dir.to_path_buf(),
            device_name: Some("lanslice (Changed Test)".into()),
            read_only: true,
            include_hidden: false,
            max_upload: None,
            port: 0,
            host: None,
            quick_share: false,
            trusted_networks: Vec::new(),
        }
    }

    fn recv_ignoring_changed(backend: &Backend, timeout: Duration) -> Event {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match backend.events.recv_timeout(left).expect("backend event") {
                Event::Changed => continue,
                other => return other,
            }
        }
    }

    #[test]
    fn build_specs_validates_and_fills_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let a = touch(dir.path(), "a.txt");
        let specs = build_specs(vec![a.clone()]).unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "a.txt");
        assert_eq!(specs[0].size, 5);
        assert_eq!(specs[0].abs_path, std::fs::canonicalize(&a).unwrap());

        assert!(build_specs(Vec::new()).is_err());
        assert!(build_specs(vec![dir.path().join("missing.txt")]).is_err());
        assert!(build_specs(vec![dir.path().to_path_buf()]).is_err());

        let too_many: Vec<PathBuf> = (0..201)
            .map(|i| dir.path().join(format!("f{i}.txt")))
            .collect();
        assert!(build_specs(too_many).is_err());

        // Duplicate basenames are refused case-insensitively.
        let upper = touch(dir.path(), "A.txt");
        assert!(build_specs(vec![a, upper]).is_err());
    }

    #[test]
    fn backend_thread_starts_and_stops_a_share() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("shared.txt"), b"data").unwrap();
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        let backend = spawn(waker);
        backend.send(Command::Start(ShareSettings {
            dir: dir.path().to_path_buf(),
            device_name: Some("lanslice (Test)".into()),
            read_only: true,
            include_hidden: false,
            max_upload: None,
            port: 0,
            host: None,
            quick_share: false,
            trusted_networks: Vec::new(),
        }));
        let started = recv_ignoring_changed(&backend, Duration::from_secs(10));
        let stats = match started {
            Event::Started { info, quick, stats } => {
                assert!(info.url.contains("/s/"));
                assert!(info.qr_svg.contains("<svg"));
                assert!(info.read_only);
                assert!(!info.quick_ready);
                assert!(info.quick_warning.is_none());
                assert!(quick.is_none());
                let snap = stats.snapshot();
                assert_eq!(snap.total_files, 0);
                assert_eq!(snap.total_bytes, 0);
                assert!(snap.active.is_empty());
                assert!(snap.history.is_empty());
                stats
            }
            _ => panic!("expected Started event"),
        };

        backend.send(Command::ResetStats);
        match recv_ignoring_changed(&backend, Duration::from_secs(10)) {
            Event::StatsReset => {}
            _ => panic!("expected StatsReset event"),
        }
        let snap = stats.snapshot();
        assert_eq!(snap.total_files, 0);
        assert_eq!(snap.total_bytes, 0);
        assert!(snap.active.is_empty());
        assert!(snap.history.is_empty());

        // Quick send without a service returns a friendly error instead of hanging.
        backend.send(Command::QuickSend {
            device_id: "missing".into(),
            paths: vec![dir.path().join("shared.txt")],
        });
        match recv_ignoring_changed(&backend, Duration::from_secs(5)) {
            Event::QuickResult(Err(msg)) => assert!(msg.contains("Find nearby devices")),
            _ => panic!("expected a QuickResult error"),
        }

        backend.send(Command::Stop);
        match recv_ignoring_changed(&backend, Duration::from_secs(10)) {
            Event::Stopped => {}
            _ => panic!("expected Stopped event"),
        }

        // Invalid folder reports StartFailed rather than crashing the backend.
        backend.send(Command::Start(ShareSettings {
            dir: dir.path().join("does-not-exist"),
            device_name: None,
            read_only: false,
            include_hidden: false,
            max_upload: None,
            port: 0,
            host: None,
            quick_share: false,
            trusted_networks: Vec::new(),
        }));
        match recv_ignoring_changed(&backend, Duration::from_secs(10)) {
            Event::StartFailed(msg) => assert!(msg.contains("Directory not found")),
            _ => panic!("expected StartFailed event"),
        }
    }

    #[test]
    fn changed_events_emit_first_at_once_coalesce_bursts_and_keep_last() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a.txt");
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        let backend = spawn(waker);
        backend.send(Command::Start(read_only_settings(dir.path())));
        let stats = match recv_ignoring_changed(&backend, Duration::from_secs(10)) {
            Event::Started { stats, .. } => stats,
            _ => panic!("expected Started"),
        };

        // The first change is emitted immediately, without the 100 ms window.
        let first_started = Instant::now();
        stats.reset();
        match backend
            .events
            .recv_timeout(Duration::from_millis(80))
            .expect("first change should be immediate")
        {
            Event::Changed => {}
            _ => panic!("expected Changed"),
        }
        assert!(first_started.elapsed() < Duration::from_millis(80));
        std::thread::sleep(Duration::from_millis(120));

        // A burst within the 100 ms window collapses into one follow-up event.
        stats.reset();
        match backend
            .events
            .recv_timeout(Duration::from_millis(80))
            .expect("first change of burst immediate")
        {
            Event::Changed => {}
            _ => panic!("expected Changed"),
        }
        let burst_started = Instant::now();
        for _ in 0..20 {
            stats.reset();
        }
        match backend
            .events
            .recv_timeout(Duration::from_millis(300))
            .expect("coalesced burst event")
        {
            Event::Changed => {}
            _ => panic!("expected Changed"),
        }
        assert!(
            burst_started.elapsed() >= Duration::from_millis(60),
            "burst must be coalesced to at most one event per 100 ms"
        );
        assert!(
            backend
                .events
                .recv_timeout(Duration::from_millis(200))
                .is_err(),
            "the last change in the burst must not be lost or duplicated"
        );

        // A later change after the window is sent at once again (never lost).
        std::thread::sleep(Duration::from_millis(120));
        let later = Instant::now();
        stats.reset();
        match backend
            .events
            .recv_timeout(Duration::from_millis(80))
            .expect("later change immediate")
        {
            Event::Changed => {}
            _ => panic!("expected Changed"),
        }
        assert!(later.elapsed() < Duration::from_millis(80));
        backend.send(Command::Stop);
        let _ = recv_ignoring_changed(&backend, Duration::from_secs(10));
    }

    #[test]
    fn changed_watch_stops_on_stop_and_resubscribes_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a.txt");
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        let backend = spawn(waker);
        let settings = read_only_settings(dir.path());
        backend.send(Command::Start(settings.clone()));
        let stats = match recv_ignoring_changed(&backend, Duration::from_secs(10)) {
            Event::Started { stats, .. } => stats,
            _ => panic!("expected Started"),
        };
        stats.reset();
        match backend
            .events
            .recv_timeout(Duration::from_millis(300))
            .expect("change while sharing")
        {
            Event::Changed => {}
            _ => panic!("expected Changed"),
        }

        backend.send(Command::Stop);
        match recv_ignoring_changed(&backend, Duration::from_secs(10)) {
            Event::Stopped => {}
            _ => panic!("expected Stopped"),
        }
        // Let the backend loop drop the subscription for the stopped session.
        std::thread::sleep(Duration::from_millis(50));
        stats.reset();
        assert!(
            backend
                .events
                .recv_timeout(Duration::from_millis(200))
                .is_err(),
            "no Changed event should be emitted after stop"
        );

        backend.send(Command::Start(settings));
        let stats2 = match recv_ignoring_changed(&backend, Duration::from_secs(10)) {
            Event::Started { stats, .. } => stats,
            _ => panic!("expected Started after restart"),
        };
        stats2.reset();
        match backend
            .events
            .recv_timeout(Duration::from_millis(300))
            .expect("change after restart")
        {
            Event::Changed => {}
            _ => panic!("expected Changed after restart"),
        }
        backend.send(Command::Stop);
        let _ = recv_ignoring_changed(&backend, Duration::from_secs(10));
    }

    #[test]
    #[ignore = "opens real Quick Share sockets and mDNS; run manually"]
    fn idle_receiver_lifecycle_and_link_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        let backend = spawn(waker);
        let cfg = ReceiveSettings {
            dir: dir.path().join("Received"),
            device_name: Some("lanslice (Receiver Test)".into()),
            trusted_networks: Vec::new(),
        };

        backend.send(Command::ConfigureReceiver(Some(cfg.clone())));
        match backend
            .events
            .recv_timeout(Duration::from_secs(15))
            .expect("idle receiver should start")
        {
            Event::QuickReady { quick, .. } => {
                assert!(quick.snapshot().available);
                assert!(cfg.dir.is_dir(), "receive folder must exist while running");
            }
            Event::ReceiverFailed(e) => panic!("idle receiver failed: {e}"),
            _ => panic!("expected QuickReady for idle receiver"),
        }

        // Starting a link share takes over the single Quick Share engine.
        backend.send(Command::Start(ShareSettings {
            dir: dir.path().to_path_buf(),
            device_name: Some("lanslice (Receiver Test)".into()),
            read_only: false,
            include_hidden: false,
            max_upload: None,
            port: 0,
            host: None,
            quick_share: true,
            trusted_networks: Vec::new(),
        }));
        match backend
            .events
            .recv_timeout(Duration::from_secs(20))
            .expect("share should start")
        {
            Event::Started { info, quick, .. } => {
                assert!(info.quick_ready);
                assert!(quick.is_some());
            }
            Event::StartFailed(e) => panic!("share failed: {e}"),
            _ => panic!("expected Started"),
        }

        // Stopping the link share brings the always-on receiver back.
        backend.send(Command::Stop);
        match backend
            .events
            .recv_timeout(Duration::from_secs(15))
            .unwrap()
        {
            Event::Stopped => {}
            _ => panic!("expected Stopped first"),
        }
        match backend
            .events
            .recv_timeout(Duration::from_secs(15))
            .expect("idle receiver should restart after link stop")
        {
            Event::QuickReady { quick, .. } => assert!(quick.snapshot().available),
            Event::ReceiverFailed(e) => panic!("idle receiver failed after stop: {e}"),
            _ => panic!("expected QuickReady after Stopped"),
        }

        backend.send(Command::ConfigureReceiver(None));
        match backend
            .events
            .recv_timeout(Duration::from_secs(15))
            .expect("idle receiver should stop when disabled")
        {
            Event::QuickStopped => {}
            _ => panic!("expected QuickStopped"),
        }
    }

    #[test]
    fn retry_backoff_steps_and_caps() {
        let secs: Vec<u64> = (1..=7).map(|n| retry_delay(n).as_secs()).collect();
        assert_eq!(secs, vec![5, 10, 20, 40, 60, 60, 60]);
        assert_eq!(retry_delay(0).as_secs(), 5);
    }

    fn quick_state() -> QuickStateView {
        QuickStateView {
            available: true,
            discovering: false,
            qr_url: None,
            devices: Vec::new(),
            transfer: None,
            incoming: Vec::new(),
        }
    }

    fn transfer_view(state: &'static str, done: bool) -> TransferView {
        TransferView {
            id: "id".into(),
            device_name: "Phone".into(),
            label: "Phone".into(),
            state,
            done,
            ok: done,
            pin: None,
            files: Vec::new(),
            total_bytes: 0,
            sent_bytes: 0,
            error: None,
        }
    }

    #[test]
    fn quick_state_busy_detection() {
        let mut state = quick_state();
        assert!(!quick_state_is_busy(&state));

        state.discovering = true;
        assert!(quick_state_is_busy(&state));
        state.discovering = false;

        state.incoming.push(IncomingRequestView {
            id: "req".into(),
            from: "Phone".into(),
            files: vec!["a.txt".into()],
            total_bytes: 5,
            pin: Some("1234".into()),
        });
        assert!(quick_state_is_busy(&state));
        state.incoming.clear();

        for busy in ["connecting", "waiting", "sending", "cancelling"] {
            state.transfer = Some(transfer_view(busy, false));
            assert!(quick_state_is_busy(&state), "{busy} should be busy");
        }
        for terminal in [
            "finished",
            "failed",
            "cancelled",
            "rejected",
            "disconnected",
        ] {
            state.transfer = Some(transfer_view(terminal, true));
            assert!(
                !quick_state_is_busy(&state),
                "{terminal} should be terminal"
            );
        }
        state.transfer = None;
        assert!(!quick_state_is_busy(&state));
    }

    fn active_transfer(kind: TransferKind) -> ActiveTransferView {
        ActiveTransferView {
            id: "t".into(),
            kind,
            name: "x".into(),
            files: 1,
            done_bytes: 0,
            total_bytes: None,
            speed_bps: 0.0,
            eta_secs: None,
            percent: None,
            elapsed_secs: 0.0,
        }
    }

    #[test]
    fn stats_quick_transfer_busy_detection() {
        let mut state = StatsSnapshot::default();
        assert!(!stats_has_quick_transfer(&state));
        state
            .active
            .push(active_transfer(TransferKind::BrowserUpload));
        state
            .active
            .push(active_transfer(TransferKind::BrowserDownload));
        assert!(!stats_has_quick_transfer(&state));
        state.active.push(active_transfer(TransferKind::QuickSend));
        assert!(stats_has_quick_transfer(&state));
        state.active.clear();
        state
            .active
            .push(active_transfer(TransferKind::QuickReceive));
        assert!(stats_has_quick_transfer(&state));
    }

    #[test]
    fn refresh_progress_tracks_quick_work_and_ignores_browser() {
        let mut quick = quick_state();
        let mut stats = StatsSnapshot::default();
        let base = refresh_progress(&quick, &stats);

        stats
            .active
            .push(active_transfer(TransferKind::BrowserUpload));
        assert_eq!(refresh_progress(&quick, &stats), base);

        let mut receive = active_transfer(TransferKind::QuickReceive);
        receive.id = "recv".into();
        receive.done_bytes = 10;
        stats.active.push(receive);
        let with_receive = refresh_progress(&quick, &stats);
        assert_ne!(with_receive, base);

        stats.active.last_mut().unwrap().done_bytes = 20;
        let progressed = refresh_progress(&quick, &stats);
        assert_ne!(progressed, with_receive);

        quick.incoming.push(IncomingRequestView {
            id: "req".into(),
            from: "Phone".into(),
            files: vec!["a.txt".into()],
            total_bytes: 5,
            pin: None,
        });
        let with_approval = refresh_progress(&quick, &stats);
        assert_ne!(with_approval, progressed);
        quick.incoming.clear();

        quick.transfer = Some(transfer_view("sending", false));
        let sending = refresh_progress(&quick, &stats);
        assert_ne!(sending, progressed);
        quick.transfer = Some(TransferView {
            sent_bytes: 5,
            ..transfer_view("sending", false)
        });
        assert_ne!(refresh_progress(&quick, &stats), sending);
    }

    #[test]
    fn refresh_stall_requires_unchanged_progress_for_timeout() {
        let quick = quick_state();
        let stats = StatsSnapshot::default();
        let progress = refresh_progress(&quick, &stats);
        let mut changed = progress.clone();
        changed.incoming.push("req".into());

        assert!(!refresh_is_stalled(
            &progress,
            &progress,
            Duration::from_secs(119)
        ));
        assert!(refresh_is_stalled(
            &progress,
            &progress,
            Duration::from_secs(120)
        ));
        assert!(!refresh_is_stalled(
            &progress,
            &changed,
            Duration::from_secs(120)
        ));
        assert!(!refresh_is_stalled(
            &progress,
            &changed,
            Duration::from_secs(600)
        ));
    }

    #[test]
    fn refresh_decision_ignores_defers_and_runs() {
        assert_eq!(refresh_decision(true, true, false), RefreshDecision::Ignore);
        assert_eq!(refresh_decision(true, true, true), RefreshDecision::Ignore);
        assert_eq!(
            refresh_decision(false, false, false),
            RefreshDecision::Ignore
        );
        assert_eq!(refresh_decision(false, true, true), RefreshDecision::Defer);
        assert_eq!(refresh_decision(false, true, false), RefreshDecision::Now);
    }

    #[test]
    fn next_wake_picks_earliest_armed_timer() {
        let now = Instant::now();
        let a = now + Duration::from_secs(5);
        let b = now + Duration::from_secs(2);
        assert_eq!(next_wake(None, None), None);
        assert_eq!(next_wake(Some(a), None), Some(a));
        assert_eq!(next_wake(None, Some(b)), Some(b));
        assert_eq!(next_wake(Some(a), Some(b)), Some(b));
        assert_eq!(next_wake(Some(b), Some(a)), Some(b));
    }

    #[test]
    fn failed_receiver_start_emits_once_per_streak() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("not-a-folder");
        std::fs::write(&blocker, b"x").unwrap();
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        let backend = spawn(waker);
        let cfg = ReceiveSettings {
            dir: blocker,
            device_name: Some("lanslice (Retry Test)".into()),
            trusted_networks: Vec::new(),
        };

        backend.send(Command::ConfigureReceiver(Some(cfg.clone())));
        match backend
            .events
            .recv_timeout(Duration::from_secs(10))
            .expect("first failure should be reported")
        {
            Event::ReceiverFailed(msg) => assert!(msg.contains("could not start")),
            _ => panic!("expected ReceiverFailed"),
        }

        // A second failed start in the same streak must not re-emit the banner.
        backend.send(Command::ConfigureReceiver(Some(cfg)));
        assert!(backend
            .events
            .recv_timeout(Duration::from_millis(250))
            .is_err());
        backend.send(Command::ConfigureReceiver(None));
    }

    #[test]
    #[ignore = "opens real Quick Share sockets and mDNS; run manually"]
    fn refresh_receiver_restarts_with_fresh_service() {
        let dir = tempfile::tempdir().unwrap();
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        let backend = spawn(waker);
        let cfg = ReceiveSettings {
            dir: dir.path().join("Received"),
            device_name: Some("lanslice (Refresh Test)".into()),
            trusted_networks: Vec::new(),
        };

        backend.send(Command::ConfigureReceiver(Some(cfg)));
        let first = match backend
            .events
            .recv_timeout(Duration::from_secs(15))
            .expect("idle receiver should start")
        {
            Event::QuickReady { quick, .. } => quick,
            Event::ReceiverFailed(e) => panic!("idle receiver failed: {e}"),
            _ => panic!("expected QuickReady for idle receiver"),
        };

        backend.send(Command::RefreshReceiver);
        let second = match backend
            .events
            .recv_timeout(Duration::from_secs(20))
            .expect("refresh should restart receiver")
        {
            Event::QuickReady { quick, .. } => quick,
            Event::ReceiverFailed(e) => panic!("refresh failed: {e}"),
            _ => panic!("expected QuickReady after refresh"),
        };
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(second.snapshot().available);

        backend.send(Command::ConfigureReceiver(None));
        match backend
            .events
            .recv_timeout(Duration::from_secs(15))
            .expect("idle receiver should stop")
        {
            Event::QuickStopped => {}
            _ => panic!("expected QuickStopped"),
        }
    }

    #[test]
    fn pending_approvals_outlast_the_dead_transfer_limit() {
        let mut state = quick_state();
        state.discovering = true;
        let waiting = refresh_progress(&state, &StatsSnapshot::default());
        assert!(!refresh_is_stalled(
            &waiting,
            &waiting,
            REFRESH_STALL_TIMEOUT
        ));
        assert!(refresh_is_stalled(
            &waiting,
            &waiting,
            REFRESH_WAITING_TIMEOUT
        ));
    }

    #[test]
    fn stop_send_only_without_a_sender_keeps_the_ui_engine() {
        let waker: rune::Waker = std::sync::Arc::new(|| {});
        let backend = spawn(waker);
        backend.send(Command::StopSendOnly);
        backend.send(Command::ResetStats);
        let first = backend
            .events
            .recv_timeout(Duration::from_secs(10))
            .expect("reset event");
        assert!(matches!(first, Event::StatsReset));
    }
}
