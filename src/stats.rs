//! Session transfer metrics shared by browser and Quick Share transfers.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::watch;

const HISTORY_CAP: usize = 50;
const SERIES_SECONDS: usize = 60;
const SPEED_WINDOW_SECS: f64 = 2.0;
const ACTIVE_GAP_CAP: Duration = Duration::from_secs(1);
const MAX_SPEED_SAMPLES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferKind {
    BrowserUpload,
    BrowserDownload,
    QuickSend,
    QuickReceive,
}

impl TransferKind {
    const ALL: [TransferKind; 4] = [
        TransferKind::BrowserUpload,
        TransferKind::BrowserDownload,
        TransferKind::QuickSend,
        TransferKind::QuickReceive,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TransferKind::BrowserUpload => "Browser upload",
            TransferKind::BrowserDownload => "Browser download",
            TransferKind::QuickSend => "Quick send",
            TransferKind::QuickReceive => "Quick receive",
        }
    }

    fn index(self) -> usize {
        match self {
            TransferKind::BrowserUpload => 0,
            TransferKind::BrowserDownload => 1,
            TransferKind::QuickSend => 2,
            TransferKind::QuickReceive => 3,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectionStats {
    pub kind: TransferKind,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTransferView {
    pub id: String,
    pub kind: TransferKind,
    pub name: String,
    pub files: u64,
    pub done_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: f64,
    pub eta_secs: Option<f64>,
    pub percent: Option<f64>,
    pub elapsed_secs: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntryView {
    pub id: String,
    pub kind: TransferKind,
    pub name: String,
    pub files: u64,
    pub bytes: u64,
    pub duration_secs: f64,
    pub speed_bps: f64,
    pub ok: bool,
    pub cancelled: bool,
    /// Wall-clock completion time (milliseconds since the Unix epoch).
    pub finished_unix_ms: u64,
    /// Absolute paths saved by a successful receive or browser upload, as they
    /// ended up on disk. Local only: never serialized, so no client sees them.
    #[serde(skip)]
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsSnapshot {
    pub elapsed_secs: f64,
    pub total_files: u64,
    pub total_bytes: u64,
    pub files_per_sec: f64,
    pub current_bps: f64,
    pub average_bps: f64,
    pub peak_bps: f64,
    pub directions: Vec<DirectionStats>,
    pub active: Vec<ActiveTransferView>,
    pub history: Vec<HistoryEntryView>,
    pub series: Vec<f64>,
}

impl StatsSnapshot {
    pub fn overall_eta_secs(&self) -> Option<f64> {
        let mut has_total = false;
        let mut remaining = 0.0;
        for transfer in &self.active {
            if let Some(total) = transfer.total_bytes {
                has_total = true;
                remaining += total.saturating_sub(transfer.done_bytes) as f64;
            }
        }
        if has_total && self.current_bps > 0.0 {
            Some(remaining / self.current_bps)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct DirectionCounts {
    files: u64,
    bytes: u64,
}

struct ActiveTransfer {
    id: String,
    kind: TransferKind,
    name: String,
    files: u64,
    done_bytes: u64,
    total_bytes: Option<u64>,
    began: Instant,
    /// Bytes already counted before the last `Stats::reset`; only bytes above
    /// this baseline count toward post-reset totals and history.
    baseline_bytes: u64,
    samples: VecDeque<(Instant, u64)>,
}

impl ActiveTransfer {
    fn record_sample(&mut self, now: Instant) {
        let window = Duration::from_secs_f64(SPEED_WINDOW_SECS);
        while self.samples.len() >= 2 {
            let too_old = now.saturating_duration_since(self.samples[0].0) > window;
            if too_old {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        if self.samples.len() >= MAX_SPEED_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back((now, self.done_bytes));
    }

    fn speed_at(&self, now: Instant) -> f64 {
        if self.samples.len() < 2 {
            return 0.0;
        }
        let window = Duration::from_secs_f64(SPEED_WINDOW_SECS);
        let Some(&(last_t, _)) = self.samples.back() else {
            return 0.0;
        };
        // A stalled transfer has no recent throughput; do not fall back to a
        // lifetime average (which would keep speed/ETA non-zero forever).
        if now.saturating_duration_since(last_t) > window {
            return 0.0;
        }
        let cutoff = now.checked_sub(window);
        let mut anchor = self.samples[0];
        for &(t, d) in &self.samples {
            if cutoff.is_some_and(|c| t <= c) {
                anchor = (t, d);
            } else {
                break;
            }
        }
        let dt = now.saturating_duration_since(anchor.0).as_secs_f64();
        if dt <= 0.0 {
            return 0.0;
        }
        let delta = self.done_bytes.saturating_sub(anchor.1);
        if delta == 0 {
            0.0
        } else {
            delta as f64 / dt
        }
    }
}

struct Inner {
    start: Instant,
    total_files: u64,
    total_bytes: u64,
    directions: [DirectionCounts; 4],
    active: Vec<ActiveTransfer>,
    history: VecDeque<HistoryEntryView>,
    buckets: VecDeque<u64>,
    bucket_sec: u64,
    peak_bucket: u64,
    /// Wall time during which at least one transfer was moving bytes.
    active_accum: Duration,
    last_tick: Option<Instant>,
}

impl Inner {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            total_files: 0,
            total_bytes: 0,
            directions: [DirectionCounts::default(); 4],
            active: Vec::new(),
            history: VecDeque::new(),
            buckets: VecDeque::from(vec![0u64; SERIES_SECONDS]),
            bucket_sec: 0,
            peak_bucket: 0,
            active_accum: Duration::ZERO,
            last_tick: None,
        }
    }

    fn touch_active(&mut self, now: Instant) {
        if let Some(last) = self.last_tick {
            let gap = now.saturating_duration_since(last);
            if gap <= ACTIVE_GAP_CAP {
                self.active_accum += gap;
            }
        }
        self.last_tick = Some(now);
    }

    fn close_active_gap(&mut self, now: Instant) {
        if let Some(last) = self.last_tick.take() {
            let gap = now.saturating_duration_since(last);
            if gap <= ACTIVE_GAP_CAP {
                self.active_accum += gap;
            }
        }
    }

    fn reset(&mut self, now: Instant) {
        self.start = now;
        self.total_files = 0;
        self.total_bytes = 0;
        self.directions = [DirectionCounts::default(); 4];
        self.history.clear();
        self.buckets.clear();
        self.buckets
            .extend(std::iter::repeat_n(0u64, SERIES_SECONDS));
        self.bucket_sec = 0;
        self.peak_bucket = 0;
        self.active_accum = Duration::ZERO;
        self.last_tick = None;
        // Keep in-flight transfers alive but rebase their accounting so the
        // next snapshot measures only bytes moved after the reset.
        for active in &mut self.active {
            active.baseline_bytes = active.done_bytes;
            active.began = now;
            active.samples.clear();
        }
    }

    fn advance_buckets(&mut self, now: Instant) {
        let sec = now.saturating_duration_since(self.start).as_secs();
        if sec <= self.bucket_sec {
            return;
        }
        let diff = sec - self.bucket_sec;
        if diff as usize >= SERIES_SECONDS {
            self.buckets.clear();
            self.buckets
                .extend(std::iter::repeat_n(0u64, SERIES_SECONDS));
        } else {
            for _ in 0..diff {
                self.buckets.push_back(0);
                if self.buckets.len() > SERIES_SECONDS {
                    self.buckets.pop_front();
                }
            }
        }
        self.bucket_sec = sec;
    }

    fn record_bucket_bytes(&mut self, now: Instant, delta: u64) {
        self.advance_buckets(now);
        if let Some(current) = self.buckets.back_mut() {
            *current = current.saturating_add(delta);
            let current = *current;
            self.peak_bucket = self.peak_bucket.max(current);
        }
    }
}

pub struct Stats {
    inner: Mutex<Inner>,
    changes_tx: watch::Sender<u64>,
}

impl Default for Stats {
    fn default() -> Self {
        Self::new()
    }
}

impl Stats {
    pub fn new() -> Self {
        let (changes_tx, _) = watch::channel(0u64);
        Self {
            inner: Mutex::new(Inner::new()),
            changes_tx,
        }
    }

    /// A receiver that wakes whenever [`snapshot`](Self::snapshot) can report
    /// something different because of a mutation (`begin`, progress,
    /// `finish`/`finish_saved`/`cancel`, `reset`).
    ///
    /// The watched number is a wrapping change counter; it is bumped after the
    /// state lock is released, works outside a Tokio runtime and with no
    /// receivers. It does not tick on its own: `elapsed_secs` and `series`
    /// advance with wall time and `current_bps`/`speed_bps`/`eta_secs` decay as
    /// samples age, so a UI showing live rates keeps its own timer while
    /// transfers are active.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes_tx.subscribe()
    }

    /// Lock the inner state for a caller that needs access under the lock.
    /// Everything that changes observable state must go through [`edit`].
    ///
    /// [`edit`]: Self::edit
    fn with_inner<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut inner)
    }

    /// Run a mutation under the lock, then release the lock and bump the
    /// change counter. All mutators use this so no write can go unnoticed.
    fn edit<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let out = self.with_inner(f);
        self.changes_tx.send_modify(|n| *n = n.wrapping_add(1));
        out
    }

    pub fn snapshot(&self) -> StatsSnapshot {
        // A read API: it lazily advances the time-based buckets while holding
        // the lock, but must not bump the change counter (polling stays idle).
        self.with_inner(|inner| {
            let now = Instant::now();
            inner.advance_buckets(now);

            let elapsed_secs = now.saturating_duration_since(inner.start).as_secs_f64();
            let active_secs = inner.active_accum.as_secs_f64();

            let directions = TransferKind::ALL
                .iter()
                .map(|&kind| {
                    let counts = inner.directions[kind.index()];
                    DirectionStats {
                        kind,
                        files: counts.files,
                        bytes: counts.bytes,
                    }
                })
                .collect();

            let mut current_bps = 0.0;
            let active: Vec<ActiveTransferView> = inner
                .active
                .iter()
                .map(|a| {
                    let speed_bps = a.speed_at(now);
                    current_bps += speed_bps;
                    let elapsed = now.saturating_duration_since(a.began).as_secs_f64();
                    let (eta_secs, percent) = match a.total_bytes {
                        Some(total) => {
                            let percent = if total > 0 {
                                Some((a.done_bytes as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
                            } else {
                                Some(100.0)
                            };
                            let eta = if speed_bps > 0.0 {
                                Some(total.saturating_sub(a.done_bytes) as f64 / speed_bps)
                            } else {
                                None
                            };
                            (eta, percent)
                        }
                        None => (None, None),
                    };
                    ActiveTransferView {
                        id: a.id.clone(),
                        kind: a.kind,
                        name: a.name.clone(),
                        files: a.files,
                        done_bytes: a.done_bytes,
                        total_bytes: a.total_bytes,
                        speed_bps,
                        eta_secs,
                        percent,
                        elapsed_secs: elapsed,
                    }
                })
                .collect();

            let history = inner.history.iter().cloned().collect();
            let series = inner.buckets.iter().map(|&b| b as f64).collect();

            StatsSnapshot {
                elapsed_secs,
                total_files: inner.total_files,
                total_bytes: inner.total_bytes,
                files_per_sec: if active_secs > 0.0 {
                    inner.total_files as f64 / active_secs
                } else {
                    0.0
                },
                current_bps,
                average_bps: if active_secs > 0.0 {
                    inner.total_bytes as f64 / active_secs
                } else {
                    0.0
                },
                peak_bps: inner.peak_bucket as f64,
                directions,
                active,
                history,
                series,
            }
        })
    }

    pub fn reset(&self) {
        let now = Instant::now();
        self.edit(|inner| inner.reset(now));
    }

    pub fn begin(
        &self,
        id: impl Into<String>,
        kind: TransferKind,
        name: impl Into<String>,
        files: u64,
        total_bytes: Option<u64>,
    ) {
        let id = id.into();
        let name = name.into();
        let now = Instant::now();
        self.edit(|inner| {
            let transfer = ActiveTransfer {
                id: id.clone(),
                kind,
                name,
                files,
                done_bytes: 0,
                total_bytes,
                began: now,
                baseline_bytes: 0,
                samples: VecDeque::new(),
            };
            if let Some(existing) = inner.active.iter_mut().find(|a| a.id == id) {
                *existing = transfer;
            } else {
                inner.active.push(transfer);
            }
        });
    }

    pub fn add_bytes(&self, id: &str, delta: u64) {
        if delta == 0 {
            return;
        }
        let now = Instant::now();
        self.edit(|inner| {
            let Some(idx) = inner.active.iter().position(|a| a.id == id) else {
                return;
            };
            inner.record_bucket_bytes(now, delta);
            inner.touch_active(now);
            let active = &mut inner.active[idx];
            active.done_bytes = active.done_bytes.saturating_add(delta);
            active.record_sample(now);
        });
    }

    pub fn set_done(&self, id: &str, done_bytes: u64) {
        let now = Instant::now();
        self.edit(|inner| {
            let Some(idx) = inner.active.iter().position(|a| a.id == id) else {
                return;
            };
            let old = inner.active[idx].done_bytes;
            if done_bytes <= old {
                return;
            }
            let delta = done_bytes - old;
            inner.record_bucket_bytes(now, delta);
            inner.touch_active(now);
            let active = &mut inner.active[idx];
            active.done_bytes = done_bytes;
            active.record_sample(now);
        });
    }

    pub fn finish(&self, id: &str, ok: bool) {
        self.finish_with(id, ok, false, Vec::new());
    }

    /// Mark a transfer as successfully finished and record the absolute paths
    /// of the files it saved. Ignored (with empty paths) when `id` is unknown;
    /// failed and cancelled transfers never carry paths.
    pub fn finish_saved(&self, id: &str, paths: Vec<PathBuf>) {
        self.finish_with(id, true, false, paths);
    }

    /// Mark a transfer as cancelled (failed, but labelled separately from errors).
    pub fn cancel(&self, id: &str) {
        self.finish_with(id, false, true, Vec::new());
    }

    fn finish_with(&self, id: &str, ok: bool, cancelled: bool, paths: Vec<PathBuf>) {
        let paths = if ok { paths } else { Vec::new() };
        let now = Instant::now();
        self.edit(|inner| {
            let Some(idx) = inner.active.iter().position(|a| a.id == id) else {
                return;
            };
            let transfer = inner.active.remove(idx);
            let duration_secs = now.saturating_duration_since(transfer.began).as_secs_f64();
            let speed_denom = if duration_secs > 0.0 {
                duration_secs
            } else {
                f64::EPSILON
            };
            let speed_bps = if transfer.done_bytes > 0 {
                transfer.done_bytes as f64 / speed_denom
            } else {
                0.0
            };
            inner.close_active_gap(now);
            let bytes = transfer.done_bytes.saturating_sub(transfer.baseline_bytes);
            if ok {
                inner.total_files = inner.total_files.saturating_add(transfer.files);
                inner.total_bytes = inner.total_bytes.saturating_add(bytes);
                let direction = &mut inner.directions[transfer.kind.index()];
                direction.files = direction.files.saturating_add(transfer.files);
                direction.bytes = direction.bytes.saturating_add(bytes);
            }
            let finished_unix_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            inner.history.push_front(HistoryEntryView {
                id: transfer.id,
                kind: transfer.kind,
                name: transfer.name,
                files: transfer.files,
                bytes,
                duration_secs,
                speed_bps,
                ok,
                cancelled: cancelled && !ok,
                finished_unix_ms,
                paths,
            });
            while inner.history.len() > HISTORY_CAP {
                inner.history.pop_back();
            }
        });
    }
}

/// Keeps a transfer alive in [`Stats`] and records failure if it is dropped
/// before being explicitly finished.
pub(crate) struct TransferGuard {
    stats: Option<Arc<Stats>>,
    id: String,
    finished: bool,
}

impl TransferGuard {
    pub(crate) fn begin(
        stats: Option<Arc<Stats>>,
        id: String,
        kind: TransferKind,
        name: impl Into<String>,
        files: u64,
        total_bytes: Option<u64>,
    ) -> Self {
        if let Some(stats) = &stats {
            stats.begin(id.clone(), kind, name, files, total_bytes);
        }
        Self {
            stats,
            id,
            finished: false,
        }
    }

    pub(crate) fn add_bytes(&self, delta: u64) {
        if let Some(stats) = &self.stats {
            stats.add_bytes(&self.id, delta);
        }
    }

    pub(crate) fn finish(&mut self, ok: bool) {
        if self.finished {
            return;
        }
        if let Some(stats) = &self.stats {
            stats.finish(&self.id, ok);
        }
        self.finished = true;
    }

    pub(crate) fn finish_saved(&mut self, paths: Vec<PathBuf>) {
        if self.finished {
            return;
        }
        if let Some(stats) = &self.stats {
            stats.finish_saved(&self.id, paths);
        }
        self.finished = true;
    }
}

impl Drop for TransferGuard {
    fn drop(&mut self) {
        self.finish(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        let scale = a.abs().max(b.abs()).max(1.0);
        assert!(
            (a - b).abs() <= scale * 1e-9,
            "expected {a} to be approximately {b}"
        );
    }

    #[test]
    fn labels_are_human_readable() {
        assert_eq!(TransferKind::BrowserUpload.label(), "Browser upload");
        assert_eq!(TransferKind::BrowserDownload.label(), "Browser download");
        assert_eq!(TransferKind::QuickSend.label(), "Quick send");
        assert_eq!(TransferKind::QuickReceive.label(), "Quick receive");
    }

    #[test]
    fn transfer_lifecycle_moves_from_active_to_history() {
        let stats = Stats::new();
        stats.begin("t1", TransferKind::BrowserUpload, "photo.jpg", 1, Some(100));
        let mid = stats.snapshot();
        assert_eq!(mid.active.len(), 1);
        let active = &mid.active[0];
        assert_eq!(active.id, "t1");
        assert_eq!(active.kind, TransferKind::BrowserUpload);
        assert_eq!(active.name, "photo.jpg");
        assert_eq!(active.files, 1);
        assert_eq!(active.done_bytes, 0);
        assert_eq!(active.total_bytes, Some(100));
        assert_eq!(active.percent, Some(0.0));
        assert!(active.eta_secs.is_none());
        assert!(mid.history.is_empty());
        assert_eq!(mid.total_bytes, 0);
        assert_eq!(mid.total_files, 0);

        stats.add_bytes("t1", 40);
        let mid = stats.snapshot();
        // Bytes belong to the active transfer until it finishes successfully.
        assert_eq!(mid.total_bytes, 0);
        assert_eq!(mid.active[0].done_bytes, 40);
        assert_eq!(mid.active[0].percent, Some(40.0));
        assert_eq!(mid.total_files, 0);

        stats.finish("t1", true);
        let done = stats.snapshot();
        assert!(done.active.is_empty());
        assert_eq!(done.total_bytes, 40);
        assert_eq!(done.total_files, 1);
        assert_eq!(done.history.len(), 1);
        let entry = &done.history[0];
        assert_eq!(entry.id, "t1");
        assert_eq!(entry.kind, TransferKind::BrowserUpload);
        assert_eq!(entry.name, "photo.jpg");
        assert_eq!(entry.files, 1);
        assert_eq!(entry.bytes, 40);
        assert!(entry.ok);
        assert!(entry.duration_secs >= 0.0);
        assert!(entry.speed_bps > 0.0);
    }

    #[test]
    fn failed_finish_excludes_bytes_from_completed_totals() {
        let stats = Stats::new();
        stats.begin("u1", TransferKind::BrowserUpload, "a.bin", 1, None);
        stats.add_bytes("u1", 25);
        stats.finish("u1", false);
        stats.begin("u2", TransferKind::QuickReceive, "two", 3, None);
        stats.add_bytes("u2", 10);
        stats.finish("u2", true);

        let snap = stats.snapshot();
        assert_eq!(snap.total_bytes, 10);
        assert_eq!(snap.total_files, 3);
        assert_eq!(snap.history.len(), 2);
        assert_eq!(snap.history[0].id, "u2");
        assert!(snap.history[0].ok);
        assert_eq!(snap.history[1].id, "u1");
        assert!(!snap.history[1].ok);
        assert!(!snap.history[1].cancelled);
        assert_eq!(snap.history[1].bytes, 25);

        let upload = &snap.directions[0];
        assert_eq!(upload.bytes, 0);
        assert_eq!(upload.files, 0);
        let receive = &snap.directions[3];
        assert_eq!(receive.bytes, 10);
        assert_eq!(receive.files, 3);
    }

    #[test]
    fn finish_saved_records_paths_and_failures_keep_none() {
        let stats = Stats::new();
        let saved = PathBuf::from("/private/lanslice-secret/photo.jpg");
        stats.begin("s1", TransferKind::BrowserUpload, "photo.jpg", 1, Some(3));
        stats.add_bytes("s1", 3);
        stats.finish_saved("s1", vec![saved.clone()]);
        let snap = stats.snapshot();
        assert_eq!(snap.history.len(), 1);
        assert!(snap.history[0].ok);
        assert_eq!(snap.history[0].paths, vec![saved.clone()]);
        assert_eq!(snap.total_files, 1);

        stats.begin("f1", TransferKind::BrowserUpload, "failed.txt", 1, None);
        stats.finish("f1", false);
        stats.begin("c1", TransferKind::QuickReceive, "Phone", 1, None);
        stats.cancel("c1");

        let snap = stats.snapshot();
        assert_eq!(snap.history.len(), 3);
        assert_eq!(snap.history[0].id, "c1");
        assert!(snap.history[0].cancelled);
        assert!(snap.history[0].paths.is_empty());
        assert_eq!(snap.history[1].id, "f1");
        assert!(!snap.history[1].ok);
        assert!(snap.history[1].paths.is_empty());
        assert_eq!(snap.history[2].id, "s1");
        assert_eq!(snap.history[2].paths, vec![saved.clone()]);

        let json = serde_json::to_string(&snap).unwrap();
        assert!(!json.contains("\"paths\""), "{json}");
        assert!(!json.contains("lanslice-secret"), "{json}");
    }

    #[test]
    fn transfer_guard_finish_saved_records_paths() {
        let stats = Arc::new(Stats::new());
        let mut guard = TransferGuard::begin(
            Some(stats.clone()),
            "g".into(),
            TransferKind::BrowserUpload,
            "a.txt",
            1,
            Some(1),
        );
        guard.add_bytes(1);
        guard.finish_saved(vec![PathBuf::from("/private/share/a.txt")]);
        guard.finish(false);
        let snap = stats.snapshot();
        assert_eq!(snap.history.len(), 1);
        assert!(snap.history[0].ok);
        assert_eq!(
            snap.history[0].paths,
            vec![PathBuf::from("/private/share/a.txt")]
        );
    }

    #[test]
    fn cancel_records_cancelled_history_without_completed_counts() {
        let stats = Stats::new();
        stats.begin("c1", TransferKind::QuickSend, "Pixel 9", 2, Some(100));
        stats.set_done("c1", 35);
        stats.cancel("c1");
        let snap = stats.snapshot();
        assert_eq!(snap.total_files, 0);
        assert_eq!(snap.total_bytes, 0);
        assert_eq!(snap.directions[2].bytes, 0);
        assert_eq!(snap.history.len(), 1);
        assert!(snap.history[0].cancelled);
        assert!(!snap.history[0].ok);
        assert_eq!(snap.history[0].bytes, 35);
        cancel_finish_is_idempotent(&stats);
    }

    fn cancel_finish_is_idempotent(stats: &Stats) {
        stats.finish("c1", true);
        assert_eq!(stats.snapshot().history.len(), 1);
    }

    #[test]
    fn finish_is_idempotent_and_unknown_ids_are_noops() {
        let stats = Stats::new();
        stats.finish("missing", true);
        stats.add_bytes("missing", 100);
        stats.set_done("missing", 100);
        let snap = stats.snapshot();
        assert_eq!(snap.total_bytes, 0);
        assert_eq!(snap.total_files, 0);
        assert!(snap.active.is_empty());
        assert!(snap.history.is_empty());

        stats.begin("t", TransferKind::QuickSend, "file", 2, Some(10));
        stats.add_bytes("t", 10);
        stats.finish("t", true);
        stats.finish("t", true);
        stats.finish("t", false);
        let snap = stats.snapshot();
        assert_eq!(snap.total_files, 2);
        assert_eq!(snap.total_bytes, 10);
        assert_eq!(snap.history.len(), 1);
        assert!(snap.history[0].ok);
        assert_eq!(snap.directions[2].files, 2);
        assert_eq!(snap.directions[2].bytes, 10);
    }

    #[test]
    fn directions_always_appear_in_fixed_order() {
        let stats = Stats::new();
        let snap = stats.snapshot();
        let kinds: Vec<TransferKind> = snap.directions.iter().map(|d| d.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TransferKind::BrowserUpload,
                TransferKind::BrowserDownload,
                TransferKind::QuickSend,
                TransferKind::QuickReceive,
            ]
        );
        assert!(snap.directions.iter().all(|d| d.files == 0 && d.bytes == 0));

        let cases = [
            ("a", TransferKind::BrowserUpload, 1, 3),
            ("b", TransferKind::BrowserDownload, 2, 5),
            ("c", TransferKind::QuickSend, 3, 7),
            ("d", TransferKind::QuickReceive, 4, 11),
        ];
        for (id, kind, files, bytes) in cases {
            stats.begin(id, kind, id, files, None);
            stats.add_bytes(id, bytes);
            stats.finish(id, true);
        }
        let snap = stats.snapshot();
        for (i, (_, _, files, bytes)) in cases.iter().enumerate() {
            assert_eq!(snap.directions[i].files, *files);
            assert_eq!(snap.directions[i].bytes, *bytes);
        }
        assert_eq!(snap.total_files, 10);
        assert_eq!(snap.total_bytes, 26);
    }

    #[test]
    fn rates_and_series_are_positive_during_activity() {
        let stats = Stats::new();
        stats.begin("t", TransferKind::BrowserDownload, "big.bin", 1, Some(2048));
        stats.add_bytes("t", 512);
        std::thread::sleep(Duration::from_millis(3));
        stats.add_bytes("t", 512);
        let snap = stats.snapshot();
        assert!(
            snap.current_bps > 0.0,
            "current_bps was {}",
            snap.current_bps
        );
        // Completed bytes are still zero while the transfer is active.
        assert_eq!(snap.average_bps, 0.0);
        assert!(snap.peak_bps >= 512.0, "peak_bps was {}", snap.peak_bps);
        assert_eq!(snap.series.len(), 60);
        assert_eq!(*snap.series.last().unwrap(), 1024.0);
        stats.finish("t", true);
        let done = stats.snapshot();
        assert_eq!(done.total_bytes, 1024);
        assert!(done.average_bps > 0.0);
        assert!(done.files_per_sec > 0.0);
    }

    #[test]
    fn stalled_transfer_reports_zero_current_speed() {
        let stats = Stats::new();
        stats.begin("s", TransferKind::QuickSend, "Pixel", 1, Some(1000));
        stats.set_done("s", 10);
        std::thread::sleep(Duration::from_millis(3));
        stats.set_done("s", 20);
        stats.edit(|inner| {
            let old = Duration::from_secs(10);
            for a in &mut inner.active {
                for (t, _) in &mut a.samples {
                    *t = t.checked_sub(old).unwrap_or(*t);
                }
            }
        });
        let snap = stats.snapshot();
        assert_eq!(snap.current_bps, 0.0);
        assert!(snap.active[0].speed_bps == 0.0);
    }

    #[test]
    fn overall_eta_sums_known_remaining_bytes() {
        let stats = Stats::new();
        assert!(stats.snapshot().overall_eta_secs().is_none());

        let pace = |id: &str, total: Option<u64>| {
            stats.begin(id, TransferKind::QuickSend, id, 1, total);
            stats.add_bytes(id, 50);
            std::thread::sleep(Duration::from_millis(3));
            stats.add_bytes(id, 50);
        };

        pace("a", Some(1000));
        let snap = stats.snapshot();
        assert!(snap.current_bps > 0.0);
        approx(
            snap.overall_eta_secs().expect("eta should be available"),
            900.0 / snap.current_bps,
        );

        pace("b", Some(500));
        let snap = stats.snapshot();
        let expected = (900.0 + 400.0) / snap.current_bps;
        let eta = snap.overall_eta_secs().expect("eta should be available");
        approx(eta, expected);

        // Unknown-size transfers do not contribute remaining bytes but still
        // count toward current_bps.
        pace("c", None);
        let snap = stats.snapshot();
        approx(
            snap.overall_eta_secs().expect("eta should be available"),
            1300.0 / snap.current_bps,
        );

        // No active transfer with a known total means no ETA.
        stats.finish("a", true);
        stats.finish("b", true);
        assert!(stats.snapshot().overall_eta_secs().is_none());
    }

    #[test]
    fn set_done_tracks_delta_once_and_ignores_regressions() {
        let stats = Stats::new();
        stats.begin("t", TransferKind::QuickReceive, "f", 1, Some(100));
        stats.set_done("t", 30);
        stats.set_done("t", 30);
        stats.set_done("t", 10);
        stats.set_done("t", 80);
        let snap = stats.snapshot();
        assert_eq!(snap.active[0].done_bytes, 80);
        assert_eq!(snap.active[0].percent, Some(80.0));
        assert_eq!(snap.peak_bps, 80.0);
        assert_eq!(snap.total_bytes, 0);
        stats.finish("t", true);
        let snap = stats.snapshot();
        assert_eq!(snap.total_bytes, 80);
        assert_eq!(snap.directions[3].bytes, 80);
    }

    #[test]
    fn reset_clears_all_state_and_restarts_clock() {
        let stats = Stats::new();
        stats.begin("t", TransferKind::BrowserUpload, "a", 1, Some(10));
        stats.add_bytes("t", 10);
        stats.finish("t", true);
        stats.begin("u", TransferKind::QuickSend, "b", 1, Some(100));
        stats.add_bytes("u", 4);
        std::thread::sleep(Duration::from_millis(3));
        stats.reset();
        let snap = stats.snapshot();
        assert_eq!(snap.total_files, 0);
        assert_eq!(snap.total_bytes, 0);
        assert_eq!(snap.files_per_sec, 0.0);
        assert_eq!(snap.current_bps, 0.0);
        assert_eq!(snap.average_bps, 0.0);
        assert_eq!(snap.peak_bps, 0.0);
        assert_eq!(snap.directions.len(), 4);
        assert!(snap.directions.iter().all(|d| d.files == 0 && d.bytes == 0));
        // In-flight transfers survive the reset with a rebased byte count.
        assert_eq!(snap.active.len(), 1);
        assert_eq!(snap.active[0].id, "u");
        assert_eq!(snap.active[0].done_bytes, 4);
        assert!(snap.history.is_empty());
        assert_eq!(snap.series.len(), 60);
        assert!(snap.series.iter().all(|&v| v == 0.0));
        assert!(snap.elapsed_secs >= 0.0 && snap.elapsed_secs < 1.0);

        stats.add_bytes("u", 6);
        stats.finish("u", true);
        let done = stats.snapshot();
        assert_eq!(done.total_files, 1);
        assert_eq!(done.total_bytes, 6);
        assert_eq!(done.history[0].bytes, 6);
    }

    fn assert_bumped(changes: &mut tokio::sync::watch::Receiver<u64>, last: &mut u64, what: &str) {
        assert!(changes.has_changed().unwrap(), "{what} should bump changes");
        let now = *changes.borrow_and_update();
        assert!(now > *last, "{what}: {now} should exceed {}", *last);
        *last = now;
    }

    fn assert_not_bumped(changes: &mut tokio::sync::watch::Receiver<u64>, last: u64, what: &str) {
        assert!(
            !changes.has_changed().unwrap(),
            "{what} should not bump changes"
        );
        assert_eq!(*changes.borrow(), last);
    }

    #[test]
    fn changes_bump_on_every_mutation_and_not_on_reads() {
        // These tests run outside a Tokio runtime.
        let stats = Stats::new();
        let mut changes = stats.changes();
        let mut last = *changes.borrow_and_update();

        let _ = stats.snapshot();
        let _ = stats.changes();
        assert_not_bumped(&mut changes, last, "snapshot/changes");

        stats.begin("t", TransferKind::BrowserUpload, "a", 1, Some(10));
        assert_bumped(&mut changes, &mut last, "begin");
        stats.add_bytes("t", 4);
        assert_bumped(&mut changes, &mut last, "add_bytes");
        stats.set_done("t", 9);
        assert_bumped(&mut changes, &mut last, "set_done");
        stats.finish_saved("t", vec![PathBuf::from("/private/a")]);
        assert_bumped(&mut changes, &mut last, "finish_saved");

        stats.begin("u", TransferKind::QuickSend, "b", 1, Some(5));
        assert_bumped(&mut changes, &mut last, "begin");
        stats.cancel("u");
        assert_bumped(&mut changes, &mut last, "cancel");

        stats.begin("v", TransferKind::BrowserDownload, "c", 1, None);
        assert_bumped(&mut changes, &mut last, "begin");
        stats.finish("v", false);
        assert_bumped(&mut changes, &mut last, "finish");

        stats.reset();
        assert_bumped(&mut changes, &mut last, "reset");

        let _ = stats.snapshot();
        assert_not_bumped(&mut changes, last, "snapshot");
    }

    #[test]
    fn changes_work_without_receivers_and_report_latest_count() {
        let stats = Stats::new();
        stats.begin("t", TransferKind::QuickSend, "Pixel", 1, Some(10));
        stats.add_bytes("t", 10);
        stats.finish("t", true);

        let mut changes = stats.changes();
        let mut last = *changes.borrow_and_update();
        assert_eq!(last, 3);
        stats.begin("later", TransferKind::QuickSend, "Pixel", 1, Some(1));
        assert_bumped(&mut changes, &mut last, "mutation after subscribe");
    }
}
