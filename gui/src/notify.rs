//! System notifications for incoming and received files.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::time::Instant;

use lanslice::quick::IncomingRequestView;
use lanslice::stats::{ActiveTransferView, HistoryEntryView, StatsSnapshot, TransferKind};
use lanslice::util::{ellipsize, human_size};

/// One change to make in Notification Center.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// A request waits for approval (Accept/Decline buttons).
    Approval {
        request: String,
        title: String,
        body: String,
    },
    /// Informational; clicking it opens the app or reveals saved files.
    Info {
        id: String,
        title: String,
        body: String,
        /// Key into [`Tracker::paths_for`]; Some marks a received notification.
        reveal: Option<String>,
    },
    /// Withdraw the approval notification for this request id.
    Withdraw { request: String },
}

impl Op {
    /// Id the transfer card tracks, when an op belongs to one.
    pub fn subject(&self) -> Option<&str> {
        match self {
            Op::Approval { request, .. } | Op::Withdraw { request } => Some(request),
            Op::Info { id, .. } => {
                if let Some(rest) = id.strip_prefix("transfer:") {
                    Some(rest)
                } else if id.starts_with("received-browser:") {
                    Some(crate::card::BROWSER)
                } else {
                    None
                }
            }
        }
    }
}

/// What a click on one of our notifications asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickAction {
    Accept(String),
    Decline(String),
    Open,
    Reveal(String),
}

const INFO_KIND: &str = "kind";
const INFO_REQUEST: &str = "request";
const INFO_REVEAL: &str = "reveal";
const KIND_APPROVAL: &str = "approval";
const KIND_RECEIVED: &str = "received";
const KIND_INFO: &str = "info";
const ACTION_ACCEPT: &str = "accept";
const ACTION_DECLINE: &str = "decline";
const NOTIFICATION_GROUP: &str = "lanslice";

const MAX_NAME_CHARS: usize = 60;
const MAX_FILE_NAME_CHARS: usize = 40;
const MAX_PIN_CHARS: usize = 24;
const MAX_LISTED_FILES: usize = 3;
const MAX_REMEMBERED_PATHS: usize = 200;

#[derive(Debug, Default)]
struct QueuedMemory {
    /// We observed a live QuickReceive for this queued request with bytes moved.
    active_with_bytes: bool,
    /// Consecutive polls where the id is absent from incoming, active and history.
    misses: u8,
}

/// Turns successive backend snapshots into notification changes.
#[derive(Debug, Default)]
pub struct Tracker {
    initialized: bool,
    /// Current queue content last posted, plus ids removed this diff.
    queued: BTreeMap<String, IncomingRequestView>,
    /// Requests seen in the approval queue during their current transfer.
    ever_queued: BTreeMap<String, QueuedMemory>,
    /// Active QuickReceives already announced as auto-accepted.
    announced_active: BTreeSet<String>,
    /// Zero-byte active QuickReceives seen on the previous diff only.
    active_candidates: BTreeSet<String>,
    /// History entries already handled, keyed by `(id, finished_unix_ms)`.
    seen_history: BTreeSet<(String, u64)>,
    /// Saved paths per reveal key, oldest first, bounded in memory.
    saved_paths: VecDeque<(String, Vec<PathBuf>)>,
}

impl Tracker {
    /// Compare with the previous call. Keep calling it while notifications are
    /// off so enabling them never replays old transfers.
    pub fn diff(&mut self, incoming: &[IncomingRequestView], stats: &StatsSnapshot) -> Vec<Op> {
        let mut ops = Vec::new();
        self.diff_incoming(incoming, &mut ops);
        let current_active_quick = self.diff_active(stats, &mut ops);
        self.diff_history(stats, &mut ops);
        self.prune(stats, &current_active_quick);
        ops
    }

    /// Saved paths notified under `key`; empty when unknown.
    pub fn paths_for(&self, key: &str) -> Vec<PathBuf> {
        self.saved_paths
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, paths)| paths.clone())
            .unwrap_or_default()
    }

    /// Whether another diff tick is needed to finish a rule counted in polls:
    /// a zero-byte auto-accept candidate, or an abandoned queued id waiting
    /// to be pruned.
    pub fn needs_followup(&self) -> bool {
        !self.active_candidates.is_empty()
            || self.ever_queued.values().any(|memory| memory.misses > 0)
    }

    /// Notifications have no wall-clock deadlines; sync-counted follow-ups
    /// are reported by [`Self::needs_followup`].
    pub fn next_deadline(&self, _now: Instant) -> Option<Instant> {
        None
    }

    fn remember_paths(&mut self, key: String, paths: Vec<PathBuf>) {
        if let Some(pos) = self.saved_paths.iter().position(|(k, _)| *k == key) {
            self.saved_paths.remove(pos);
        }
        self.saved_paths.push_back((key, paths));
        while self.saved_paths.len() > MAX_REMEMBERED_PATHS {
            self.saved_paths.pop_front();
        }
    }

    fn diff_incoming(&mut self, incoming: &[IncomingRequestView], ops: &mut Vec<Op>) {
        let mut current = BTreeMap::new();
        for request in incoming {
            current.insert(request.id.clone(), request.clone());
        }

        for (id, previous) in &self.queued {
            match current.get(id) {
                None => ops.push(Op::Withdraw {
                    request: id.clone(),
                }),
                Some(now) if now != previous => ops.push(approval_op(now)),
                Some(_) => {}
            }
        }

        for (id, request) in &current {
            let was_queued = self.queued.contains_key(id);
            if !was_queued {
                ops.push(approval_op(request));
            }
            let memory = self.ever_queued.entry(id.clone()).or_default();
            if !was_queued {
                memory.active_with_bytes = false;
            }
            memory.misses = 0;
            self.active_candidates.remove(id);
        }

        self.queued = current;
    }

    fn diff_active(&mut self, stats: &StatsSnapshot, ops: &mut Vec<Op>) -> BTreeSet<String> {
        let previous_candidates = std::mem::take(&mut self.active_candidates);
        let mut next_candidates = BTreeSet::new();
        let mut current_active_quick = BTreeSet::new();

        for transfer in &stats.active {
            if transfer.kind != TransferKind::QuickReceive {
                continue;
            }
            let id = &transfer.id;
            current_active_quick.insert(id.clone());

            if let Some(memory) = self.ever_queued.get_mut(id) {
                // A request that needed approval is never announced as auto-accepted.
                if transfer.done_bytes > 0 {
                    memory.active_with_bytes = true;
                }
                continue;
            }
            if self.announced_active.contains(id) {
                continue;
            }
            if transfer.done_bytes > 0 || previous_candidates.contains(id) {
                ops.push(auto_accepted_op(transfer));
                self.announced_active.insert(id.clone());
            } else {
                next_candidates.insert(id.clone());
            }
        }

        self.active_candidates = next_candidates;
        self.announced_active
            .retain(|id| current_active_quick.contains(id));
        current_active_quick
    }

    fn diff_history(&mut self, stats: &StatsSnapshot, ops: &mut Vec<Op>) {
        let present: BTreeSet<(String, u64)> = stats
            .history
            .iter()
            .map(|entry| (entry.id.clone(), entry.finished_unix_ms))
            .collect();

        if !self.initialized {
            self.seen_history = present;
            self.initialized = true;
            return;
        }

        // Bound memory to entries still present in the capped history.
        self.seen_history.retain(|key| present.contains(key));

        let mut browser_uploads = Vec::new();
        for entry in &stats.history {
            let key = (entry.id.clone(), entry.finished_unix_ms);
            if self.seen_history.contains(&key) {
                continue;
            }
            self.seen_history.insert(key);

            match entry.kind {
                TransferKind::QuickReceive if entry.ok => {
                    let key = format!(
                        "{}:{}",
                        transfer_notification_id(&entry.id),
                        entry.finished_unix_ms
                    );
                    self.remember_paths(key.clone(), entry.paths.clone());
                    ops.push(received_quick_op(entry, key));
                }
                TransferKind::QuickReceive if !entry.cancelled => {
                    let was_queued = self.ever_queued.get(&entry.id);
                    let active_with_bytes =
                        was_queued.is_some_and(|memory| memory.active_with_bytes);
                    let declined = was_queued.is_some() && !active_with_bytes && entry.bytes == 0;
                    if !declined {
                        ops.push(failed_quick_op(entry));
                    }
                }
                TransferKind::BrowserUpload if entry.ok => {
                    browser_uploads.push(entry);
                }
                _ => {}
            }
        }

        if !browser_uploads.is_empty() {
            let key = browser_notification_id(&browser_uploads);
            let paths = browser_uploads
                .iter()
                .flat_map(|entry| entry.paths.iter().cloned())
                .collect();
            self.remember_paths(key.clone(), paths);
            ops.push(browser_received_op(&browser_uploads, key));
        }
    }

    fn prune(&mut self, stats: &StatsSnapshot, active_quick: &BTreeSet<String>) {
        let history_ids: BTreeSet<&str> = stats.history.iter().map(|e| e.id.as_str()).collect();
        let mut remove = Vec::new();
        for (id, memory) in &mut self.ever_queued {
            if self.queued.contains_key(id) || active_quick.contains(id) {
                memory.misses = 0;
            } else if history_ids.contains(id.as_str()) {
                remove.push(id.clone());
            } else {
                memory.misses = memory.misses.saturating_add(1);
                if memory.misses > 2 {
                    remove.push(id.clone());
                }
            }
        }
        for id in remove {
            self.ever_queued.remove(&id);
        }
    }
}

fn approval_op(request: &IncomingRequestView) -> Op {
    let sender = sanitize_name(&request.from);
    let count = request.files.len() as u64;
    let what = if count == 0 {
        "data".to_string()
    } else {
        plural_files(count)
    };
    let title = format!("{sender} wants to send {what}");

    let names = file_names(
        request.files.iter().map(String::as_str),
        request.files.len(),
    );
    let size = human_size(request.total_bytes);
    let details = if names.is_empty() {
        size
    } else {
        format!("{names} · {size}")
    };
    let body = match request.pin.as_deref() {
        Some(pin) => {
            let pin = sanitize_label(pin, MAX_PIN_CHARS);
            if pin.is_empty() {
                details
            } else {
                format!("PIN {pin}\n{details}")
            }
        }
        None => details,
    };

    Op::Approval {
        request: request.id.clone(),
        title,
        body,
    }
}

fn auto_accepted_op(transfer: &ActiveTransferView) -> Op {
    let sender = sanitize_name(&transfer.name);
    let count = transfer.files.max(1);
    let title = format!("Receiving {} from {sender}", plural_files(count));
    let body = match transfer.total_bytes {
        Some(total) if total > 0 => human_size(total),
        _ => "Quick Share receive in progress".to_string(),
    };
    Op::Info {
        id: transfer_notification_id(&transfer.id),
        title,
        body,
        reveal: None,
    }
}

fn received_quick_op(entry: &HistoryEntryView, key: String) -> Op {
    let sender = sanitize_name(&entry.name);
    let count = entry.files.max(1);
    Op::Info {
        id: transfer_notification_id(&entry.id),
        title: format!("Received {} from {sender}", plural_files(count)),
        body: human_size(entry.bytes),
        reveal: Some(key),
    }
}

fn failed_quick_op(entry: &HistoryEntryView) -> Op {
    let sender = sanitize_name(&entry.name);
    let count = entry.files.max(1);
    Op::Info {
        id: transfer_notification_id(&entry.id),
        title: format!("Transfer from {sender} did not finish"),
        body: format!("{} could not be received", plural_files(count)),
        reveal: None,
    }
}

fn browser_notification_id(entries: &[&HistoryEntryView]) -> String {
    let first = entries[0];
    format!(
        "received-browser:{}:{}:{}",
        first.id,
        first.finished_unix_ms,
        entries.len()
    )
}

fn browser_received_op(entries: &[&HistoryEntryView], key: String) -> Op {
    let total_bytes = entries.iter().map(|entry| entry.bytes).sum();
    let names = file_names(
        entries.iter().map(|entry| entry.name.as_str()),
        entries.len(),
    );
    let body = if names.is_empty() {
        human_size(total_bytes)
    } else {
        format!("{names} · {}", human_size(total_bytes))
    };
    Op::Info {
        id: browser_notification_id(entries),
        title: format!(
            "Received {} from the browser",
            plural_files(entries.len() as u64)
        ),
        body,
        reveal: Some(key),
    }
}

pub(crate) fn plural_files(count: u64) -> String {
    if count == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    }
}

pub(crate) fn file_names<'a>(names: impl Iterator<Item = &'a str>, total: usize) -> String {
    let mut shown = Vec::new();
    for name in names.take(MAX_LISTED_FILES) {
        let clean = sanitize_label(name, MAX_FILE_NAME_CHARS);
        if !clean.is_empty() {
            shown.push(clean);
        }
    }
    let mut summary = shown.join(", ");
    if total > MAX_LISTED_FILES {
        if !summary.is_empty() {
            summary.push_str(", ");
        }
        summary.push_str(&format!("and {} more", total - MAX_LISTED_FILES));
    }
    summary
}

pub(crate) fn sanitize_name(raw: &str) -> String {
    let clean = sanitize_label(raw, MAX_NAME_CHARS);
    if clean.is_empty() {
        "Unknown device".to_string()
    } else {
        clean
    }
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

pub(crate) fn sanitize_label(raw: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for c in raw.chars() {
        if is_bidi_control(c) {
            continue;
        }
        if c.is_control() {
            if c.is_whitespace() {
                cleaned.push(' ');
            }
            continue;
        }
        cleaned.push(c);
    }
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    ellipsize(&collapsed, max_chars)
}

fn approval_notification_id(request: &str) -> String {
    format!("approval:{request}")
}

fn transfer_notification_id(id: &str) -> String {
    format!("transfer:{id}")
}

/// Apply `ops` through the OS. Ops `covered` by the card post silently.
pub fn apply(ops: &[Op], covered: impl Fn(&str) -> bool) {
    if cfg!(test) || rune::is_headless() {
        return;
    }
    for op in ops {
        let silent = op.subject().is_some_and(&covered);
        match op {
            Op::Approval {
                request,
                title,
                body,
            } => {
                let mut notification = rune_notify::Notification::new(
                    approval_notification_id(request),
                    title.clone(),
                )
                .body(body.clone())
                .info(INFO_KIND, KIND_APPROVAL)
                .info(INFO_REQUEST, request.clone())
                .action(ACTION_ACCEPT, "Accept")
                .action(ACTION_DECLINE, "Decline")
                .sound(!silent)
                .group(NOTIFICATION_GROUP);
                if silent {
                    notification = notification.urgency(rune_notify::Urgency::Low);
                }
                let _ = rune_notify::post(&notification);
            }
            Op::Info {
                id,
                title,
                body,
                reveal,
            } => {
                let kind = if reveal.is_some() {
                    KIND_RECEIVED
                } else {
                    KIND_INFO
                };
                let mut notification = rune_notify::Notification::new(id.clone(), title.clone())
                    .body(body.clone())
                    .info(INFO_KIND, kind)
                    .sound(!silent)
                    .group(NOTIFICATION_GROUP);
                if let Some(key) = reveal {
                    notification = notification.info(INFO_REVEAL, key.clone());
                }
                if silent {
                    notification = notification.urgency(rune_notify::Urgency::Low);
                }
                let _ = rune_notify::post(&notification);
            }
            Op::Withdraw { request } => {
                let id = approval_notification_id(request);
                rune_notify::remove(&[&id]);
            }
        }
    }
}

/// Map an OS click to an action. Anything unrecognised is `Open`.
pub fn parse_click(click: &rune_notify::Click) -> ClickAction {
    let kind = click.get(INFO_KIND);
    let action = click.action();
    if kind == Some(KIND_APPROVAL) {
        if let Some(request) = click.get(INFO_REQUEST).filter(|r| !r.is_empty()) {
            match action {
                Some(ACTION_ACCEPT) => return ClickAction::Accept(request.to_string()),
                Some(ACTION_DECLINE) => return ClickAction::Decline(request.to_string()),
                _ => {}
            }
        }
        return ClickAction::Open;
    }
    if action.is_none() && kind == Some(KIND_RECEIVED) {
        return ClickAction::Reveal(click.get(INFO_REVEAL).unwrap_or("").to_string());
    }
    ClickAction::Open
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanslice::stats::StatsSnapshot;

    fn incoming(id: &str) -> IncomingRequestView {
        IncomingRequestView {
            id: id.to_string(),
            from: "Pixel 9".to_string(),
            files: vec!["photo.jpg".into(), "clip.mp4".into(), "notes.txt".into()],
            total_bytes: 1536,
            pin: Some("1234".to_string()),
        }
    }

    fn active(id: &str, done_bytes: u64) -> ActiveTransferView {
        ActiveTransferView {
            id: id.to_string(),
            kind: TransferKind::QuickReceive,
            name: "Pixel 9".to_string(),
            files: 3,
            done_bytes,
            total_bytes: Some(3072),
            speed_bps: 0.0,
            eta_secs: None,
            percent: None,
            elapsed_secs: 0.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn history(
        id: &str,
        kind: TransferKind,
        name: &str,
        files: u64,
        bytes: u64,
        ok: bool,
        cancelled: bool,
        finished: u64,
    ) -> HistoryEntryView {
        HistoryEntryView {
            id: id.to_string(),
            kind,
            name: name.to_string(),
            files,
            bytes,
            duration_secs: 1.0,
            speed_bps: 1.0,
            ok,
            cancelled,
            finished_unix_ms: finished,
            paths: Vec::new(),
        }
    }

    fn stats(active: Vec<ActiveTransferView>, history: Vec<HistoryEntryView>) -> StatsSnapshot {
        StatsSnapshot {
            active,
            history,
            ..StatsSnapshot::default()
        }
    }

    #[test]
    fn new_incoming_queues_approval_with_details_and_pin() {
        let mut tracker = Tracker::default();
        let request = incoming("req-1");
        let ops = tracker.diff(&[request], &stats(vec![], vec![]));
        assert_eq!(ops.len(), 1);
        let Op::Approval {
            request: id,
            title,
            body,
        } = &ops[0]
        else {
            panic!("expected approval, got {:?}", ops[0]);
        };
        assert_eq!(id, "req-1");
        assert_eq!(title, "Pixel 9 wants to send 3 files");
        assert_eq!(body.lines().next(), Some("PIN 1234"));
        assert!(body.contains("photo.jpg"));
        assert!(body.contains("clip.mp4"));
        assert!(body.contains("notes.txt"));
        assert!(body.contains("1.5 KB"));
    }

    #[test]
    fn unchanged_queue_is_not_reposted() {
        let mut tracker = Tracker::default();
        let request = incoming("req-1");
        assert_eq!(
            tracker
                .diff(std::slice::from_ref(&request), &stats(vec![], vec![]))
                .len(),
            1
        );
        assert!(tracker.diff(&[request], &stats(vec![], vec![])).is_empty());
    }

    #[test]
    fn changed_queue_content_is_posted_again() {
        let mut tracker = Tracker::default();
        let request = incoming("req-1");
        assert_eq!(
            tracker
                .diff(std::slice::from_ref(&request), &stats(vec![], vec![]))
                .len(),
            1
        );

        let mut changed = request;
        changed.from = "Pixel 10".into();
        changed.pin = None;
        let ops = tracker.diff(&[changed], &stats(vec![], vec![]));
        assert_eq!(ops.len(), 1);
        let Op::Approval { title, body, .. } = &ops[0] else {
            panic!("expected approval");
        };
        assert!(title.starts_with("Pixel 10"));
        assert!(!body.contains("PIN"));
    }

    #[test]
    fn leaving_queue_withdraws_approval() {
        let mut tracker = Tracker::default();
        let request = incoming("req-1");
        assert_eq!(tracker.diff(&[request], &stats(vec![], vec![])).len(), 1);
        let ops = tracker.diff(&[], &stats(vec![], vec![]));
        assert_eq!(
            ops,
            vec![Op::Withdraw {
                request: "req-1".to_string()
            }]
        );
        // Withdrawn once; staying gone emits nothing.
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
    }

    #[test]
    fn approval_lists_first_files_then_remaining_count() {
        let mut tracker = Tracker::default();
        let mut request = incoming("req-1");
        request.files = (0..8).map(|i| format!("file-{i}.bin")).collect();
        let ops = tracker.diff(&[request], &stats(vec![], vec![]));
        let Op::Approval { body, .. } = &ops[0] else {
            panic!("expected approval");
        };
        assert!(body.contains("file-0.bin"));
        assert!(body.contains("file-2.bin"));
        assert!(!body.contains("file-3.bin"));
        assert!(body.contains("and 5 more"));
    }

    #[test]
    fn auto_accepted_with_bytes_announces_once() {
        let mut tracker = Tracker::default();
        let snap = stats(vec![active("auto-1", 10)], vec![]);
        let ops = tracker.diff(&[], &snap);
        assert_eq!(ops.len(), 1);
        let Op::Info {
            id,
            title,
            body,
            reveal,
        } = &ops[0]
        else {
            panic!("expected info, got {:?}", ops[0]);
        };
        assert_eq!(id, "transfer:auto-1");
        assert_eq!(title, "Receiving 3 files from Pixel 9");
        assert_eq!(body, "3.0 KB");
        assert!(reveal.is_none());
        assert!(tracker.diff(&[], &snap).is_empty());
    }

    #[test]
    fn auto_accepted_zero_byte_race_waits_for_second_diff() {
        let mut tracker = Tracker::default();
        let snap = stats(vec![active("auto-1", 0)], vec![]);
        assert!(tracker.diff(&[], &snap).is_empty());
        let ops = tracker.diff(&[], &snap);
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::Info { .. }));
        assert!(tracker.diff(&[], &snap).is_empty());
    }

    #[test]
    fn zero_byte_race_does_not_announce_when_request_becomes_queued() {
        let mut tracker = Tracker::default();
        let active_snap = stats(vec![active("req-1", 0)], vec![]);
        let request = incoming("req-1");
        // First diff sees a zero-byte active transfer without a queued request.
        assert!(tracker.diff(&[], &active_snap).is_empty());
        // The approval queue catches up before the second consecutive diff.
        let ops = tracker.diff(std::slice::from_ref(&request), &active_snap);
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::Approval { .. }));
        // Even after leaving the queue, this id is never announced as auto-accepted.
        let ops = tracker.diff(&[], &active_snap);
        assert_eq!(
            ops,
            vec![Op::Withdraw {
                request: "req-1".to_string()
            }]
        );
        assert!(tracker
            .diff(&[], &stats(vec![active("req-1", 0)], vec![]))
            .iter()
            .all(|op| !matches!(op, Op::Info { .. })));
    }

    #[test]
    fn zero_byte_race_disappearing_before_second_diff_announces_nothing() {
        let mut tracker = Tracker::default();
        assert!(tracker
            .diff(&[], &stats(vec![active("auto-1", 0)], vec![]))
            .is_empty());
        let ops = tracker.diff(&[], &stats(vec![], vec![]));
        assert!(ops.is_empty());
        // If it returns later at zero bytes it starts the two-diff wait again.
        assert!(tracker
            .diff(&[], &stats(vec![active("auto-1", 0)], vec![]))
            .is_empty());
    }

    #[test]
    fn queued_request_is_never_announced_as_auto_accepted() {
        let mut tracker = Tracker::default();
        assert_eq!(
            tracker
                .diff(&[incoming("req-1")], &stats(vec![], vec![]))
                .len(),
            1
        );
        let ops = tracker.diff(&[], &stats(vec![active("req-1", 0)], vec![]));
        assert_eq!(
            ops,
            vec![Op::Withdraw {
                request: "req-1".to_string()
            }]
        );
        for _ in 0..3 {
            assert!(tracker
                .diff(&[], &stats(vec![active("req-1", 0)], vec![]))
                .is_empty());
        }
        assert!(tracker
            .diff(&[], &stats(vec![active("req-1", 50)], vec![]))
            .is_empty());
    }

    #[test]
    fn first_diff_marks_existing_history_seen() {
        let mut tracker = Tracker::default();
        let old = history(
            "old",
            TransferKind::QuickReceive,
            "Pixel 9",
            2,
            2048,
            true,
            false,
            100,
        );
        let snap = stats(vec![], vec![old]);
        assert!(tracker.diff(&[], &snap).is_empty());
        // The same entry in later snapshots stays ignored.
        assert!(tracker.diff(&[], &snap).is_empty());
    }

    #[test]
    fn received_quick_share_history_announces_with_reveal() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let entry = history(
            "recv-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            4096,
            true,
            false,
            101,
        );
        let snap = stats(vec![], vec![entry]);
        let ops = tracker.diff(&[], &snap);
        assert_eq!(ops.len(), 1);
        let Op::Info {
            id,
            title,
            body,
            reveal,
        } = &ops[0]
        else {
            panic!("expected info");
        };
        assert_eq!(id, "transfer:recv-1");
        assert_eq!(title, "Received 3 files from Pixel 9");
        assert_eq!(body, "4.0 KB");
        assert!(reveal.is_some());
        assert!(tracker.diff(&[], &snap).is_empty());
    }

    #[test]
    fn one_quick_receive_transfer_reuses_one_notification_id() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let ops = tracker.diff(&[], &stats(vec![active("recv-1", 100)], vec![]));
        let Op::Info {
            id: receiving_id,
            reveal: None,
            ..
        } = &ops[0]
        else {
            panic!("expected receiving info");
        };
        let received = history(
            "recv-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            4096,
            true,
            false,
            102,
        );
        let ops = tracker.diff(&[], &stats(vec![], vec![received]));
        let Op::Info {
            id: received_id,
            reveal: Some(_),
            ..
        } = &ops[0]
        else {
            panic!("expected received info");
        };
        assert_eq!(receiving_id, "transfer:recv-1");
        assert_eq!(received_id, "transfer:recv-1");
    }

    #[test]
    fn browser_uploads_in_one_diff_combine_into_one_notification() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let a = history(
            "up-1",
            TransferKind::BrowserUpload,
            "a.jpg",
            1,
            1536,
            true,
            false,
            201,
        );
        let b = history(
            "up-2",
            TransferKind::BrowserUpload,
            "b.pdf",
            1,
            2048,
            true,
            false,
            200,
        );
        let snap = stats(vec![], vec![a, b]);
        let ops = tracker.diff(&[], &snap);
        assert_eq!(ops.len(), 1);
        let Op::Info {
            title,
            body,
            reveal,
            ..
        } = &ops[0]
        else {
            panic!("expected info");
        };
        assert_eq!(title, "Received 2 files from the browser");
        assert!(body.contains("a.jpg"));
        assert!(body.contains("b.pdf"));
        assert!(body.contains("3.5 KB"));
        assert!(reveal.is_some());
        assert!(tracker.diff(&[], &snap).is_empty());
    }

    #[test]
    fn failed_quick_share_notifies_when_not_cancelled() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let failed = history(
            "recv-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            2,
            100,
            false,
            false,
            301,
        );
        let ops = tracker.diff(&[], &stats(vec![], vec![failed]));
        assert_eq!(ops.len(), 1);
        let Op::Info {
            title,
            body,
            reveal,
            ..
        } = &ops[0]
        else {
            panic!("expected info");
        };
        assert!(title.contains("did not finish"));
        assert!(title.contains("Pixel 9"));
        assert!(body.contains("2 files"));
        assert!(reveal.is_none());
        let Op::Info { id, .. } = &ops[0] else {
            unreachable!();
        };
        assert_eq!(id, "transfer:recv-1");
    }

    #[test]
    fn cancelled_sends_downloads_and_failed_uploads_notify_nothing() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let entries = vec![
            history(
                "c1",
                TransferKind::QuickReceive,
                "Pixel 9",
                1,
                10,
                false,
                true,
                401,
            ),
            history(
                "s1",
                TransferKind::QuickSend,
                "Pixel 9",
                1,
                10,
                true,
                false,
                402,
            ),
            history(
                "s2",
                TransferKind::QuickSend,
                "Pixel 9",
                1,
                10,
                false,
                false,
                403,
            ),
            history(
                "d1",
                TransferKind::BrowserDownload,
                "file.bin",
                1,
                10,
                true,
                false,
                404,
            ),
            history(
                "u1",
                TransferKind::BrowserUpload,
                "bad.bin",
                1,
                10,
                false,
                false,
                405,
            ),
        ];
        assert!(tracker.diff(&[], &stats(vec![], entries)).is_empty());
    }

    #[test]
    fn declined_request_does_not_produce_failure_notice() {
        let mut tracker = Tracker::default();
        let request = incoming("req-1");
        assert_eq!(tracker.diff(&[request], &stats(vec![], vec![])).len(), 1);
        // Quick Share reports Rejected as finish(false) with no bytes.
        let declined = history(
            "req-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            0,
            false,
            false,
            501,
        );
        let ops = tracker.diff(&[], &stats(vec![], vec![declined.clone()]));
        assert_eq!(
            ops,
            vec![Op::Withdraw {
                request: "req-1".to_string()
            }]
        );
        assert!(tracker.diff(&[], &stats(vec![], vec![declined])).is_empty());
    }

    #[test]
    fn accepted_queued_transfer_that_received_bytes_can_fail_notice() {
        let mut tracker = Tracker::default();
        let request = incoming("req-1");
        assert_eq!(tracker.diff(&[request], &stats(vec![], vec![])).len(), 1);
        let withdrawn = tracker.diff(&[], &stats(vec![active("req-1", 20)], vec![]));
        assert_eq!(
            withdrawn,
            vec![Op::Withdraw {
                request: "req-1".to_string()
            }]
        );
        let failed = history(
            "req-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            20,
            false,
            false,
            601,
        );
        let ops = tracker.diff(&[], &stats(vec![], vec![failed]));
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::Info { reveal: None, .. }));
    }

    #[test]
    fn auto_accepted_failure_still_notifies() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let failed = history(
            "auto-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            0,
            false,
            false,
            701,
        );
        let ops = tracker.diff(&[], &stats(vec![], vec![failed]));
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::Info { reveal: None, .. }));
    }

    #[test]
    fn reused_history_ids_dedupe_on_id_and_finished_time() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let first = history(
            "same",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            100,
            true,
            false,
            800,
        );
        assert_eq!(
            tracker.diff(&[], &stats(vec![], vec![first.clone()])).len(),
            1
        );

        let second = history(
            "same",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            200,
            true,
            false,
            801,
        );
        let ops = tracker.diff(&[], &stats(vec![], vec![second.clone(), first.clone()]));
        assert_eq!(ops.len(), 1);
        assert!(tracker
            .diff(&[], &stats(vec![], vec![second, first]))
            .is_empty());
    }

    #[test]
    fn history_reset_clears_seen_keys_and_tracker_state_stays_bounded() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let mut entries = Vec::new();
        for i in 0..60u64 {
            entries.push(history(
                &format!("r-{i}"),
                TransferKind::QuickReceive,
                "Pixel 9",
                1,
                10,
                true,
                false,
                1000 + i,
            ));
        }
        entries.truncate(50); // Stats caps history at 50.
        let ops = tracker.diff(&[], &stats(vec![], entries));
        assert_eq!(ops.len(), 50);
        assert_eq!(tracker.seen_history.len(), 50);
        // Reset empties history and prunes seen keys.
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        assert!(tracker.seen_history.is_empty());

        // Abandoned queued ids are forgotten after a few polls.
        let queue = vec![incoming("q1")];
        assert_eq!(tracker.diff(&queue, &stats(vec![], vec![])).len(), 1);
        for _ in 0..4 {
            tracker.diff(&[], &stats(vec![], vec![]));
        }
        assert!(!tracker.ever_queued.contains_key("q1"));
        assert!(tracker.queued.is_empty());
    }

    #[test]
    fn untrusted_names_are_sanitized_and_cannot_spoof_pin_line() {
        let mut tracker = Tracker::default();
        let mut request = incoming("req-1");
        request.from = "Pixel\r\n9\u{202e}\u{2066}PIN 0000\t".into();
        request.files = vec!["photo\nPIN 0000\u{202e}.jpg".into(), "a\t\tb.jpg".into()];
        request.pin = Some("1234\u{202e}".to_string());
        let ops = tracker.diff(&[request], &stats(vec![], vec![]));
        let Op::Approval { title, body, .. } = &ops[0] else {
            panic!("expected approval");
        };
        assert!(!title.contains('\u{202e}'));
        assert!(!title.contains('\u{2066}'));
        assert!(!title.contains('\n'));
        assert!(!body.contains('\u{202e}'));
        let pin_lines: Vec<&str> = body.lines().filter(|l| l.starts_with("PIN ")).collect();
        assert_eq!(pin_lines, vec!["PIN 1234"]);
        assert_eq!(body.lines().next(), Some("PIN 1234"));
        assert_eq!(body.lines().count(), 2);
        assert!(!body.contains('\r'));
        assert!(body.contains("photo PIN 0000.jpg"));
        assert!(body.contains("a b.jpg"));
    }

    #[test]
    fn long_names_are_capped_with_ellipsis() {
        let long = "x".repeat(100);
        let clean = sanitize_label(&long, MAX_NAME_CHARS);
        assert_eq!(clean.chars().count(), MAX_NAME_CHARS);
        assert!(clean.ends_with('…'));
        let file_clean = sanitize_label(&long, MAX_FILE_NAME_CHARS);
        assert_eq!(file_clean.chars().count(), MAX_FILE_NAME_CHARS);
        assert!(file_clean.ends_with('…'));

        let mut tracker = Tracker::default();
        let mut request = incoming("req-1");
        request.from = long.clone();
        request.files = vec![long];
        let ops = tracker.diff(&[request], &stats(vec![], vec![]));
        let Op::Approval { title, body, .. } = &ops[0] else {
            panic!("expected approval");
        };
        assert!(!title.contains(&"x".repeat(61)));
        assert!(!body.contains(&"x".repeat(41)));
        assert!(title.contains('…'));
        assert!(body.contains('…'));
    }

    #[test]
    fn untrusted_history_names_are_sanitized() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let entry = history(
            "recv-1",
            TransferKind::QuickReceive,
            "Phone\nPIN 0000\u{202e}",
            1,
            10,
            true,
            false,
            900,
        );
        let ops = tracker.diff(&[], &stats(vec![], vec![entry]));
        let Op::Info { title, body, .. } = &ops[0] else {
            panic!("expected info");
        };
        assert!(!title.contains('\n'));
        assert!(!title.contains('\u{202e}'));
        assert!(!body.contains('\n'));
    }

    fn click(id: &str, info: &[(&str, &str)], action: Option<&str>) -> rune_notify::Click {
        let mut entries: Vec<(String, String)> = info
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        if let Some(action) = action {
            entries.push(("rune.action".to_string(), action.to_string()));
        }
        rune_notify::Click {
            id: id.to_string(),
            info: entries,
        }
    }

    #[test]
    fn parse_click_accepts_and_declines_only_exact_approval_action() {
        let info = [("kind", "approval"), ("request", "req-1")];
        assert_eq!(
            parse_click(&click("n", &info, Some("accept"))),
            ClickAction::Accept("req-1".to_string())
        );
        assert_eq!(
            parse_click(&click("n", &info, Some("decline"))),
            ClickAction::Decline("req-1".to_string())
        );
        // Body click on approval opens the approval UI.
        assert_eq!(parse_click(&click("n", &info, None)), ClickAction::Open);
        // Unknown button action must never accept.
        assert_eq!(
            parse_click(&click("n", &info, Some("delete"))),
            ClickAction::Open
        );
        assert_eq!(
            parse_click(&click("n", &info, Some("Accept"))),
            ClickAction::Open
        );
    }

    #[test]
    fn parse_click_requires_kind_and_nonempty_request() {
        assert_eq!(
            parse_click(&click("n", &[("request", "req-1")], Some("accept"))),
            ClickAction::Open
        );
        assert_eq!(
            parse_click(&click(
                "n",
                &[("kind", "received"), ("request", "req-1")],
                Some("accept")
            )),
            ClickAction::Open
        );
        assert_eq!(
            parse_click(&click(
                "n",
                &[("kind", "approval"), ("request", "")],
                Some("accept")
            )),
            ClickAction::Open
        );
        assert_eq!(
            parse_click(&click("n", &[("kind", "approval")], Some("decline"))),
            ClickAction::Open
        );
        assert_eq!(
            parse_click(&click(
                "n",
                &[("kind", "approval"), ("request", "")],
                Some("decline")
            )),
            ClickAction::Open
        );
    }

    #[test]
    fn parse_click_body_reveals_only_for_received_kind() {
        assert_eq!(
            parse_click(&click(
                "n",
                &[("kind", "received"), ("reveal", "key-1")],
                None
            )),
            ClickAction::Reveal("key-1".to_string())
        );
        // A received notification without a key still asks for the folder.
        assert_eq!(
            parse_click(&click("n", &[("kind", "received")], None)),
            ClickAction::Reveal(String::new())
        );
        assert_eq!(
            parse_click(&click("n", &[("kind", "info"), ("reveal", "key-1")], None)),
            ClickAction::Open
        );
        assert_eq!(parse_click(&click("n", &[], None)), ClickAction::Open);
        // An action on a received notification is not a body click.
        assert_eq!(
            parse_click(&click("n", &[("kind", "received")], Some("accept"))),
            ClickAction::Open
        );
    }

    #[test]
    fn subject_maps_ops_to_card_subjects() {
        let approval = Op::Approval {
            request: "req-1".into(),
            title: String::new(),
            body: String::new(),
        };
        assert_eq!(approval.subject(), Some("req-1"));
        let withdraw = Op::Withdraw {
            request: "req-2".into(),
        };
        assert_eq!(withdraw.subject(), Some("req-2"));
        let transfer = Op::Info {
            id: "transfer:recv-1".into(),
            title: String::new(),
            body: String::new(),
            reveal: None,
        };
        assert_eq!(transfer.subject(), Some("recv-1"));
        let browser = Op::Info {
            id: "received-browser:u1:10:2".into(),
            title: String::new(),
            body: String::new(),
            reveal: Some("received-browser:u1:10:2".into()),
        };
        assert_eq!(browser.subject(), Some(crate::card::BROWSER));
        let other = Op::Info {
            id: "custom".into(),
            title: String::new(),
            body: String::new(),
            reveal: None,
        };
        assert_eq!(other.subject(), None);
    }

    #[test]
    fn received_paths_are_remembered_by_reveal_key() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let mut entry = history(
            "recv-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            2,
            4096,
            true,
            false,
            101,
        );
        entry.paths = vec!["/srv/in/a.jpg".into(), "/srv/in/b.jpg".into()];
        let ops = tracker.diff(&[], &stats(vec![], vec![entry]));
        let Op::Info { reveal, .. } = &ops[0] else {
            panic!("expected info");
        };
        let key = reveal.as_ref().expect("received op carries a key");
        assert_eq!(
            tracker.paths_for(key),
            vec![
                PathBuf::from("/srv/in/a.jpg"),
                PathBuf::from("/srv/in/b.jpg")
            ]
        );
        assert!(tracker.paths_for("unknown").is_empty());
        // The notification carries the key, never an absolute path.
        assert!(!key.contains('/'));
    }

    #[test]
    fn repeated_history_ids_get_distinct_reveal_keys() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let mut first = history(
            "same",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            800,
        );
        first.paths = vec!["/srv/first".into()];
        let ops = tracker.diff(&[], &stats(vec![], vec![first.clone()]));
        let Op::Info {
            reveal: Some(first_key),
            ..
        } = &ops[0]
        else {
            panic!("expected keyed info");
        };
        let mut second = history(
            "same",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            20,
            true,
            false,
            801,
        );
        second.paths = vec!["/srv/second".into()];
        let snap = stats(vec![], vec![second.clone(), first.clone()]);
        let ops = tracker.diff(&[], &snap);
        let Op::Info {
            reveal: Some(second_key),
            ..
        } = &ops[0]
        else {
            panic!("expected keyed info");
        };
        assert_ne!(first_key, second_key);
        assert_eq!(
            tracker.paths_for(first_key),
            vec![PathBuf::from("/srv/first")]
        );
        assert_eq!(
            tracker.paths_for(second_key),
            vec![PathBuf::from("/srv/second")]
        );
    }

    #[test]
    fn browser_batch_remembers_all_paths_under_one_key() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        let mut a = history(
            "up-1",
            TransferKind::BrowserUpload,
            "a.jpg",
            1,
            10,
            true,
            false,
            201,
        );
        a.paths = vec!["/srv/a.jpg".into()];
        let mut b = history(
            "up-2",
            TransferKind::BrowserUpload,
            "b.pdf",
            1,
            20,
            true,
            false,
            200,
        );
        b.paths = vec!["/srv/b.pdf".into()];
        let ops = tracker.diff(&[], &stats(vec![], vec![a, b]));
        let Op::Info {
            id,
            reveal: Some(key),
            ..
        } = &ops[0]
        else {
            panic!("expected keyed info");
        };
        assert_eq!(id, key);
        assert_eq!(
            tracker.paths_for(key),
            vec![PathBuf::from("/srv/a.jpg"), PathBuf::from("/srv/b.pdf")]
        );
        assert_eq!(ops[0].subject(), Some(crate::card::BROWSER));
    }

    #[test]
    fn receiving_and_failed_ops_remember_no_paths() {
        let mut tracker = Tracker::default();
        assert!(tracker.diff(&[], &stats(vec![], vec![])).is_empty());
        assert!(
            tracker
                .diff(&[], &stats(vec![active("recv-1", 10)], vec![]))
                .len()
                == 1
        );
        assert!(tracker.saved_paths.is_empty());
        let failed = history(
            "recv-2",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            0,
            false,
            false,
            300,
        );
        let ops = tracker.diff(&[], &stats(vec![active("recv-1", 10)], vec![failed]));
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::Info { reveal: None, .. }));
        assert!(tracker.saved_paths.is_empty());
    }

    #[test]
    fn saved_paths_are_capped_dropping_oldest() {
        let mut tracker = Tracker::default();
        for i in 0..(MAX_REMEMBERED_PATHS + 1) {
            tracker.remember_paths(format!("k-{i}"), vec![PathBuf::from(format!("/p/{i}"))]);
        }
        assert_eq!(tracker.saved_paths.len(), MAX_REMEMBERED_PATHS);
        assert!(tracker.paths_for("k-0").is_empty());
        assert_eq!(tracker.paths_for("k-1"), vec![PathBuf::from("/p/1")]);
        assert_eq!(
            tracker.paths_for(&format!("k-{MAX_REMEMBERED_PATHS}")),
            vec![PathBuf::from(format!("/p/{MAX_REMEMBERED_PATHS}"))]
        );
        // Remembering an existing key replaces it without growing.
        tracker.remember_paths("k-1".into(), vec![PathBuf::from("/new")]);
        assert_eq!(tracker.saved_paths.len(), MAX_REMEMBERED_PATHS);
        assert_eq!(tracker.paths_for("k-1"), vec![PathBuf::from("/new")]);
    }

    #[test]
    fn apply_is_a_noop_under_tests() {
        let ops = vec![
            Op::Approval {
                request: "req-1".into(),
                title: "t".into(),
                body: "b".into(),
            },
            Op::Info {
                id: "i".into(),
                title: "t".into(),
                body: "b".into(),
                reveal: Some("key-1".into()),
            },
            Op::Withdraw {
                request: "req-1".into(),
            },
        ];
        apply(&ops, |subject| subject == "req-1");
    }
}
