//! Notification-style card: approval, live progress and result of a receive.
//! Contract: SPEC.md, "Transfer card (desktop)".

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lanslice::quick::IncomingRequestView;
use lanslice::stats::{ActiveTransferView, HistoryEntryView, StatsSnapshot, TransferKind};
use lanslice::util::human_size;
use rune::tok::motion;
use rune::{
    col, el, row, text, Align, Color, Cursor, Cx, DisplayTarget, El, KeyPolicy, OverlayOptions,
    OverlaySpec, TextStyle, Tx,
};

use crate::notify::{file_names, plural_files, sanitize_label, sanitize_name};
use crate::theme::Palette;

/// Subject id shared by all browser uploads, which are grouped into one card.
pub const BROWSER: &str = "browser";

const ACCEPT_GUARD: Duration = Duration::from_millis(600);
const RESULT_LIFETIME: Duration = Duration::from_secs(15);
const HOVER_GRACE: Duration = Duration::from_secs(4);
const BROWSER_IDLE: Duration = Duration::from_millis(1500);
/// Still listed this long after an answer: ask again, the answer got lost or the
/// id belongs to a new request.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
const MISS_SYNCS: u8 = 3;
const MISS_TIME: Duration = Duration::from_secs(5);
const MAX_FILE_NAME_CHARS: usize = 40;
const MAX_PIN_CHARS: usize = 24;

/// What a press on the card asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardAction {
    Accept(String),
    Decline(String),
    /// Hide the card for this subject.
    Dismiss(String),
    /// Open the Lanslice window.
    Open,
    /// Select these files in Finder.
    Reveal(String, Vec<PathBuf>),
}

/// What the card shows. Text is already sanitised.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Approval {
        request: String,
        title: String,
        pin: Option<String>,
        files: String,
        size: String,
    },
    Receiving {
        subject: String,
        title: String,
        /// 0.0..=1.0; `None` when the total is unknown or nothing has arrived.
        fraction: Option<f32>,
        detail: String,
    },
    Received {
        subject: String,
        title: String,
        detail: String,
        paths: Vec<PathBuf>,
    },
    Failed {
        subject: String,
        title: String,
        detail: String,
    },
}

impl Content {
    /// Same variant and same subject or request id.
    pub fn same_stage(&self, other: &Content) -> bool {
        match (self, other) {
            (Content::Approval { request: a, .. }, Content::Approval { request: b, .. }) => a == b,
            (Content::Receiving { subject: a, .. }, Content::Receiving { subject: b, .. })
            | (Content::Received { subject: a, .. }, Content::Received { subject: b, .. })
            | (Content::Failed { subject: a, .. }, Content::Failed { subject: b, .. }) => a == b,
            _ => false,
        }
    }

    /// Whether this stage should play a chime.
    pub fn wants_sound(&self) -> bool {
        !matches!(self, Content::Receiving { .. })
    }

    fn subject(&self) -> &str {
        match self {
            Content::Approval { request, .. } => request,
            Content::Receiving { subject, .. }
            | Content::Received { subject, .. }
            | Content::Failed { subject, .. } => subject,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct Absence {
    misses: u8,
    since: Option<Instant>,
}

impl Absence {
    fn present(&mut self) {
        self.misses = 0;
        self.since = None;
    }

    fn absent(&mut self, now: Instant) {
        self.misses = self.misses.saturating_add(1);
        self.since.get_or_insert(now);
    }

    fn expired(&self, now: Instant, time: Duration) -> bool {
        self.misses >= MISS_SYNCS
            && self
                .since
                .is_some_and(|since| now.saturating_duration_since(since) > time)
    }
}

#[derive(Debug, Clone)]
struct Answered {
    accepted: bool,
    left_incoming: bool,
    listed_since: Option<Instant>,
    /// Title for the "Starting…" card, derived from the request.
    start_title: Option<String>,
    absence: Absence,
}

#[derive(Debug, Clone)]
struct PendingApproval {
    id: String,
    content: Content,
}

#[derive(Debug, Clone)]
struct ReceivingEntry {
    subject: String,
    content: Content,
}

#[derive(Debug, Clone)]
struct StoredResult {
    content: Content,
    order: u64,
    expires: Option<Instant>,
}

#[derive(Debug, Clone)]
struct BrowserSaved {
    name: String,
    paths: Vec<PathBuf>,
}

#[derive(Debug, Default)]
struct BrowserBatch {
    saved: Vec<BrowserSaved>,
    saved_bytes: u64,
    last_active: Option<Instant>,
    hidden: bool,
    active_present: bool,
}

/// Decides what the card shows. Lives in the app state; no UI or OS calls.
#[derive(Debug, Default)]
pub struct Deck {
    initialized: bool,
    pending: Vec<PendingApproval>,
    receiving: Vec<ReceivingEntry>,
    results: BTreeMap<String, StoredResult>,
    answered: BTreeMap<String, Answered>,
    approval_dismissed: BTreeSet<String>,
    hidden: BTreeMap<String, Absence>,
    was_request: BTreeMap<String, Absence>,
    active_syncs: BTreeMap<String, u8>,
    seen_history: BTreeSet<(String, u64)>,
    prev_incoming: BTreeSet<String>,
    browser: BrowserBatch,
    hovered: bool,
    next_order: u64,
}

impl Deck {
    /// Feed the latest backend state. Call on every poll, also while
    /// notifications are off, so enabling them never replays old transfers.
    pub fn sync(&mut self, incoming: &[IncomingRequestView], stats: &StatsSnapshot, now: Instant) {
        let incoming_ids: BTreeSet<String> = incoming.iter().map(|r| r.id.clone()).collect();
        let active_quick_ids: BTreeSet<String> = stats
            .active
            .iter()
            .filter(|t| t.kind == TransferKind::QuickReceive)
            .map(|t| t.id.clone())
            .collect();
        let history_ids: BTreeSet<String> = stats.history.iter().map(|e| e.id.clone()).collect();
        let present_history: BTreeSet<(String, u64)> = stats
            .history
            .iter()
            .map(|e| (e.id.clone(), e.finished_unix_ms))
            .collect();

        // A request id appearing again after an absence is a new episode.
        for id in &incoming_ids {
            if !self.prev_incoming.contains(id) {
                self.approval_dismissed.remove(id);
                self.hidden.remove(id);
                self.results.remove(id);
            }
        }
        self.prev_incoming = incoming_ids.clone();

        let mut new_episode = Vec::new();
        for (id, answered) in &mut self.answered {
            if incoming_ids.contains(id) {
                let since = *answered.listed_since.get_or_insert(now);
                if answered.left_incoming || now.saturating_duration_since(since) >= ANSWER_TIMEOUT
                {
                    new_episode.push(id.clone());
                }
            } else {
                answered.left_incoming = true;
            }
        }
        for id in new_episode {
            self.answered.remove(&id);
            self.hidden.remove(&id);
            self.results.remove(&id);
            self.approval_dismissed.remove(&id);
            self.active_syncs.remove(&id);
        }

        for id in &incoming_ids {
            self.was_request.entry(id.clone()).or_default().present();
        }

        if !self.initialized {
            self.seen_history = present_history.clone();
            self.initialized = true;
        } else {
            let new_entries: Vec<HistoryEntryView> = stats
                .history
                .iter()
                .filter(|e| {
                    !self
                        .seen_history
                        .contains(&(e.id.clone(), e.finished_unix_ms))
                })
                .cloned()
                .collect();
            for entry in &new_entries {
                self.seen_history
                    .insert((entry.id.clone(), entry.finished_unix_ms));
                self.handle_history(entry);
            }
        }
        self.seen_history
            .retain(|key| present_history.contains(key));

        for id in &active_quick_ids {
            let count = self.active_syncs.entry(id.clone()).or_insert(0);
            *count = count.saturating_add(1);
        }
        self.active_syncs
            .retain(|id, _| active_quick_ids.contains(id));

        let mut remove_answered = Vec::new();
        for (id, answered) in &mut self.answered {
            let present = incoming_ids.contains(id)
                || active_quick_ids.contains(id)
                || history_ids.contains(id);
            if present {
                answered.absence.present();
            } else {
                answered.absence.absent(now);
                let expired = if answered.accepted {
                    answered.absence.expired(now, MISS_TIME)
                } else {
                    answered.absence.misses >= MISS_SYNCS
                };
                if expired {
                    remove_answered.push(id.clone());
                }
            }
        }
        for id in remove_answered {
            self.answered.remove(&id);
        }

        let mut remove_hidden = Vec::new();
        for (id, absence) in &mut self.hidden {
            let present = incoming_ids.contains(id)
                || active_quick_ids.contains(id)
                || history_ids.contains(id);
            if present {
                absence.present();
            } else {
                absence.absent(now);
                if absence.expired(now, MISS_TIME) {
                    remove_hidden.push(id.clone());
                }
            }
        }
        for id in remove_hidden {
            self.hidden.remove(&id);
        }

        let mut pending = Vec::new();
        for request in incoming {
            if self.answered.contains_key(&request.id)
                || self.approval_dismissed.contains(&request.id)
            {
                continue;
            }
            pending.push(PendingApproval {
                id: request.id.clone(),
                content: approval_content(request),
            });
        }
        self.pending = pending;
        self.approval_dismissed
            .retain(|id| incoming_ids.contains(id));

        let mut receiving = Vec::new();
        for transfer in &stats.active {
            if transfer.kind != TransferKind::QuickReceive {
                continue;
            }
            let id = &transfer.id;
            if self.hidden.contains_key(id) {
                continue;
            }
            let answered = self.answered.get(id);
            if answered.is_some_and(|a| !a.accepted) {
                continue;
            }
            let accepted = answered.is_some_and(|a| a.accepted);
            if !accepted {
                // Pending requests are active in stats before anyone accepts.
                if incoming_ids.contains(id)
                    && (transfer.done_bytes == 0 || !self.approval_dismissed.contains(id))
                {
                    continue;
                }
                let two_syncs = self.active_syncs.get(id).copied().unwrap_or(0) >= 2;
                if !(transfer.done_bytes > 0 || two_syncs) {
                    continue;
                }
            }
            receiving.push(ReceivingEntry {
                subject: id.clone(),
                content: receiving_quick_content(transfer),
            });
        }
        for (id, answered) in &self.answered {
            if !answered.accepted
                || self.hidden.contains_key(id)
                || active_quick_ids.contains(id)
                || history_ids.contains(id)
            {
                continue;
            }
            let title = answered
                .start_title
                .clone()
                .unwrap_or_else(|| "Receiving files".to_string());
            receiving.push(ReceivingEntry {
                subject: id.clone(),
                content: Content::Receiving {
                    subject: id.clone(),
                    title,
                    fraction: None,
                    detail: "Starting…".to_string(),
                },
            });
        }

        let browser_active = stats
            .active
            .iter()
            .find(|t| t.kind == TransferKind::BrowserUpload);
        self.browser.active_present = browser_active.is_some();
        if let Some(transfer) = browser_active {
            self.browser.last_active = Some(now);
            if !self.browser.hidden {
                let content = browser_receiving_content(transfer, self.browser.saved.len());
                receiving.push(ReceivingEntry {
                    subject: BROWSER.to_string(),
                    content,
                });
            }
        } else if self.browser.saved.is_empty() {
            self.browser.hidden = false;
            self.browser.last_active = None;
        } else {
            let idle = self
                .browser
                .last_active
                .is_some_and(|since| now.saturating_duration_since(since) >= BROWSER_IDLE);
            if idle {
                if !self.browser.hidden {
                    let content = browser_received_content(&self.browser);
                    self.add_result(content);
                }
                self.browser.saved.clear();
                self.browser.saved_bytes = 0;
                self.browser.last_active = None;
                self.browser.hidden = false;
            } else if self.browser.last_active.is_none() {
                self.browser.last_active = Some(now);
            }
        }
        self.receiving = receiving;

        if !self.hovered {
            self.results
                .retain(|_, r| r.expires.is_none_or(|expires| now < expires));
        }
        if self.pending.is_empty() {
            if let Some((_, result)) = self.results.iter_mut().min_by_key(|(_, r)| r.order) {
                if result.expires.is_none() {
                    result.expires = Some(now + RESULT_LIFETIME);
                }
            }
        }

        let mut remove_requests = Vec::new();
        for (id, absence) in &mut self.was_request {
            let present = incoming_ids.contains(id)
                || active_quick_ids.contains(id)
                || history_ids.contains(id);
            if present {
                absence.present();
            } else {
                absence.absent(now);
                if absence.expired(now, MISS_TIME) {
                    remove_requests.push(id.clone());
                }
            }
        }
        for id in remove_requests {
            self.was_request.remove(&id);
        }
    }

    fn handle_history(&mut self, entry: &HistoryEntryView) {
        match entry.kind {
            TransferKind::QuickReceive => {
                if entry.cancelled {
                    return;
                }
                let answered = self.answered.get(&entry.id);
                if answered.is_some_and(|a| !a.accepted) {
                    return;
                }
                if self.hidden.contains_key(&entry.id) {
                    return;
                }
                if entry.ok {
                    self.add_result(quick_received_content(entry));
                } else {
                    let accepted = answered.is_some_and(|a| a.accepted);
                    let was_request = self.was_request.contains_key(&entry.id);
                    if was_request && !accepted && entry.bytes == 0 {
                        return;
                    }
                    self.add_result(quick_failed_content(entry));
                }
            }
            TransferKind::BrowserUpload if entry.ok => {
                self.browser.saved.push(BrowserSaved {
                    name: entry.name.clone(),
                    paths: entry.paths.clone(),
                });
                self.browser.saved_bytes = self.browser.saved_bytes.saturating_add(entry.bytes);
            }
            _ => {}
        }
    }

    fn add_result(&mut self, content: Content) {
        let subject = content.subject().to_string();
        let order = self.next_order;
        self.next_order = self.next_order.saturating_add(1);
        self.results.insert(
            subject,
            StoredResult {
                content,
                order,
                expires: None,
            },
        );
    }

    /// Current card and how many other subjects wait behind it.
    pub fn current(&self) -> Option<(Content, usize)> {
        let content = if let Some(pending) = self.pending.first() {
            pending.content.clone()
        } else if let Some(result) = self.results.values().min_by_key(|r| r.order) {
            result.content.clone()
        } else {
            self.receiving.first()?.content.clone()
        };
        let mut subjects: BTreeSet<&str> = BTreeSet::new();
        for pending in &self.pending {
            subjects.insert(&pending.id);
        }
        for receiving in &self.receiving {
            subjects.insert(&receiving.subject);
        }
        for subject in self.results.keys() {
            subjects.insert(subject);
        }
        if !self.browser.hidden && !self.browser.saved.is_empty() && !subjects.contains(BROWSER) {
            subjects.insert(BROWSER);
        }
        let waiting = subjects.len().saturating_sub(1);
        Some((content, waiting))
    }

    /// Whether the card shows, or is about to show, this request or transfer id
    /// (or [`BROWSER`]). False once dismissed.
    pub fn covers(&self, subject: &str) -> bool {
        if subject == BROWSER {
            if self.results.contains_key(BROWSER)
                || self.receiving.iter().any(|r| r.subject == BROWSER)
            {
                return true;
            }
            return !self.browser.hidden
                && (self.browser.active_present || !self.browser.saved.is_empty());
        }
        self.pending.iter().any(|p| p.id == subject)
            || self.receiving.iter().any(|r| r.subject == subject)
            || self.results.contains_key(subject)
    }

    /// The user answered this request, here or anywhere else in the app. The
    /// first answer stands: returns false when there already was one.
    #[must_use]
    pub fn answered(&mut self, request: &str, accepted: bool) -> bool {
        if self.answered.contains_key(request) {
            return false;
        }
        let title = self
            .pending
            .iter()
            .find(|p| p.id == request)
            .and_then(|p| match &p.content {
                Content::Approval { title, .. } => receiving_title_from_approval(title),
                _ => None,
            });
        self.pending.retain(|p| p.id != request);
        // Results already seen must not cover the transfer just accepted.
        if accepted {
            self.results.retain(|_, r| r.expires.is_none());
        }
        if accepted {
            let start_title = title;
            self.answered.insert(
                request.to_string(),
                Answered {
                    accepted: true,
                    left_incoming: false,
                    listed_since: None,
                    start_title: start_title.clone(),
                    absence: Absence::default(),
                },
            );
            self.hidden.remove(request);
            self.approval_dismissed.remove(request);
            self.results.remove(request);
            let title = start_title.unwrap_or_else(|| "Receiving files".to_string());
            let content = Content::Receiving {
                subject: request.to_string(),
                title,
                fraction: None,
                detail: "Starting…".to_string(),
            };
            if let Some(entry) = self.receiving.iter_mut().find(|e| e.subject == request) {
                entry.content = content;
            } else {
                self.receiving.push(ReceivingEntry {
                    subject: request.to_string(),
                    content,
                });
            }
        } else {
            self.answered.insert(
                request.to_string(),
                Answered {
                    accepted: false,
                    left_incoming: false,
                    listed_since: None,
                    start_title: None,
                    absence: Absence::default(),
                },
            );
            self.receiving.retain(|e| e.subject != request);
            self.results.remove(request);
            self.hidden.remove(request);
        }
        true
    }

    pub fn dismiss(&mut self, subject: &str) {
        let current = self.current().map(|(content, _)| content);
        if let Some(content) = current.filter(|c| c.subject() == subject) {
            match content {
                Content::Approval { request, .. } => {
                    self.pending.retain(|p| p.id != request);
                    self.approval_dismissed.insert(request);
                }
                Content::Receiving { subject, .. } => {
                    self.hide_receiving(&subject);
                }
                Content::Received { subject, .. } | Content::Failed { subject, .. } => {
                    self.results.remove(&subject);
                }
            }
            return;
        }
        if let Some(pos) = self.pending.iter().position(|p| p.id == subject) {
            self.pending.remove(pos);
            self.approval_dismissed.insert(subject.to_string());
        } else if self.receiving.iter().any(|r| r.subject == subject) {
            self.hide_receiving(subject);
        } else if self.results.remove(subject).is_some() {
        } else if subject == BROWSER
            && (self.browser.active_present || !self.browser.saved.is_empty())
        {
            self.browser.hidden = true;
        }
    }

    fn hide_receiving(&mut self, subject: &str) {
        self.receiving.retain(|r| r.subject != subject);
        if subject == BROWSER {
            self.browser.hidden = true;
        } else {
            self.hidden.insert(subject.to_string(), Absence::default());
        }
    }

    /// Pointer over the card: results do not time out meanwhile.
    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if self.hovered && !hovered {
            let grace = now + HOVER_GRACE;
            for result in self.results.values_mut() {
                if let Some(expires) = result.expires.as_mut() {
                    if *expires < grace {
                        *expires = grace;
                    }
                }
            }
        }
        self.hovered = hovered;
    }

    /// A Quick Share receive is running, counted from the moment it is accepted.
    pub fn receiving_quick(&self) -> bool {
        self.receiving.iter().any(|r| r.subject != BROWSER)
    }

    /// Whether the card needs fast polling (progress or a running timeout).
    pub fn busy(&self) -> bool {
        !self.receiving.is_empty()
            || self.results.values().any(|r| r.expires.is_some())
            || self.browser.active_present
            || !self.browser.saved.is_empty()
    }

    /// Whether another sync tick is needed to advance a rule counted in
    /// syncs: zero-byte receives waiting for their second sync, or an absence
    /// that has not reached [`MISS_SYNCS`] yet. A result that just became the
    /// oldest, for example after a dismiss, also needs one to get its lifetime.
    pub fn needs_followup(&self) -> bool {
        let oldest_untimed = self.pending.is_empty()
            && self
                .results
                .values()
                .min_by_key(|r| r.order)
                .is_some_and(|r| r.expires.is_none());
        oldest_untimed
            || self.active_syncs.values().any(|&count| count < 2)
            || self
                .answered
                .values()
                .any(|answered| answered.absence.misses > 0 && answered.absence.misses < MISS_SYNCS)
            || self
                .hidden
                .values()
                .any(|absence| absence.misses > 0 && absence.misses < MISS_SYNCS)
            || self
                .was_request
                .values()
                .any(|absence| absence.misses > 0 && absence.misses < MISS_SYNCS)
    }

    /// Earliest instant a time-based rule in the deck becomes due: result
    /// lifetime, hover grace (stored on the result when hover ends), browser
    /// idle, answer timeout, and the miss-time expiry of absent subjects.
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut consider = |at: Instant| {
            earliest = Some(earliest.map_or(at, |current: Instant| current.min(at)));
        };
        if !self.hovered {
            for result in self.results.values() {
                if let Some(expires) = result.expires {
                    consider(expires);
                }
            }
        }
        if !self.browser.active_present && !self.browser.saved.is_empty() {
            consider(self.browser.last_active.unwrap_or(now) + BROWSER_IDLE);
        }
        for (id, answered) in &self.answered {
            if self.prev_incoming.contains(id) {
                if answered.left_incoming {
                    consider(now);
                } else {
                    consider(answered.listed_since.unwrap_or(now) + ANSWER_TIMEOUT);
                }
            } else if answered.absence.misses >= MISS_SYNCS {
                if answered.accepted {
                    consider(answered.absence.since.unwrap_or(now) + MISS_TIME);
                } else {
                    consider(now);
                }
            }
        }
        for absence in self.hidden.values().chain(self.was_request.values()) {
            if absence.misses >= MISS_SYNCS {
                consider(absence.since.unwrap_or(now) + MISS_TIME);
            }
        }
        earliest
    }
}

fn approval_content(request: &IncomingRequestView) -> Content {
    let sender = sanitize_name(&request.from);
    let count = request.files.len() as u64;
    let what = if count == 0 {
        "data".to_string()
    } else {
        plural_files(count)
    };
    let title = format!("{sender} wants to send {what}");
    let pin = request
        .pin
        .as_deref()
        .map(|pin| sanitize_label(pin, MAX_PIN_CHARS))
        .filter(|pin| !pin.is_empty());
    let files = file_names(
        request.files.iter().map(String::as_str),
        request.files.len(),
    );
    let size = human_size(request.total_bytes);
    Content::Approval {
        request: request.id.clone(),
        title,
        pin,
        files,
        size,
    }
}

fn receiving_title_from_approval(title: &str) -> Option<String> {
    title
        .rsplit_once(" wants to send ")
        .map(|(sender, what)| format!("Receiving {what} from {sender}"))
}

fn receiving_quick_content(transfer: &ActiveTransferView) -> Content {
    let sender = sanitize_name(&transfer.name);
    let count = transfer.files.max(1);
    let title = format!("Receiving {} from {sender}", plural_files(count));
    Content::Receiving {
        subject: transfer.id.clone(),
        title,
        fraction: progress_fraction(transfer),
        detail: progress_detail(transfer),
    }
}

fn quick_received_content(entry: &HistoryEntryView) -> Content {
    let sender = sanitize_name(&entry.name);
    let count = entry.files.max(1);
    Content::Received {
        subject: entry.id.clone(),
        title: format!("Received {} from {sender}", plural_files(count)),
        detail: human_size(entry.bytes),
        paths: entry.paths.clone(),
    }
}

fn quick_failed_content(entry: &HistoryEntryView) -> Content {
    let sender = sanitize_name(&entry.name);
    let count = entry.files.max(1);
    Content::Failed {
        subject: entry.id.clone(),
        title: format!("Transfer from {sender} did not finish"),
        detail: format!("{} could not be received", plural_files(count)),
    }
}

fn browser_receiving_content(transfer: &ActiveTransferView, saved: usize) -> Content {
    let file = sanitize_label(&transfer.name, MAX_FILE_NAME_CHARS);
    let file = if file.is_empty() {
        "a file".to_string()
    } else {
        file
    };
    let mut detail = progress_detail(transfer);
    if saved > 0 {
        if detail.is_empty() {
            detail = format!("{saved} saved");
        } else {
            detail.push_str(&format!(" · {saved} saved"));
        }
    }
    Content::Receiving {
        subject: BROWSER.to_string(),
        title: format!("Receiving {file} from the browser"),
        fraction: progress_fraction(transfer),
        detail,
    }
}

fn browser_received_content(browser: &BrowserBatch) -> Content {
    let count = browser.saved.len() as u64;
    let names = file_names(
        browser.saved.iter().map(|entry| entry.name.as_str()),
        browser.saved.len(),
    );
    let size = human_size(browser.saved_bytes);
    let detail = if names.is_empty() {
        size
    } else {
        format!("{names} · {size}")
    };
    let paths = browser
        .saved
        .iter()
        .flat_map(|entry| entry.paths.iter().cloned())
        .collect();
    Content::Received {
        subject: BROWSER.to_string(),
        title: format!("Received {} from the browser", plural_files(count)),
        detail,
        paths,
    }
}

fn progress_fraction(transfer: &ActiveTransferView) -> Option<f32> {
    let total = transfer.total_bytes.filter(|&total| total > 0)?;
    if transfer.done_bytes == 0 {
        return None;
    }
    let fraction = (transfer.done_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32;
    if fraction.is_finite() {
        Some(fraction)
    } else {
        None
    }
}

fn progress_detail(transfer: &ActiveTransferView) -> String {
    let mut parts = Vec::new();
    if let Some(total) = transfer.total_bytes.filter(|&total| total > 0) {
        let done = transfer.done_bytes.min(total);
        parts.push(format!("{} of {}", human_size(done), human_size(total)));
    } else if transfer.done_bytes > 0 {
        parts.push(format!("{} received", human_size(transfer.done_bytes)));
    }
    let speed_ok = transfer.speed_bps.is_finite() && transfer.speed_bps > 0.0;
    if transfer.done_bytes > 0 && speed_ok {
        parts.push(format_rate(transfer.speed_bps));
    }
    if transfer.done_bytes > 0 && speed_ok {
        if let Some(eta) = transfer
            .eta_secs
            .filter(|eta| eta.is_finite() && *eta >= 0.0)
        {
            parts.push(format!("{} left", format_eta(eta)));
        }
    }
    if parts.is_empty() {
        if transfer.done_bytes == 0 {
            "Starting…".to_string()
        } else {
            human_size(transfer.done_bytes)
        }
    } else {
        parts.join(" · ")
    }
}

fn format_rate(bps: f64) -> String {
    if !bps.is_finite() || bps <= 0.0 {
        return "0 B/s".to_string();
    }
    const UNITS: [&str; 4] = ["B/s", "KB/s", "MB/s", "GB/s"];
    let mut value = bps;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 10.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn format_eta(secs: f64) -> String {
    let seconds = if secs.is_finite() && secs > 0.0 {
        secs.ceil() as u64
    } else {
        0
    };
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3600 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60)
    }
}

type Emit = Arc<dyn Fn(CardAction) + Send + Sync>;
type Hover = Arc<dyn Fn(bool) + Send + Sync>;

/// State of the overlay itself.
pub struct CardState {
    pub content: Option<Content>,
    pub waiting: usize,
    /// Palettes for a light and a dark system appearance.
    pub palettes: (Palette, Palette),
    pub emit: Emit,
    pub hover: Hover,
    guard_until: Option<Instant>,
    displayed_request: Option<String>,
}

impl CardState {
    pub fn new(palettes: (Palette, Palette), emit: Emit, hover: Hover) -> Self {
        Self {
            content: None,
            waiting: 0,
            palettes,
            emit,
            hover,
            guard_until: None,
            displayed_request: None,
        }
    }

    /// Show new content; restarts the Accept guard when the subject or stage changes.
    pub fn set(&mut self, content: Option<Content>, waiting: usize, now: Instant) {
        let new_request = match &content {
            Some(Content::Approval { request, .. }) => Some(request.clone()),
            _ => None,
        };
        if let Some(request) = &new_request {
            if self.displayed_request.as_deref() != Some(request.as_str()) {
                self.guard_until = Some(now + ACCEPT_GUARD);
            }
        } else {
            self.guard_until = None;
        }
        self.displayed_request = new_request;
        self.content = content;
        self.waiting = waiting;
    }

    /// Pure guard check for the Accept button.
    pub fn accept_allowed(&self, now: Instant) -> bool {
        matches!(self.content, Some(Content::Approval { .. }))
            && self.guard_until.is_some_and(|until| now >= until)
    }

    /// Emit Accept for `request` only if it is the displayed approval and the guard elapsed.
    pub fn accept(&mut self, request: &str, now: Instant) {
        if !self.accept_allowed(now) {
            return;
        }
        let displayed = match &self.content {
            Some(Content::Approval { request, .. }) => request.as_str(),
            _ => return,
        };
        if displayed != request {
            return;
        }
        (self.emit)(CardAction::Accept(request.to_string()));
    }

    fn decline(&mut self, request: &str) {
        let displayed = match &self.content {
            Some(Content::Approval { request, .. }) => request.as_str(),
            _ => return,
        };
        if displayed != request {
            return;
        }
        (self.emit)(CardAction::Decline(request.to_string()));
    }

    fn dismiss_current(&mut self) {
        if let Some(content) = &self.content {
            let subject = content.subject().to_string();
            (self.emit)(CardAction::Dismiss(subject));
        }
    }

    fn reveal(&mut self, subject: &str, paths: &[PathBuf]) {
        let matches = match &self.content {
            Some(Content::Received { subject: shown, .. }) => shown == subject,
            _ => false,
        };
        if matches {
            (self.emit)(CardAction::Reveal(subject.to_string(), paths.to_vec()));
        }
    }
}

type Scene = (&'static str, fn(&mut CardState));

static SCENES: &[Scene] = &[
    ("approval", |s| {
        s.content = Some(Content::Approval {
            request: "demo-request".to_string(),
            title: "Pixel 9 wants to send 3 files".to_string(),
            pin: Some("482913".to_string()),
            files: "photo.jpg, clip.mp4, notes.txt".to_string(),
            size: "12.4 MB".to_string(),
        });
        s.waiting = 1;
    }),
    ("receiving", |s| {
        s.content = Some(Content::Receiving {
            subject: "demo-transfer".to_string(),
            title: "Receiving 3 files from Pixel 9".to_string(),
            fraction: Some(0.42),
            detail: "5.2 MB of 12.4 MB · 6.1 MB/s · 1 s left".to_string(),
        });
        s.waiting = 0;
    }),
    ("received", |s| {
        s.content = Some(Content::Received {
            subject: "demo-transfer".to_string(),
            title: "Received 3 files from Pixel 9".to_string(),
            detail: "12.4 MB".to_string(),
            paths: vec![
                PathBuf::from("/Users/you/Downloads/photo.jpg"),
                PathBuf::from("/Users/you/Downloads/clip.mp4"),
                PathBuf::from("/Users/you/Downloads/notes.txt"),
            ],
        });
        s.waiting = 0;
    }),
    ("failed", |s| {
        s.content = Some(Content::Failed {
            subject: "demo-transfer".to_string(),
            title: "Transfer from Pixel 9 did not finish".to_string(),
            detail: "3 files could not be received".to_string(),
        });
        s.waiting = 0;
    }),
];

/// The overlay: top right, clickable, sized to its content, never focused.
/// Offsets exclude the 12 pt the view keeps free for its shadow.
pub fn overlay_spec() -> OverlaySpec<CardState> {
    OverlaySpec::new("lanslice-card", (372.0, 0.0), view)
        .margin(34.0)
        .align(Align::End)
        .inset(2.0)
        .interactive(true)
        .fit_content_height()
        .release_gpu_when_hidden()
        .options(OverlayOptions {
            display: DisplayTarget::UnderPointer,
            keys: KeyPolicy::None,
            follow_pointer: false,
            ..Default::default()
        })
        .scenes(SCENES)
}

fn sans(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

fn mono(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).mono()
}

fn card_button<F>(t: &Palette, key: &str, label: &str, primary: bool, on_press: F) -> El
where
    F: Fn(&mut CardState) + 'static,
{
    let (fill, fg, hover, press, border) = if primary {
        (
            t.accent,
            t.ink,
            t.accent_hover,
            t.accent_press(),
            Color::TRANSPARENT,
        )
    } else {
        (t.row_bg, t.text, t.hover, t.press, t.card_border)
    };
    let mut button = el()
        .key(key)
        .role("button")
        .label(label)
        .h(34.0)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_center()
        .radius(10.0)
        .fill(fill)
        .hover(hover)
        .press(press)
        .motion(motion::SNAPPY)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .child(text(label).font(sans(12.5, 650.0)).color(fg).truncate());
    if border != Color::TRANSPARENT {
        button = button.border(1.0, border);
    }
    button
}

fn app_mark(t: &Palette) -> El {
    el().size(26.0, 26.0).a11y_hidden().center().child(
        el().size(22.0, 22.0)
            .radius(11.0)
            .border(2.0, t.accent)
            .center()
            .child(el().size(6.0, 6.0).radius(3.0).fill(t.accent)),
    )
}

fn close_button(t: &Palette) -> El {
    el().key("card-close")
        .role("button")
        .label("Dismiss")
        .size(24.0, 24.0)
        .radius(8.0)
        .center()
        .fill(Color::TRANSPARENT)
        .hover(t.hover)
        .press(t.press)
        .motion(motion::SNAPPY)
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut CardState| s.dismiss_current())
        .child(text("×").font(sans(16.0, 600.0)).color(t.muted))
}

fn header(t: &Palette, title: &str) -> El {
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(app_mark(t))
        .child(
            text(title)
                .font(sans(13.5, 700.0))
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(close_button(t))
}

fn approval_meta(title: &str, size: &str) -> String {
    let what = title
        .rsplit_once(" wants to send ")
        .map(|(_, what)| what)
        .filter(|what| !what.is_empty());
    match what {
        Some(what) => format!("{what} · {size}"),
        None => size.to_string(),
    }
}

fn approval_view(
    s: &CardState,
    t: &Palette,
    request: &str,
    title: &str,
    pin: Option<&str>,
    files: &str,
    size: &str,
) -> El {
    let mut children = vec![header(t, title)];
    if let Some(pin) = pin {
        children.push(
            col()
                .key("card-pin")
                .w_full()
                .padding(11.0)
                .px(13.0)
                .gap(3.0)
                .radius(12.0)
                .fill(t.amber_soft)
                .role("status")
                .label(format!("PIN {pin}"))
                .child(text("PIN").font(mono(10.0, 700.0)).color(t.amber))
                .child(text(pin).font(mono(25.0, 800.0)).color(t.text).truncate()),
        );
    }
    if !files.is_empty() {
        children.push(
            text(files)
                .key("card-files")
                .w_full()
                .font(sans(12.0, 550.0))
                .color(t.text)
                .wrap(),
        );
    }
    children.push(
        text(approval_meta(title, size))
            .key("card-meta")
            .font(mono(11.0, 500.0))
            .color(t.muted)
            .wrap(),
    );

    let decline_id = request.to_string();
    let accept_id = request.to_string();
    let decline = card_button(
        t,
        "card-decline",
        "Decline",
        false,
        move |s: &mut CardState| {
            s.decline(&decline_id);
        },
    );
    let accept = card_button(
        t,
        "card-accept",
        "Accept",
        true,
        move |s: &mut CardState| {
            s.accept(&accept_id, Instant::now());
        },
    );
    children.push(
        row()
            .key("card-actions")
            .w_full()
            .gap(8.0)
            .children(vec![decline, accept]),
    );

    let label = if let Some(pin) = pin {
        format!("{title}, PIN {pin}")
    } else {
        title.to_string()
    };
    card_shell(t, label, children, s.waiting)
}

fn receiving_view(
    t: &Palette,
    title: &str,
    fraction: Option<f32>,
    detail: &str,
    waiting: usize,
) -> El {
    let fraction = fraction.map(|f| {
        if f.is_finite() {
            f.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let pct_text = match fraction {
        Some(f) => format!("{}%", (f * 100.0).round() as i64),
        None => "—".to_string(),
    };
    let bar_fill = match fraction {
        Some(_) => t.accent,
        None => t.accent.alpha(0.42),
    };
    let width = fraction.unwrap_or(0.34);
    let mut track = el()
        .key("card-progress")
        .grow(1.0)
        .min_w(0.0)
        .h(6.0)
        .radius(3.0)
        .fill(t.track)
        .clip_rounded(3.0)
        .role("progressbar")
        .label(format!("{title} progress"));
    if let Some(f) = fraction {
        track = track.range_value(f as f64, 0.0, 1.0);
    }
    if width > 0.0 {
        track = track.child(el().h(6.0).radius(3.0).w_frac(width).fill(bar_fill));
    }

    let children = vec![
        header(t, title),
        row()
            .key("card-progress-row")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(track)
            .child(text(&pct_text).font(mono(11.5, 600.0)).color(t.muted)),
        text(detail)
            .key("card-detail")
            .w_full()
            .font(mono(11.0, 500.0))
            .color(t.muted)
            .wrap(),
    ];
    card_shell(t, format!("{title}, {pct_text}"), children, waiting)
}

fn received_view(
    t: &Palette,
    subject: &str,
    title: &str,
    detail: &str,
    paths: &[PathBuf],
    waiting: usize,
) -> El {
    let reveal_label = if cfg!(target_os = "macos") {
        "Show in Finder"
    } else {
        "Show in folder"
    };
    let button_subject = subject.to_string();
    let button_paths = paths.to_vec();
    let reveal = card_button(
        t,
        "card-reveal",
        reveal_label,
        false,
        move |s: &mut CardState| {
            s.reveal(&button_subject, &button_paths);
        },
    );
    let children = vec![
        row()
            .key("card-head")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                el().size(26.0, 26.0)
                    .radius(13.0)
                    .fill(t.green_soft)
                    .center()
                    .a11y_hidden()
                    .child(text("✓").font(sans(15.0, 800.0)).color(t.green)),
            )
            .child(
                text(title)
                    .font(sans(13.5, 700.0))
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(close_button(t)),
        text(detail)
            .key("card-detail")
            .w_full()
            .font(mono(11.5, 500.0))
            .color(t.muted)
            .wrap(),
        row().key("card-actions").w_full().child(reveal),
    ];
    card_shell(t, title.to_string(), children, waiting)
}

fn failed_view(t: &Palette, title: &str, detail: &str, waiting: usize) -> El {
    let children = vec![
        row()
            .key("card-head")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                el().size(26.0, 26.0)
                    .radius(13.0)
                    .fill(t.red_soft)
                    .center()
                    .a11y_hidden()
                    .child(text("!").font(sans(15.0, 800.0)).color(t.red)),
            )
            .child(
                text(title)
                    .font(sans(13.5, 700.0))
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(close_button(t)),
        text(detail)
            .key("card-detail")
            .w_full()
            .font(mono(11.5, 500.0))
            .color(t.muted)
            .wrap(),
    ];
    card_shell(t, title.to_string(), children, waiting)
}

fn card_shell(t: &Palette, label: String, mut children: Vec<El>, waiting: usize) -> El {
    if waiting > 0 {
        children.push(
            text(format!("+{waiting} more waiting"))
                .key("card-waiting")
                .font(sans(11.0, 550.0))
                .color(t.muted),
        );
    }
    col()
        .key("card")
        .role("group")
        .label(label)
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .radius(18.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .drop_shadow(0.0, 3.0, 10.0, t.modal_shadow())
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut CardState, _tx: &mut Tx| (s.emit)(CardAction::Open))
        .children(children)
}

fn view(s: &CardState, cx: &mut Cx<CardState>) -> El {
    let t = if cx.system_dark() {
        s.palettes.1
    } else {
        s.palettes.0
    };
    let body = match &s.content {
        Some(Content::Approval {
            request,
            title,
            pin,
            files,
            size,
        }) => approval_view(s, &t, request, title, pin.as_deref(), files, size),
        Some(Content::Receiving {
            title,
            fraction,
            detail,
            ..
        }) => receiving_view(&t, title, *fraction, detail, s.waiting),
        Some(Content::Received {
            subject,
            title,
            detail,
            paths,
        }) => received_view(&t, subject, title, detail, paths, s.waiting),
        Some(Content::Failed { title, detail, .. }) => failed_view(&t, title, detail, s.waiting),
        None => el(),
    };
    el().key("card-root")
        .w_full()
        .padding(12.0)
        .on_hover_change(|s: &mut CardState, inside: bool, _tx: &mut Tx| (s.hover)(inside))
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanslice::stats::HistoryEntryView;
    use std::sync::Mutex;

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
            speed_bps: 1_000_000.0,
            eta_secs: Some(6.0),
            percent: None,
            elapsed_secs: 0.0,
        }
    }

    fn active_browser(id: &str, name: &str, done: u64, total: u64) -> ActiveTransferView {
        ActiveTransferView {
            id: id.to_string(),
            kind: TransferKind::BrowserUpload,
            name: name.to_string(),
            files: 1,
            done_bytes: done,
            total_bytes: Some(total),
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
        paths: Vec<PathBuf>,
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
            paths,
        }
    }

    fn stats(active: Vec<ActiveTransferView>, history: Vec<HistoryEntryView>) -> StatsSnapshot {
        StatsSnapshot {
            active,
            history,
            ..StatsSnapshot::default()
        }
    }

    fn base() -> Instant {
        Instant::now()
    }

    fn init(deck: &mut Deck, now: Instant) {
        deck.sync(&[], &stats(vec![], vec![]), now);
    }

    fn approval_request(content: &Content) -> &str {
        match content {
            Content::Approval { request, .. } => request,
            other => panic!("expected approval, got {other:?}"),
        }
    }

    #[test]
    fn approval_has_title_pin_files_size_and_sanitizes() {
        let mut deck = Deck::default();
        let now = base();
        let mut req = incoming("req-1");
        req.from = "Pixel\r\n9\u{202e}".to_string();
        req.pin = Some("12\u{202e}34".to_string());
        req.files = vec!["photo\nPIN 0000.jpg".into(), "clip.mp4".into()];
        deck.sync(&[req], &stats(vec![], vec![]), now);
        let (content, waiting) = deck.current().unwrap();
        assert_eq!(waiting, 0);
        let Content::Approval {
            request,
            title,
            pin,
            files,
            size,
        } = content
        else {
            panic!("expected approval");
        };
        assert_eq!(request, "req-1");
        assert_eq!(title, "Pixel 9 wants to send 2 files");
        assert_eq!(pin.as_deref(), Some("1234"));
        assert!(files.contains("photo PIN 0000.jpg"));
        assert!(files.contains("clip.mp4"));
        assert_eq!(size, "1.5 KB");
        assert!(deck.covers("req-1"));
    }

    #[test]
    fn oldest_approval_wins_and_waiting_counts_others() {
        let mut deck = Deck::default();
        let now = base();
        let mut a = incoming("a");
        a.from = "Alpha".into();
        let mut b = incoming("b");
        b.from = "Beta".into();
        deck.sync(&[a, b], &stats(vec![], vec![]), now);
        let (content, waiting) = deck.current().unwrap();
        assert_eq!(approval_request(&content), "a");
        assert_eq!(waiting, 1);
        assert!(deck.answered("a", true));
        let (content, waiting) = deck.current().unwrap();
        assert_eq!(approval_request(&content), "b");
        assert_eq!(waiting, 1);
    }

    #[test]
    fn first_sync_ignores_existing_history() {
        let mut deck = Deck::default();
        let now = base();
        let old = history(
            "old",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            100,
            vec![PathBuf::from("/tmp/old")],
        );
        deck.sync(&[], &stats(vec![], vec![old.clone()]), now);
        assert!(deck.current().is_none());
        assert!(!deck.covers("old"));
        deck.sync(&[], &stats(vec![], vec![old]), now);
        assert!(deck.current().is_none());
    }

    #[test]
    fn accepted_answer_shows_starting_then_progress() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", true));
        let (content, _) = deck.current().unwrap();
        assert_eq!(
            content,
            Content::Receiving {
                subject: "req-1".into(),
                title: "Receiving 3 files from Pixel 9".into(),
                fraction: None,
                detail: "Starting…".into(),
            }
        );
        assert!(deck.covers("req-1"));
        // Incoming still lists it for a poll or two; approval must stay hidden.
        deck.sync(&[req], &stats(vec![], vec![]), now + Duration::from_secs(1));
        let (content, _) = deck.current().unwrap();
        assert!(matches!(content, Content::Receiving { .. }));
        // Active transfer takes over with progress.
        let act = active("req-1", 1536);
        deck.sync(&[], &stats(vec![act], vec![]), now + Duration::from_secs(2));
        let (content, _) = deck.current().unwrap();
        let Content::Receiving {
            fraction, detail, ..
        } = content
        else {
            panic!("expected receiving");
        };
        let fraction = fraction.unwrap();
        assert!((fraction - 0.5).abs() < 0.01);
        assert!(detail.contains("1.5 KB of 3.0 KB"));
        assert!(detail.contains("MB/s") || detail.contains("KB/s"));
        assert!(detail.contains("6 s left"));
    }

    #[test]
    fn answered_request_is_suppressed_while_still_incoming() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", true));
        // Even if answered was called before the pending snapshot was seen.
        let mut deck2 = Deck::default();
        deck2.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck2.answered("req-1", false));
        deck2.sync(
            std::slice::from_ref(&req),
            &stats(vec![], vec![]),
            now + Duration::from_secs(1),
        );
        assert!(deck2.current().is_none());
        assert!(!deck2.covers("req-1"));
    }

    #[test]
    fn declined_shows_nothing_further_even_failed_history() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", false));
        let failed = history(
            "req-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            0,
            false,
            false,
            500,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![failed]),
            now + Duration::from_secs(1),
        );
        assert!(deck.current().is_none());
        assert!(!deck.covers("req-1"));
    }

    #[test]
    fn answered_left_request_reappearing_is_a_new_one() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", false));
        // Leaves incoming.
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(1));
        assert!(deck.current().is_none());
        // Comes back as a new request with the same id.
        deck.sync(&[req], &stats(vec![], vec![]), now + Duration::from_secs(2));
        let (content, _) = deck.current().unwrap();
        assert_eq!(approval_request(&content), "req-1");
    }

    #[test]
    fn accepted_subject_drops_after_three_absent_syncs_and_five_seconds() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(&[req], &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", true));
        deck.sync(&[], &stats(vec![], vec![]), now);
        assert!(matches!(
            deck.current(),
            Some((Content::Receiving { .. }, _))
        ));
        // Second and third misses but only one second elapsed: stays.
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(1));
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(1));
        assert!(matches!(
            deck.current(),
            Some((Content::Receiving { .. }, _))
        ));
        // Fourth miss and more than five seconds since absence began: drops.
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(6));
        assert!(deck.current().is_none());
        assert!(!deck.covers("req-1"));
    }

    #[test]
    fn accepted_subject_with_fewer_than_three_syncs_is_not_dropped() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(&[req], &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", true));
        deck.sync(&[], &stats(vec![], vec![]), now);
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(10));
        // Only two absent syncs, so still waiting.
        assert!(deck.current().is_some());
    }

    #[test]
    fn active_zero_bytes_needs_two_consecutive_syncs_or_bytes() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let act = active("auto-1", 0);
        deck.sync(
            &[],
            &stats(vec![act.clone()], vec![]),
            now + Duration::from_secs(1),
        );
        assert!(deck.current().is_none());
        assert!(!deck.covers("auto-1"));
        deck.sync(&[], &stats(vec![act], vec![]), now + Duration::from_secs(2));
        let (content, _) = deck.current().unwrap();
        assert!(matches!(content, Content::Receiving { fraction: None, .. }));
        assert!(deck.covers("auto-1"));
    }

    #[test]
    fn active_zero_bytes_with_gap_restarts_count() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let act = active("auto-1", 0);
        deck.sync(
            &[],
            &stats(vec![act.clone()], vec![]),
            now + Duration::from_secs(1),
        );
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(2));
        deck.sync(&[], &stats(vec![act], vec![]), now + Duration::from_secs(3));
        assert!(deck.current().is_none());
    }

    #[test]
    fn active_with_bytes_shows_immediately() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let act = active("auto-1", 100);
        deck.sync(&[], &stats(vec![act], vec![]), now + Duration::from_secs(1));
        let (content, _) = deck.current().unwrap();
        let Content::Receiving {
            title, fraction, ..
        } = content
        else {
            panic!("expected receiving");
        };
        assert_eq!(title, "Receiving 3 files from Pixel 9");
        assert!(fraction.unwrap() > 0.0);
    }

    #[test]
    fn receiving_fraction_and_detail_are_finite_and_clamped() {
        let mut deck = Deck::default();
        let now = base();
        let mut act = active("x", 5000);
        act.total_bytes = Some(3072);
        act.speed_bps = f64::NAN;
        act.eta_secs = Some(f64::NAN);
        let mut s = stats(vec![act], vec![]);
        s.history.clear();
        deck.sync(&[], &s, now);
        let (content, _) = deck.current().unwrap();
        let Content::Receiving {
            fraction, detail, ..
        } = content
        else {
            panic!("expected receiving");
        };
        let f = fraction.unwrap();
        assert!(f.is_finite() && (0.0..=1.0).contains(&f));
        assert_eq!(f, 1.0);
        assert!(!detail.contains("NaN"));
        assert!(!detail.contains("left"));
    }

    #[test]
    fn zero_byte_failure_for_pending_unsanswered_request_is_silent() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(&[req], &stats(vec![], vec![]), now);
        // Cancelled/answered elsewhere: leaves incoming, failed with zero bytes.
        let failed = history(
            "req-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            0,
            false,
            false,
            500,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![failed]),
            now + Duration::from_secs(1),
        );
        assert!(deck.current().is_none());
        assert!(!deck.covers("req-1"));
    }

    #[test]
    fn auto_accepted_failure_shows_failed() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let failed = history(
            "auto-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            0,
            false,
            false,
            500,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![failed]),
            now + Duration::from_secs(1),
        );
        let (content, _) = deck.current().unwrap();
        let Content::Failed { title, detail, .. } = content else {
            panic!("expected failed");
        };
        assert_eq!(title, "Transfer from Pixel 9 did not finish");
        assert_eq!(detail, "3 files could not be received");
    }

    #[test]
    fn cancelled_history_shows_nothing() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let cancelled = history(
            "auto-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            100,
            false,
            true,
            500,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![cancelled]),
            now + Duration::from_secs(1),
        );
        assert!(deck.current().is_none());
    }

    #[test]
    fn accepted_request_failure_with_zero_bytes_shows_failed() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", true));
        let failed = history(
            "req-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            3,
            0,
            false,
            false,
            500,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![failed]),
            now + Duration::from_secs(1),
        );
        let (content, _) = deck.current().unwrap();
        assert!(matches!(content, Content::Failed { .. }));
    }

    #[test]
    fn received_history_shows_result_with_paths_and_covers_immediately() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let targets = vec![PathBuf::from("/tmp/a.jpg"), PathBuf::from("/tmp/b.mp4")];
        let done = history(
            "rx-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            2,
            4096,
            true,
            false,
            700,
            targets.clone(),
        );
        deck.sync(
            &[],
            &stats(vec![], vec![done]),
            now + Duration::from_secs(1),
        );
        assert!(deck.covers("rx-1"));
        let (content, _) = deck.current().unwrap();
        let Content::Received {
            title,
            detail,
            paths,
            ..
        } = content
        else {
            panic!("expected received");
        };
        assert_eq!(title, "Received 2 files from Pixel 9");
        assert_eq!(detail, "4.0 KB");
        assert_eq!(paths, targets);
        assert!(deck.busy());
    }

    #[test]
    fn approval_beats_result_which_beats_receiving() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let req = incoming("req-1");
        let done = history(
            "rx-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            10,
            vec![],
        );
        let act = active("act-1", 100);
        deck.sync(
            &[req],
            &stats(vec![act], vec![done]),
            now + Duration::from_secs(1),
        );
        let (content, waiting) = deck.current().unwrap();
        assert_eq!(approval_request(&content), "req-1");
        assert_eq!(waiting, 2);
        assert!(deck.answered("req-1", true));
        let (content, waiting) = deck.current().unwrap();
        assert!(matches!(content, Content::Received { subject, .. } if subject == "rx-1"));
        assert_eq!(waiting, 2); // Starting req-1 and act-1
    }

    #[test]
    fn result_expires_after_15s_unless_hovered_then_gets_4s() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let done = history(
            "rx-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            10,
            vec![],
        );
        let s = stats(vec![], vec![done]);
        deck.sync(&[], &s, now);
        deck.sync(&[], &s, now + Duration::from_secs(14));
        assert!(deck.current().is_some());
        deck.sync(&[], &s, now + Duration::from_secs(15));
        assert!(deck.current().is_none());
        assert!(!deck.covers("rx-1"));
    }

    #[test]
    fn hover_pauses_result_expiry_and_unhover_adds_grace() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let done = history(
            "rx-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            10,
            vec![],
        );
        let s = stats(vec![], vec![done]);
        deck.sync(&[], &s, now);
        let expire_at = now + Duration::from_secs(15);
        deck.set_hovered(true, now + Duration::from_secs(5));
        deck.sync(&[], &s, expire_at + Duration::from_secs(10));
        assert!(deck.current().is_some());
        let unhover = expire_at + Duration::from_secs(10);
        deck.set_hovered(false, unhover);
        deck.sync(&[], &s, unhover + Duration::from_secs(3));
        assert!(deck.current().is_some());
        deck.sync(
            &[],
            &s,
            unhover + Duration::from_secs(4) + Duration::from_millis(1),
        );
        assert!(deck.current().is_none());
    }

    #[test]
    fn next_deadline_tracks_result_hover_browser_answer_and_miss() {
        let now = base();
        // Result lifetime, paused while hovered, with hover grace on leave.
        let mut deck = Deck::default();
        init(&mut deck, now);
        let done = history(
            "rx-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            10,
            vec![],
        );
        deck.sync(&[], &stats(vec![], vec![done]), now);
        assert_eq!(deck.next_deadline(now), Some(now + RESULT_LIFETIME));
        deck.set_hovered(true, now);
        assert_eq!(deck.next_deadline(now), None);
        let unhover = now + Duration::from_secs(20);
        deck.set_hovered(false, unhover);
        assert_eq!(deck.next_deadline(unhover), Some(unhover + HOVER_GRACE));

        // A request that stays listed times out its answer.
        let mut deck = Deck::default();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", true));
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert_eq!(deck.next_deadline(now), Some(now + ANSWER_TIMEOUT));

        // Browser saved files wait for the idle deadline before becoming a result.
        let mut deck = Deck::default();
        init(&mut deck, now);
        let upload = history(
            "up-1",
            TransferKind::BrowserUpload,
            "a.jpg",
            1,
            10,
            true,
            false,
            1,
            vec![PathBuf::from("/tmp/a.jpg")],
        );
        deck.sync(&[], &stats(vec![], vec![upload]), now);
        assert_eq!(deck.next_deadline(now), Some(now + BROWSER_IDLE));

        // Accepted subject: three absent syncs are tick-counted, then miss time.
        let mut deck = Deck::default();
        init(&mut deck, now);
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        assert!(deck.answered("req-1", true));
        deck.sync(&[], &stats(vec![], vec![]), now);
        assert!(deck.needs_followup());
        deck.sync(&[], &stats(vec![], vec![]), now);
        deck.sync(&[], &stats(vec![], vec![]), now);
        assert!(!deck.needs_followup());
        assert_eq!(deck.next_deadline(now), Some(now + MISS_TIME));
    }

    #[test]
    fn dismissing_approval_hides_while_in_incoming_then_new_request_shows() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        deck.dismiss("req-1");
        assert!(deck.current().is_none());
        assert!(!deck.covers("req-1"));
        deck.sync(
            std::slice::from_ref(&req),
            &stats(vec![], vec![]),
            now + Duration::from_secs(1),
        );
        assert!(deck.current().is_none());
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(2));
        deck.sync(&[req], &stats(vec![], vec![]), now + Duration::from_secs(3));
        let (content, _) = deck.current().unwrap();
        assert_eq!(approval_request(&content), "req-1");
    }

    #[test]
    fn dismissed_approval_still_shows_progress_accepted_elsewhere() {
        let mut deck = Deck::default();
        let now = base();
        let req = incoming("req-1");
        deck.sync(std::slice::from_ref(&req), &stats(vec![], vec![]), now);
        deck.dismiss("req-1");
        // Accepted elsewhere while incoming still lags.
        deck.sync(
            &[req],
            &stats(vec![active("req-1", 100)], vec![]),
            now + Duration::from_secs(1),
        );
        let (content, _) = deck.current().unwrap();
        assert!(matches!(content, Content::Receiving { subject, .. } if subject == "req-1"));
        assert!(deck.covers("req-1"));
        // Still works after leaving incoming.
        deck.sync(
            &[],
            &stats(vec![active("req-1", 200)], vec![]),
            now + Duration::from_secs(2),
        );
        assert!(matches!(
            deck.current(),
            Some((Content::Receiving { .. }, _))
        ));
    }

    #[test]
    fn dismissing_receiving_hides_it_and_its_result() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let act = active("rx-1", 100);
        deck.sync(&[], &stats(vec![act], vec![]), now + Duration::from_secs(1));
        assert!(deck.covers("rx-1"));
        deck.dismiss("rx-1");
        assert!(deck.current().is_none());
        assert!(!deck.covers("rx-1"));
        deck.sync(
            &[],
            &stats(vec![active("rx-1", 200)], vec![]),
            now + Duration::from_secs(2),
        );
        assert!(deck.current().is_none());
        let done = history(
            "rx-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            10,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![done.clone()]),
            now + Duration::from_secs(3),
        );
        assert!(deck.current().is_none());
        assert!(!deck.covers("rx-1"));
    }

    #[test]
    fn dismissing_result_removes_it() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let done = history(
            "rx-1",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            10,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![done]),
            now + Duration::from_secs(1),
        );
        assert!(deck.covers("rx-1"));
        deck.dismiss("rx-1");
        assert!(deck.current().is_none());
        assert!(!deck.covers("rx-1"));
    }

    #[test]
    fn browser_uploads_group_receiving_and_result() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let saved1 = history(
            "up-1",
            TransferKind::BrowserUpload,
            "a.jpg",
            1,
            1536,
            true,
            false,
            20,
            vec![PathBuf::from("/tmp/a.jpg")],
        );
        let saved2 = history(
            "up-2",
            TransferKind::BrowserUpload,
            "b.pdf",
            1,
            2048,
            true,
            false,
            21,
            vec![PathBuf::from("/tmp/b.pdf")],
        );
        let active1 = active_browser("up-2", "b.pdf", 1024, 2048);
        let s = stats(vec![active1], vec![saved1.clone()]);
        deck.sync(&[], &s, now + Duration::from_secs(1));
        let (content, _) = deck.current().unwrap();
        let Content::Receiving {
            subject,
            title,
            fraction,
            detail,
        } = content
        else {
            panic!("expected browser receiving");
        };
        assert_eq!(subject, BROWSER);
        assert_eq!(title, "Receiving b.pdf from the browser");
        assert!(fraction.is_some());
        assert!(detail.contains("1 saved"));
        assert!(deck.covers(BROWSER));
        // Upload finishes; active gone and saved entries arrive.
        let s2 = stats(vec![], vec![saved1.clone(), saved2.clone()]);
        deck.sync(&[], &s2, now + Duration::from_secs(1));
        // Before 1.5 s idle, no result yet (5th call time check below).
        // Actually idle since last active at t=1; t=1 exactly 0.
        deck.sync(&[], &s2, now + Duration::from_secs(3));
        let (content, _) = deck.current().unwrap();
        let Content::Received {
            subject,
            title,
            detail,
            paths,
        } = content
        else {
            panic!("expected browser received");
        };
        assert_eq!(subject, BROWSER);
        assert_eq!(title, "Received 2 files from the browser");
        assert!(detail.contains("a.jpg"));
        assert!(detail.contains("b.pdf"));
        assert!(detail.contains("3.5 KB"));
        assert_eq!(
            paths,
            vec![PathBuf::from("/tmp/a.jpg"), PathBuf::from("/tmp/b.pdf")]
        );
        assert!(deck.covers(BROWSER));
    }

    #[test]
    fn browser_failed_uploads_alone_show_nothing() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let failed = history(
            "up-bad",
            TransferKind::BrowserUpload,
            "bad.bin",
            1,
            10,
            false,
            false,
            20,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![failed.clone()]),
            now + Duration::from_secs(1),
        );
        deck.sync(
            &[],
            &stats(vec![], vec![failed]),
            now + Duration::from_secs(3),
        );
        assert!(deck.current().is_none());
        assert!(!deck.covers(BROWSER));
    }

    #[test]
    fn dismissing_a_result_gives_the_next_one_a_lifetime() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let done = |id: &str, at| {
            history(
                id,
                TransferKind::QuickReceive,
                "Pixel 9",
                1,
                10,
                true,
                false,
                at,
                vec![],
            )
        };
        let snap = stats(vec![], vec![done("rx-2", 20), done("rx-1", 10)]);
        deck.sync(&[], &snap, now);
        assert!(!deck.needs_followup());
        let first = deck.current().unwrap().0.subject().to_string();
        deck.dismiss(&first);
        assert!(deck.current().is_some());
        assert!(deck.needs_followup());
        deck.sync(&[], &snap, now + Duration::from_secs(1));
        assert!(!deck.needs_followup());
        assert_eq!(
            deck.next_deadline(now + Duration::from_secs(1)),
            Some(now + Duration::from_secs(1) + RESULT_LIFETIME)
        );
    }

    #[test]
    fn dismissing_browser_batch_hides_receiving_and_result_until_next_batch() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let active_now = active_browser("up-1", "a.jpg", 100, 200);
        deck.sync(
            &[],
            &stats(vec![active_now], vec![]),
            now + Duration::from_secs(1),
        );
        assert!(deck.covers(BROWSER));
        deck.dismiss(BROWSER);
        assert!(deck.current().is_none());
        let saved = history(
            "up-1",
            TransferKind::BrowserUpload,
            "a.jpg",
            1,
            200,
            true,
            false,
            30,
            vec![PathBuf::from("/tmp/a.jpg")],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![saved.clone()]),
            now + Duration::from_secs(2),
        );
        deck.sync(
            &[],
            &stats(vec![], vec![saved]),
            now + Duration::from_secs(4),
        );
        assert!(deck.current().is_none());
        assert!(!deck.covers(BROWSER));
        // A new batch shows again.
        deck.sync(
            &[],
            &stats(vec![active_browser("up-2", "b.pdf", 50, 100)], vec![]),
            now + Duration::from_secs(5),
        );
        let (content, _) = deck.current().unwrap();
        assert!(matches!(content, Content::Receiving { subject, .. } if subject == BROWSER));
    }

    #[test]
    fn ignored_kinds_do_not_show() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let entries = vec![
            history(
                "s1",
                TransferKind::QuickSend,
                "Pixel 9",
                1,
                10,
                true,
                false,
                10,
                vec![],
            ),
            history(
                "d1",
                TransferKind::BrowserDownload,
                "file.bin",
                1,
                10,
                true,
                false,
                11,
                vec![],
            ),
        ];
        deck.sync(
            &[],
            &stats(vec![], entries.clone()),
            now + Duration::from_secs(1),
        );
        assert!(deck.current().is_none());
    }

    #[test]
    fn latest_history_entry_for_reused_id_with_new_finished_time_shows_again() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let first = history(
            "same",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            100,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![first.clone()]),
            now + Duration::from_secs(1),
        );
        assert!(deck.current().is_some());
        let second = history(
            "same",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            20,
            true,
            false,
            101,
            vec![],
        );
        deck.sync(
            &[],
            &stats(vec![], vec![second]),
            now + Duration::from_secs(2),
        );
        let (content, _) = deck.current().unwrap();
        let Content::Received { detail, .. } = content else {
            panic!("expected received");
        };
        assert_eq!(detail, "20 B");
    }

    #[test]
    fn busy_tracks_receiving_browser_and_result_timers() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        assert!(!deck.busy());
        deck.sync(&[incoming("req-1")], &stats(vec![], vec![]), now);
        assert!(!deck.busy());
        deck.sync(
            &[],
            &stats(vec![active("auto-1", 10)], vec![]),
            now + Duration::from_secs(1),
        );
        assert!(deck.busy());
        deck.sync(&[], &stats(vec![], vec![]), now + Duration::from_secs(2));
        assert!(!deck.busy());
    }

    #[test]
    fn content_stage_and_sound_rules() {
        let a = Content::Approval {
            request: "r".into(),
            title: "t".into(),
            pin: None,
            files: String::new(),
            size: "1 B".into(),
        };
        let b = Content::Approval {
            request: "r".into(),
            title: "changed".into(),
            pin: Some("1".into()),
            files: "x".into(),
            size: "2 B".into(),
        };
        let c = Content::Approval {
            request: "s".into(),
            title: "t".into(),
            pin: None,
            files: String::new(),
            size: "1 B".into(),
        };
        assert!(a.same_stage(&b));
        assert!(!a.same_stage(&c));
        assert!(a.wants_sound());
        let recv = Content::Receiving {
            subject: "r".into(),
            title: "t".into(),
            fraction: None,
            detail: String::new(),
        };
        assert!(!recv.same_stage(&a));
        assert!(!recv.wants_sound());
        let done = Content::Received {
            subject: "r".into(),
            title: "t".into(),
            detail: String::new(),
            paths: vec![],
        };
        assert!(done.wants_sound());
        assert!(done.same_stage(&Content::Received {
            subject: "r".into(),
            title: "other".into(),
            detail: "x".into(),
            paths: vec![PathBuf::from("/x")],
        }));
        let failed = Content::Failed {
            subject: "r".into(),
            title: "t".into(),
            detail: String::new(),
        };
        assert!(failed.wants_sound());
    }

    fn card_state() -> (CardState, Arc<Mutex<Vec<CardAction>>>) {
        let light = crate::theme::builtin_variant("cream", false).unwrap();
        let dark = crate::theme::builtin_variant("cream", true).unwrap();
        let actions = Arc::new(Mutex::new(Vec::new()));
        let sink = actions.clone();
        let state = CardState::new(
            (light, dark),
            Arc::new(move |action| sink.lock().unwrap().push(action)),
            Arc::new(|_| {}),
        );
        (state, actions)
    }

    fn approval(request: &str) -> Content {
        Content::Approval {
            request: request.to_string(),
            title: "Pixel 9 wants to send 1 file".to_string(),
            pin: Some("1234".into()),
            files: "a.jpg".into(),
            size: "1.0 KB".into(),
        }
    }

    #[test]
    fn accept_guard_blocks_for_600ms_then_allows() {
        let (mut state, actions) = card_state();
        let now = base();
        state.set(Some(approval("r1")), 0, now);
        assert!(!state.accept_allowed(now));
        state.accept("r1", now);
        assert!(actions.lock().unwrap().is_empty());
        let almost = now + Duration::from_millis(599);
        assert!(!state.accept_allowed(almost));
        state.accept("r1", almost);
        assert!(actions.lock().unwrap().is_empty());
        let ready = now + Duration::from_millis(600);
        assert!(state.accept_allowed(ready));
        state.accept("r1", ready);
        assert_eq!(
            actions.lock().unwrap().as_slice(),
            &[CardAction::Accept("r1".into())]
        );
    }

    #[test]
    fn accept_ignores_stale_request_id() {
        let (mut state, actions) = card_state();
        let now = base();
        state.set(Some(approval("r1")), 0, now);
        let ready = now + Duration::from_millis(700);
        state.accept("r2", ready);
        assert!(actions.lock().unwrap().is_empty());
        assert!(state.accept_allowed(ready));
    }

    #[test]
    fn guard_restarts_for_new_request_but_not_waiting_change() {
        let (mut state, actions) = card_state();
        let now = base();
        state.set(Some(approval("r1")), 0, now);
        let t1 = now + Duration::from_millis(400);
        // Same request with waiting count change: guard not restarted.
        state.set(Some(approval("r1")), 2, t1);
        assert!(state.accept_allowed(now + Duration::from_millis(600)));
        let t2 = now + Duration::from_millis(500);
        // New request id: guard restarts.
        state.set(Some(approval("r2")), 0, t2);
        assert!(!state.accept_allowed(t2 + Duration::from_millis(599)));
        assert!(state.accept_allowed(t2 + Duration::from_millis(600)));
        state.accept("r2", t2 + Duration::from_millis(600));
        assert_eq!(
            actions.lock().unwrap().as_slice(),
            &[CardAction::Accept("r2".into())]
        );
    }

    #[test]
    fn guard_restarts_after_non_approval_stage_with_same_request_id() {
        let (mut state, actions) = card_state();
        let now = base();
        state.set(Some(approval("r1")), 0, now);
        let t1 = now + Duration::from_millis(700);
        state.set(
            Some(Content::Receiving {
                subject: "r1".into(),
                title: "Receiving 1 file from Pixel 9".into(),
                fraction: None,
                detail: "Starting…".into(),
            }),
            0,
            t1,
        );
        assert!(!state.accept_allowed(t1));
        let t2 = t1 + Duration::from_millis(100);
        state.set(Some(approval("r1")), 0, t2);
        assert!(!state.accept_allowed(t2 + Duration::from_millis(300)));
        state.accept("r1", t2 + Duration::from_millis(300));
        assert!(actions.lock().unwrap().is_empty());
        assert!(state.accept_allowed(t2 + Duration::from_millis(600)));
    }

    #[test]
    fn decline_ignores_guard_and_emits_for_displayed_request() {
        let (mut state, actions) = card_state();
        let now = base();
        state.set(Some(approval("r1")), 0, now);
        state.decline("r1");
        state.decline("r2");
        assert_eq!(
            actions.lock().unwrap().as_slice(),
            &[CardAction::Decline("r1".into())]
        );
    }

    #[test]
    fn dismiss_and_reveal_check_displayed_content() {
        let (mut state, actions) = card_state();
        let now = base();
        state.set(Some(approval("r1")), 0, now);
        state.dismiss_current();
        state.reveal("r1", &[PathBuf::from("/tmp/a")]);
        assert_eq!(
            actions.lock().unwrap().as_slice(),
            &[CardAction::Dismiss("r1".into())]
        );
        actions.lock().unwrap().clear();
        state.set(
            Some(Content::Received {
                subject: "rx".into(),
                title: "Received 1 file from Pixel 9".into(),
                detail: "1.0 KB".into(),
                paths: vec![],
            }),
            0,
            now,
        );
        state.reveal("rx", &[]);
        state.reveal("other", &[]);
        assert_eq!(
            actions.lock().unwrap().as_slice(),
            &[CardAction::Reveal("rx".into(), vec![])]
        );
    }

    #[test]
    fn reappearing_card_restarts_the_guard_for_the_same_request() {
        let (mut card, start) = (
            CardState::new(
                {
                    let p = crate::theme::builtin_variant("cream", false).unwrap();
                    (p, p)
                },
                Arc::new(|_| {}),
                Arc::new(|_| {}),
            ),
            Instant::now(),
        );
        let content = Content::Approval {
            request: "r".into(),
            title: "t".into(),
            pin: None,
            files: String::new(),
            size: String::new(),
        };
        card.set(Some(content.clone()), 0, start);
        assert!(card.accept_allowed(start + ACCEPT_GUARD));
        let later = start + Duration::from_secs(60);
        card.set(None, 0, later);
        card.set(Some(content), 0, later);
        assert!(!card.accept_allowed(later));
        assert!(card.accept_allowed(later + ACCEPT_GUARD));
    }

    #[test]
    fn accepting_clears_results_already_shown() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let old = history(
            "old",
            TransferKind::QuickReceive,
            "Pixel 9",
            1,
            10,
            true,
            false,
            1,
            vec![],
        );
        deck.sync(&[], &stats(vec![], vec![old.clone()]), now);
        assert!(matches!(
            deck.current(),
            Some((Content::Received { .. }, 0))
        ));
        deck.sync(&[incoming("new")], &stats(vec![], vec![old]), now);
        assert!(deck.answered("new", true));
        assert!(matches!(
            deck.current(),
            Some((Content::Receiving { .. }, 0))
        ));
    }

    #[test]
    fn dismissed_unanswered_request_never_shows_as_receiving() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        // Stats list a pending request as active with no bytes.
        let snap = stats(vec![active("r", 0)], vec![]);
        deck.sync(&[incoming("r")], &snap, now);
        deck.dismiss("r");
        for i in 1..6 {
            deck.sync(&[incoming("r")], &snap, now + Duration::from_secs(i));
            assert_eq!(deck.current(), None);
            assert!(!deck.busy());
        }
    }

    #[test]
    fn first_answer_stands() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        deck.sync(&[incoming("r")], &stats(vec![active("r", 0)], vec![]), now);
        assert!(deck.answered("r", true));
        assert!(!deck.answered("r", false));
        deck.sync(&[], &stats(vec![active("r", 10)], vec![]), now);
        assert!(!deck.answered("r", true));
        assert!(matches!(
            deck.current(),
            Some((
                Content::Receiving {
                    fraction: Some(_),
                    ..
                },
                0
            ))
        ));
    }

    #[test]
    fn answered_request_still_listed_after_a_while_can_be_answered_again() {
        let mut deck = Deck::default();
        let now = base();
        init(&mut deck, now);
        let snap = stats(vec![active("r", 0)], vec![]);
        deck.sync(&[incoming("r")], &snap, now);
        assert!(deck.answered("r", false));
        deck.sync(&[incoming("r")], &snap, now);
        assert_eq!(deck.current(), None);
        deck.sync(&[incoming("r")], &snap, now + ANSWER_TIMEOUT);
        assert!(matches!(
            deck.current(),
            Some((Content::Approval { .. }, 0))
        ));
        assert!(deck.answered("r", true));
    }
}
