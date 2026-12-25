//! Native Android Quick Share integration.
//!
//! All cryptography, protobuf framing, mDNS, BLE and QR-token matching live in
//! the pinned `rqs_lib` engine (asulwer/rquickshare). This module is the
//! terminal front end (receive prompts + progress, CLI send flow) and the shared
//! [`QuickService`] that lets the web UI discover devices and send files using
//! the same engine instance that receives them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::OpenOptions;
use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context};
use rqs_lib::channel::{
    subscribe_progress, ChannelAction, ChannelDirection, ChannelMessage, ProgressGate, TransferType,
};
use rqs_lib::{EndpointInfo, OutboundPayload, SendInfo, State, TextPayloadType, Visibility, RQS};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

use crate::qr::{render_svg, render_terminal};
use crate::stats::{Stats, TransferKind};
use crate::term::Term;
use crate::util::{ellipsize, human_size, terminal_safe};

fn send_action(tx: &broadcast::Sender<ChannelMessage>, id: &str, action: ChannelAction) {
    let _ = tx.send(ChannelMessage {
        id: id.to_owned(),
        direction: ChannelDirection::FrontToLib,
        action: Some(action),
        ..Default::default()
    });
}

fn plural_files(n: usize) -> &'static str {
    if n == 1 {
        "file"
    } else {
        "files"
    }
}

/// Delay before each mDNS re-announcement after a receiver starts: 2 s for the
/// first, then every 8 s while announcements still land within the first two
/// minutes, then every 30 s for as long as the receiver keeps running.
fn reannounce_delay(elapsed: Duration) -> Duration {
    const FIRST: Duration = Duration::from_secs(2);
    const FAST: Duration = Duration::from_secs(8);
    const FAST_WINDOW: Duration = Duration::from_secs(120);
    const SLOW: Duration = Duration::from_secs(30);
    if elapsed.is_zero() {
        FIRST
    } else if elapsed.saturating_add(FAST) <= FAST_WINDOW {
        FAST
    } else {
        SLOW
    }
}

fn source_name(cm: &ChannelMessage) -> String {
    cm.meta
        .as_ref()
        .and_then(|m| m.source.as_ref())
        .map(|s| terminal_safe(s.name.trim()).trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "an unknown device".to_string())
}

async fn recv_line(rx: &mut Option<mpsc::UnboundedReceiver<String>>) -> Option<String> {
    match rx {
        Some(r) => r.recv().await,
        None => std::future::pending().await,
    }
}

fn spawn_stdin_lines() -> mpsc::UnboundedReceiver<String> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        loop {
            let mut line = String::new();
            match stdin.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                    if tx.send(trimmed).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    rx
}

fn prompt_user(prompt: &str) {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
}

// ===========================================================================
// Receiving
// ===========================================================================

// ===========================================================================
// Shared Quick Share service (receive + web send)
// ===========================================================================

/// How a running receiver handles an inbound consent request.
#[derive(Clone, Debug, Default)]
pub struct ReceivePolicy {
    /// CLI `--yes`: accept every transfer without asking.
    pub auto_accept: bool,
    /// CLI terminal prompt (`AutoAccept` must be false).
    pub interactive: bool,
    /// GUI: enqueue the request for the in-app approval card instead of asking
    /// on stdin.
    pub gui_approval: bool,
    /// CIDRs whose currently connected network may auto-accept transfers.
    pub trusted_networks: Vec<String>,
}

impl ReceivePolicy {
    pub fn cli(auto_accept: bool, interactive: bool) -> Self {
        Self {
            auto_accept,
            interactive,
            gui_approval: false,
            trusted_networks: Vec::new(),
        }
    }

    /// GUI receiver: never auto-accept on an untrusted network; ask in-app.
    pub fn gui(trusted_networks: Vec<String>) -> Self {
        Self {
            auto_accept: false,
            interactive: false,
            gui_approval: true,
            trusted_networks,
        }
    }

    fn auto_accepts_now(&self) -> bool {
        self.auto_accept
            || (!self.trusted_networks.is_empty()
                && crate::net::current_network_is_trusted(&self.trusted_networks))
    }
}

/// A running Quick Share receiver plus the shared service the web UI uses to
/// discover nearby devices and send files. Dropping it leaves cleanup to the
/// caller; call [`QuickReceiver::stop`] on shutdown.
pub struct QuickReceiver {
    service: Arc<QuickService>,
    ui_task: JoinHandle<()>,
    reannounce_task: JoinHandle<()>,
}

impl QuickReceiver {
    /// Start advertising as a Quick Share receiver and begin accepting
    /// transfers into `share_dir`. `interactive` means a terminal prompt can
    /// be shown; when it is false, `auto_accept` must be true.
    pub async fn start(
        share_dir: PathBuf,
        device_name: String,
        auto_accept: bool,
        interactive: bool,
        quiet: bool,
    ) -> anyhow::Result<Self> {
        Self::start_with_stats(
            share_dir,
            device_name,
            auto_accept,
            interactive,
            quiet,
            None,
        )
        .await
    }

    /// Like [`QuickReceiver::start`], optionally recording transferred files
    /// and bytes into shared session [`Stats`].
    pub async fn start_with_stats(
        share_dir: PathBuf,
        device_name: String,
        auto_accept: bool,
        interactive: bool,
        quiet: bool,
        stats: Option<Arc<Stats>>,
    ) -> anyhow::Result<Self> {
        Self::start_with_policy(
            share_dir,
            device_name,
            ReceivePolicy::cli(auto_accept, interactive),
            quiet,
            stats,
        )
        .await
    }

    /// Start a visible receiver with explicit consent policy (CLI auto/prompt
    /// or GUI approval/trusted-networks).
    pub async fn start_with_policy(
        share_dir: PathBuf,
        device_name: String,
        policy: ReceivePolicy,
        quiet: bool,
        stats: Option<Arc<Stats>>,
    ) -> anyhow::Result<Self> {
        // Resolve once up front so both the engine and our receive UI use the
        // same absolute directory and saved paths are always absolute.
        let share_dir = absolutize_path(&share_dir);
        let mut rqs = RQS::new(Visibility::Visible, None, Some(share_dir.clone()));
        rqs.set_device_name(Some(device_name));
        let (send_tx, _ble_rx) = match rqs.run().await {
            Ok(v) => v,
            Err(e) => {
                // `run` may have spawned the TCP/mDNS tasks before failing;
                // cancel and reap them so a retry does not stack engines.
                rqs.stop_discovery();
                let _ = tokio::time::timeout(Duration::from_secs(5), rqs.stop()).await;
                return Err(e).context("could not start the Quick Share receiver");
            }
        };

        let service = QuickService::new(rqs, send_tx, stats.clone());
        let action_tx = service.msg_tx.clone();
        let state_rx = action_tx.subscribe();
        let ui = ReceiveUi::new(share_dir, service.clone(), policy, quiet, stats);
        let ui_task = tokio::spawn(async move { ui.run(state_rx, action_tx).await });

        // Android Quick Share can miss an mDNS record that was announced before
        // it started browsing (rqs_lib documents this alongside its BLE-triggered
        // re-announce). The BLE listener is only a trigger when Bluetooth is
        // available and permitted, so refresh the record periodically as well:
        // soon after startup, often for the first couple of minutes while phones
        // are still opening their browsers, then slowly while we stay running.
        let reannounce_service = Arc::downgrade(&service);
        let reannounce_task = tokio::spawn(async move {
            let mut elapsed = Duration::ZERO;
            loop {
                let delay = reannounce_delay(elapsed);
                tokio::time::sleep(delay).await;
                elapsed = elapsed.saturating_add(delay);
                let Some(svc) = reannounce_service.upgrade() else {
                    break;
                };
                svc.reannounce().await;
            }
        });

        Ok(Self {
            service,
            ui_task,
            reannounce_task,
        })
    }

    /// Shared handle used by the web API to discover devices and send files.
    pub fn service(&self) -> Arc<QuickService> {
        self.service.clone()
    }

    /// Stop discovery and the engine with a bounded wait so mDNS/Bluetooth
    /// teardown can never wedge the process.
    pub async fn stop(mut self) {
        self.ui_task.abort();
        self.reannounce_task.abort();
        let _ = (&mut self.ui_task).await;
        let _ = (&mut self.reannounce_task).await;
        self.service.stop_engine().await;
    }
}

/// Standalone send-only Quick Share service: invisible advertisement, no web
/// server, and no inbound receive UI. Used by callers that only need to discover
/// and send.
pub struct QuickSender {
    service: Arc<QuickService>,
}

impl QuickSender {
    /// Invisible Quick Share service for outbound sends only (no mDNS
    /// advertisement, no web server, no inbound UI).
    pub async fn start(
        device_name: Option<String>,
        stats: Option<Arc<Stats>>,
    ) -> anyhow::Result<Self> {
        let name = crate::cli::resolve_device_name(&device_name).map_err(anyhow::Error::msg)?;
        let mut rqs = RQS::new(Visibility::Invisible, None, None);
        rqs.set_device_name(Some(name));
        let (send_tx, _ble_rx) = match rqs.run().await {
            Ok(v) => v,
            Err(e) => {
                rqs.stop_discovery();
                let _ = tokio::time::timeout(Duration::from_secs(5), rqs.stop()).await;
                return Err(e).context("could not start the Quick Share sender");
            }
        };
        let service = QuickService::new(rqs, send_tx, stats);
        Ok(Self { service })
    }

    pub fn service(&self) -> Arc<QuickService> {
        self.service.clone()
    }

    pub async fn stop(self) {
        self.service.stop_engine().await;
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub label: String,
    pub kind: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferFileView {
    pub path: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferView {
    pub id: String,
    pub device_name: String,
    pub label: String,
    pub state: &'static str,
    pub done: bool,
    pub ok: bool,
    pub pin: Option<String>,
    pub files: Vec<TransferFileView>,
    pub total_bytes: u64,
    pub sent_bytes: u64,
    pub error: Option<String>,
}

/// An inbound Quick Share request waiting for the user to approve or decline it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingRequestView {
    pub id: String,
    pub from: String,
    pub files: Vec<String>,
    pub total_bytes: u64,
    pub pin: Option<String>,
}

/// JSON state returned by the `/api/quick/*` endpoints.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickStateView {
    pub available: bool,
    pub discovering: bool,
    pub qr_url: Option<String>,
    pub devices: Vec<DeviceView>,
    pub transfer: Option<TransferView>,
    /// Inbound transfers waiting for approval (GUI manual-accept mode).
    pub incoming: Vec<IncomingRequestView>,
}

impl QuickStateView {
    pub fn unavailable() -> Self {
        Self {
            available: false,
            discovering: false,
            qr_url: None,
            devices: Vec::new(),
            transfer: None,
            incoming: Vec::new(),
        }
    }
}

/// Error from starting a web-initiated send; mapped to HTTP status codes.
#[derive(Debug, Clone)]
pub enum QuickErr {
    BadRequest(String),
    NotFound(String),
    Conflict(String),
    Internal(String),
}

impl QuickErr {
    pub fn status(&self) -> u16 {
        match self {
            QuickErr::BadRequest(_) => 400,
            QuickErr::NotFound(_) => 404,
            QuickErr::Conflict(_) => 409,
            QuickErr::Internal(_) => 500,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            QuickErr::BadRequest(m)
            | QuickErr::NotFound(m)
            | QuickErr::Conflict(m)
            | QuickErr::Internal(m) => m,
        }
    }
}

/// One file chosen in the web UI to send over Quick Share.
#[derive(Debug, Clone)]
pub struct SendFileSpec {
    pub rel_path: String,
    pub name: String,
    pub size: u64,
    pub abs_path: PathBuf,
}

#[derive(Clone)]
struct DeviceEntry {
    ei: EndpointInfo,
    view: DeviceView,
}

struct TransferEntry {
    view: TransferView,
}

#[derive(Default)]
struct QuickUiState {
    generation: u64,
    discovering: bool,
    qr_url: Option<String>,
    devices: Vec<DeviceEntry>,
    transfer: Option<TransferEntry>,
    incoming: Vec<IncomingRequestView>,
}

/// Owns the single `rqs_lib` engine used by this process. The receive UI and
/// the web send API share it: one TCP listener, one mDNS advertisement, one
/// transfer message bus.
pub struct QuickService {
    rqs: AsyncMutex<RQS>,
    send_tx: mpsc::Sender<SendInfo>,
    msg_tx: broadcast::Sender<ChannelMessage>,
    state: StdMutex<QuickUiState>,
    changes_tx: watch::Sender<u64>,
    stats: Option<Arc<Stats>>,
}

fn device_view(ei: &EndpointInfo) -> DeviceView {
    let name = ei
        .name
        .as_deref()
        .map(|n| terminal_safe(n.trim()).trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Unknown device".to_string());
    let kind = if ei.qr_match == Some(true) {
        "qr"
    } else if is_ble(ei) {
        "bluetooth"
    } else {
        "lan"
    };
    DeviceView {
        id: ei.id.clone(),
        name,
        label: endpoint_label(ei),
        kind,
    }
}

fn finish_transfer(v: &mut TransferView, state: &'static str, ok: bool, error: Option<String>) {
    v.state = state;
    v.done = true;
    v.ok = ok;
    v.error = error;
    if state == "finished" {
        v.sent_bytes = v.total_bytes;
    }
}

fn with_transfer<R>(
    svc: &QuickService,
    sid: &str,
    f: impl FnOnce(&mut TransferView) -> R,
) -> Option<R> {
    svc.edit(|st| {
        let t = st.transfer.as_mut()?;
        if t.view.id != sid {
            return None;
        }
        Some(f(&mut t.view))
    })
}

impl QuickService {
    fn new(rqs: RQS, send_tx: mpsc::Sender<SendInfo>, stats: Option<Arc<Stats>>) -> Arc<Self> {
        let msg_tx = rqs.message_sender.clone();
        let (changes_tx, _) = watch::channel(0u64);
        Arc::new(Self {
            rqs: AsyncMutex::new(rqs),
            send_tx,
            msg_tx,
            state: StdMutex::new(QuickUiState::default()),
            changes_tx,
            stats,
        })
    }

    /// A receiver that wakes whenever [`snapshot`](Self::snapshot) can report
    /// something different: devices appearing/disappearing, discovery and QR
    /// changes, outgoing transfer progress/state/errors, and incoming requests.
    ///
    /// The watched number is a wrapping change counter; it is bumped after the
    /// state lock is released, works outside a Tokio runtime and with no
    /// receivers. It does not tick on its own: the transfer `speed_bps` (and
    /// ETA) in the snapshot decays with time without mutations, so a UI showing
    /// live speed/ETA keeps its own timer while a transfer is active.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes_tx.subscribe()
    }

    /// Lock the state for a caller that only reads it.
    fn with_state<R>(&self, f: impl FnOnce(&mut QuickUiState) -> R) -> R {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut st)
    }

    /// Run a mutation under the state lock, then release the lock and bump the
    /// change counter. Every state write goes through this so none can be
    /// missed by watchers.
    fn edit<R>(&self, f: impl FnOnce(&mut QuickUiState) -> R) -> R {
        let out = self.with_state(f);
        self.changes_tx.send_modify(|n| *n = n.wrapping_add(1));
        out
    }

    fn add_incoming(&self, cm: &ChannelMessage) {
        let Some(meta) = cm.meta.as_ref() else {
            return;
        };
        let request = IncomingRequestView {
            id: cm.id.clone(),
            from: source_name(cm),
            files: meta.files.clone().unwrap_or_default(),
            total_bytes: meta.total_bytes,
            pin: meta
                .pin_code
                .clone()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty()),
        };
        self.edit(|st| {
            if let Some(existing) = st.incoming.iter_mut().find(|r| r.id == request.id) {
                *existing = request;
            } else {
                st.incoming.push(request);
            }
        });
    }

    fn clear_incoming(&self, id: &str) {
        self.edit(|st| st.incoming.retain(|r| r.id != id));
    }

    /// Approve an inbound transfer waiting in the GUI approval queue.
    pub fn accept_incoming(&self, id: &str) -> bool {
        let found = self.edit(|st| {
            let before = st.incoming.len();
            st.incoming.retain(|r| r.id != id);
            st.incoming.len() != before
        });
        if found {
            send_action(&self.msg_tx, id, ChannelAction::AcceptTransfer);
        }
        found
    }

    /// Decline an inbound transfer waiting in the GUI approval queue.
    pub fn reject_incoming(&self, id: &str) -> bool {
        let found = self.edit(|st| {
            let before = st.incoming.len();
            st.incoming.retain(|r| r.id != id);
            st.incoming.len() != before
        });
        if found {
            send_action(&self.msg_tx, id, ChannelAction::RejectTransfer);
        }
        found
    }

    pub fn snapshot(&self) -> QuickStateView {
        self.with_state(|st| {
            let mut devices: Vec<DeviceView> = st.devices.iter().map(|d| d.view.clone()).collect();
            devices.sort_by(|a, b| {
                let rank = |d: &DeviceView| if d.kind == "bluetooth" { 1 } else { 0 };
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            });
            QuickStateView {
                available: true,
                discovering: st.discovering,
                qr_url: st.qr_url.clone(),
                devices,
                transfer: st.transfer.as_ref().map(|t| t.view.clone()),
                incoming: st.incoming.clone(),
            }
        })
    }

    /// Start nearby discovery. Plain mDNS discovery lists devices already set
    /// to be visible; `with_qr` also starts a QR session for hidden phones.
    /// Restarts discovery when called again, and clears a completed transfer.
    pub async fn start_discovery(
        self: &Arc<Self>,
        with_qr: bool,
    ) -> Result<QuickStateView, String> {
        let gen = self.edit(|st| {
            st.generation = st.generation.wrapping_add(1);
            st.discovering = true;
            st.qr_url = None;
            st.devices.clear();
            if st.transfer.as_ref().is_some_and(|t| t.view.done) {
                st.transfer = None;
            }
            st.generation
        });

        let (etx, erx) = broadcast::channel::<EndpointInfo>(64);
        let started = {
            let mut rqs = self.rqs.lock().await;
            rqs.stop_discovery();
            if with_qr {
                rqs.discovery_with_qr(etx).map(Some)
            } else {
                rqs.discovery(etx).map(|()| None)
            }
        };
        match started {
            Ok(qr_url) => {
                self.edit(|st| {
                    if st.generation == gen {
                        st.qr_url = qr_url;
                    }
                });
                let weak = Arc::downgrade(self);
                tokio::spawn(async move { collect_devices(weak, gen, erx).await });
                Ok(self.snapshot())
            }
            Err(e) => {
                self.edit(|st| {
                    if st.generation == gen {
                        st.discovering = false;
                        st.qr_url = None;
                        st.devices.clear();
                    }
                });
                Err(format!("Could not start Quick Share discovery: {e}"))
            }
        }
    }

    pub async fn stop_discovery(&self) -> QuickStateView {
        self.edit(|st| {
            st.generation = st.generation.wrapping_add(1);
            st.discovering = false;
            st.qr_url = None;
            st.devices.clear();
        });
        let mut rqs = self.rqs.lock().await;
        rqs.stop_discovery();
        drop(rqs);
        self.snapshot()
    }

    /// Render the active QR session as an SVG image.
    pub fn qr_svg(&self) -> Option<Result<String, String>> {
        let url = self.with_state(|st| {
            if !st.discovering {
                return None;
            }
            st.qr_url.clone()
        })?;
        Some(render_svg(&url))
    }

    /// Start sending `files` to a device from the current discovery list.
    pub async fn send(
        self: &Arc<Self>,
        device_id: &str,
        files: Vec<SendFileSpec>,
    ) -> Result<QuickStateView, QuickErr> {
        if files.is_empty() {
            return Err(QuickErr::BadRequest(
                "Choose at least one file to send".to_string(),
            ));
        }

        let total: u64 = files.iter().map(|f| f.size).sum();
        let file_count = files.len() as u64;
        let (device, target_name) = self.edit(|st| -> Result<(DeviceEntry, String), QuickErr> {
            if st.transfer.as_ref().is_some_and(|t| !t.view.done) {
                return Err(QuickErr::Conflict(
                    "A Quick Share transfer is already in progress".to_string(),
                ));
            }
            let Some(device) = st.devices.iter().find(|d| d.ei.id == device_id).cloned() else {
                return Err(QuickErr::NotFound(
                    "That device is no longer nearby. Find nearby devices again.".to_string(),
                ));
            };
            let target_label = device.view.label.clone();
            let target_name = device.view.name.clone();
            let transfer_files: Vec<TransferFileView> = files
                .iter()
                .map(|f| TransferFileView {
                    path: f.rel_path.clone(),
                    name: f.name.clone(),
                    size: f.size,
                })
                .collect();
            st.generation = st.generation.wrapping_add(1);
            st.discovering = false;
            st.qr_url = None;
            st.devices.clear();
            st.transfer = Some(TransferEntry {
                view: TransferView {
                    id: device.ei.id.clone(),
                    device_name: target_name.clone(),
                    label: target_label,
                    state: "connecting",
                    done: false,
                    ok: false,
                    pin: None,
                    files: transfer_files,
                    total_bytes: total,
                    sent_bytes: 0,
                    error: None,
                },
            });
            Ok((device, target_name))
        })?;

        let sid = device.ei.id.clone();
        if let Some(stats) = &self.stats {
            stats.begin(
                &sid,
                TransferKind::QuickSend,
                target_name.clone(),
                file_count,
                Some(total),
            );
        }
        let state_rx = self.msg_tx.subscribe();
        let progress_rx = subscribe_progress();

        let stop_ok = tokio::time::timeout(Duration::from_secs(5), async {
            let mut rqs = self.rqs.lock().await;
            rqs.stop_discovery();
        })
        .await
        .is_ok();
        if !stop_ok {
            with_transfer(self, &sid, |v| {
                finish_transfer(
                    v,
                    "failed",
                    false,
                    Some("Quick Share did not respond. Try again in a moment.".to_string()),
                );
            });
            if let Some(stats) = &self.stats {
                stats.finish(&sid, false);
            }
            return Err(QuickErr::Internal(
                "Quick Share did not respond. Try again in a moment.".to_string(),
            ));
        }

        let si = SendInfo {
            id: sid.clone(),
            name: if target_name.trim().is_empty() {
                "the phone".to_string()
            } else {
                target_name
            },
            addr: endpoint_addr(&device.ei),
            ob: OutboundPayload::Files(
                files
                    .iter()
                    .map(|f| f.abs_path.to_string_lossy().into_owned())
                    .collect(),
            ),
        };
        let queued = tokio::time::timeout(Duration::from_secs(5), self.send_tx.send(si)).await;
        if !matches!(queued, Ok(Ok(()))) {
            with_transfer(self, &sid, |v| {
                finish_transfer(
                    v,
                    "failed",
                    false,
                    Some("Quick Share is not available right now.".to_string()),
                );
            });
            if let Some(stats) = &self.stats {
                stats.finish(&sid, false);
            }
            return Err(QuickErr::Internal(
                "Quick Share is not available right now.".to_string(),
            ));
        }

        let weak = Arc::downgrade(self);
        let monitor_stats = self.stats.clone();
        tokio::spawn(async move {
            monitor_send(weak, sid, state_rx, progress_rx, monitor_stats).await;
        });
        Ok(self.snapshot())
    }

    /// Ask the engine to cancel the active outbound transfer. A short fallback
    /// timer marks it cancelled if the phone never answers the cancel request.
    pub fn cancel(self: &Arc<Self>) -> QuickStateView {
        let sid = self.edit(|st| match st.transfer.as_mut() {
            Some(t) if !t.view.done && t.view.state != "cancelling" => {
                t.view.state = "cancelling";
                Some(t.view.id.clone())
            }
            _ => None,
        });
        if let Some(sid) = sid {
            send_action(&self.msg_tx, &sid, ChannelAction::CancelTransfer);
            let weak = Arc::downgrade(self);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(6)).await;
                if let Some(svc) = weak.upgrade() {
                    let mut finished = false;
                    with_transfer(&svc, &sid, |v| {
                        if !v.done && v.state == "cancelling" {
                            finish_transfer(v, "cancelled", false, None);
                            finished = true;
                        }
                    });
                    if finished {
                        if let Some(stats) = &svc.stats {
                            stats.cancel(&sid);
                        }
                    }
                }
            });
        }
        self.snapshot()
    }

    /// Mark the active outbound transfer cancelled and finalize its stats.
    /// Used when an engine is stopped or replaced while a send is in flight.
    pub fn cancel_active(&self) {
        let sid = self.edit(|st| match st.transfer.as_mut() {
            Some(t) if !t.view.done => {
                finish_transfer(&mut t.view, "cancelled", false, None);
                Some(t.view.id.clone())
            }
            _ => None,
        });
        if let Some(sid) = sid {
            send_action(&self.msg_tx, &sid, ChannelAction::CancelTransfer);
            if let Some(stats) = &self.stats {
                stats.cancel(&sid);
            }
        }
    }

    /// Re-announce the mDNS service record (used for Android Quick Share
    /// devices that began discovery after this host registered).
    pub async fn reannounce(&self) {
        let rqs = self.rqs.lock().await;
        rqs.reannounce();
    }

    pub async fn stop_engine(&self) {
        self.cancel_active();
        let mut rqs = self.rqs.lock().await;
        rqs.stop_discovery();
        let _ = tokio::time::timeout(Duration::from_secs(5), rqs.stop()).await;
    }
}

async fn collect_devices(
    weak: Weak<QuickService>,
    gen: u64,
    mut erx: broadcast::Receiver<EndpointInfo>,
) {
    loop {
        match erx.recv().await {
            Ok(ei) => {
                let Some(svc) = weak.upgrade() else { break };
                let keep_going = svc.edit(|st| {
                    if st.generation != gen || !st.discovering {
                        return false;
                    }
                    if ei.present == Some(false) {
                        st.devices.retain(|d| d.ei.id != ei.id);
                        return true;
                    }
                    if !valid_endpoint(&ei) {
                        return true;
                    }
                    let view = device_view(&ei);
                    if let Some(existing) = st.devices.iter_mut().find(|d| d.ei.id == ei.id) {
                        existing.ei = ei;
                        existing.view = view;
                    } else {
                        st.devices.push(DeviceEntry { ei, view });
                    }
                    true
                });
                if !keep_going {
                    break;
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

async fn monitor_send(
    weak: Weak<QuickService>,
    sid: String,
    mut state_rx: broadcast::Receiver<ChannelMessage>,
    mut progress_rx: watch::Receiver<HashMap<String, ChannelMessage>>,
    stats: Option<Arc<Stats>>,
) {
    let mut gate = ProgressGate::default();
    let mut last_activity = tokio::time::Instant::now();
    let inactivity = Duration::from_secs(120);

    loop {
        let sleep = tokio::time::sleep_until(last_activity + inactivity);
        tokio::pin!(sleep);
        tokio::select! {
            _ = &mut sleep => {
                if let Some(svc) = weak.upgrade() {
                    send_action(&svc.msg_tx, &sid, ChannelAction::CancelTransfer);
                    with_transfer(&svc, &sid, |v| {
                        if !v.done {
                            finish_transfer(
                                v,
                                "failed",
                                false,
                                Some("Timed out waiting for the device. Keep Quick Share open and the phone unlocked, then try again.".to_string()),
                            );
                        }
                    });
                }
                if let Some(stats) = &stats {
                    stats.finish(&sid, false);
                }
                break;
            }
            msg = state_rx.recv() => {
                match msg {
                    Ok(cm) => {
                        gate.saw_state(&cm);
                        if cm.id != sid || cm.direction != ChannelDirection::LibToFront {
                            continue;
                        }
                        if cm.rtype.is_some() && cm.rtype != Some(TransferType::Outbound) {
                            continue;
                        }
                        last_activity = tokio::time::Instant::now();
                        let Some(svc) = weak.upgrade() else {
                            if let Some(stats) = &stats {
                                stats.cancel(&sid);
                            }
                            break;
                        };
                        let mut terminal = false;
                        let mut terminal_ok = false;
                        let mut terminal_cancelled = false;
                        let mut terminal_total = 0u64;
                        with_transfer(&svc, &sid, |v| {
                            if v.done {
                                terminal = true;
                                return;
                            }
                            if let Some(pin) = cm.meta.as_ref().and_then(|m| m.pin_code.clone()) {
                                if !pin.trim().is_empty() {
                                    v.pin = Some(pin);
                                }
                            }
                            match cm.state.clone() {
                                Some(State::WaitingForUserConsent) => {
                                    if v.state == "connecting" {
                                        v.state = "waiting";
                                    }
                                }
                                Some(State::SendingFiles) => {
                                    if v.state != "cancelling" {
                                        v.state = "sending";
                                    }
                                }
                                Some(State::Finished) => {
                                    finish_transfer(v, "finished", true, None);
                                    terminal = true;
                                    terminal_ok = true;
                                    terminal_total = v.total_bytes.max(v.sent_bytes);
                                }
                                Some(State::Rejected) => {
                                    let msg = format!("{} declined the transfer.", v.device_name);
                                    finish_transfer(v, "rejected", false, Some(msg));
                                    terminal = true;
                                }
                                Some(State::Cancelled) => {
                                    finish_transfer(v, "cancelled", false, None);
                                    terminal = true;
                                    terminal_cancelled = true;
                                }
                                Some(State::Disconnected) => {
                                    finish_transfer(
                                        v,
                                        "disconnected",
                                        false,
                                        Some("The connection closed before the transfer finished. Keep Quick Share open and the phone unlocked, then try again.".to_string()),
                                    );
                                    terminal = true;
                                }
                                _ => {}
                            }
                        });
                        if terminal {
                            if let Some(stats) = &stats {
                                if terminal_cancelled {
                                    stats.cancel(&sid);
                                } else {
                                    if terminal_ok && terminal_total > 0 {
                                        stats.set_done(&sid, terminal_total);
                                    }
                                    stats.finish(&sid, terminal_ok);
                                }
                            }
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // Do not wait out the inactivity timeout when a terminal
                        // event may have been dropped from the broadcast buffer.
                        if let Some(svc) = weak.upgrade() {
                            with_transfer(&svc, &sid, |v| {
                                if !v.done {
                                    finish_transfer(
                                        v,
                                        "failed",
                                        false,
                                        Some("Quick Share event stream fell behind. Check the phone and try again.".to_string()),
                                    );
                                }
                            });
                        }
                        if let Some(stats) = &stats {
                            stats.finish(&sid, false);
                        }
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        if let Some(svc) = weak.upgrade() {
                            with_transfer(&svc, &sid, |v| {
                                if !v.done {
                                    finish_transfer(
                                        v,
                                        "cancelled",
                                        false,
                                        Some("Quick Share stopped unexpectedly.".to_string()),
                                    );
                                }
                            });
                        }
                        if let Some(stats) = &stats {
                            stats.cancel(&sid);
                        }
                        break;
                    }
                }
            }
            changed = progress_rx.changed() => {
                if changed.is_err() {
                    continue;
                }
                let board = progress_rx.borrow_and_update().clone();
                for pm in gate.fresh(&board) {
                    if pm.id != sid
                        || (pm.rtype.is_some() && pm.rtype != Some(TransferType::Outbound))
                    {
                        continue;
                    }
                    let Some(svc) = weak.upgrade() else {
                        if let Some(stats) = &stats {
                            stats.cancel(&sid);
                        }
                        return;
                    };
                    let Some(meta) = pm.meta.as_ref() else { continue };
                    last_activity = tokio::time::Instant::now();
                    let sent = with_transfer(&svc, &sid, |v| {
                        if v.done {
                            return None;
                        }
                        if v.state == "connecting" || v.state == "waiting" {
                            v.state = "sending";
                        }
                        let total = v.total_bytes.max(meta.total_bytes);
                        if total > 0 {
                            v.total_bytes = total;
                        }
                        v.sent_bytes = meta.ack_bytes.min(v.total_bytes);
                        Some(meta.ack_bytes.min(v.total_bytes))
                    })
                    .flatten();
                    if let (Some(sent), Some(stats)) = (sent, &stats) {
                        stats.set_done(&sid, sent);
                    }
                }
            }
        }
    }
}

struct ReceiveUi {
    term: Term,
    service: Arc<QuickService>,
    quiet: bool,
    policy: ReceivePolicy,
    out_dir: PathBuf,
    pending: VecDeque<ChannelMessage>,
    active_prompt: Option<String>,
    line_rx: Option<mpsc::UnboundedReceiver<String>>,
    last_state: HashMap<String, State>,
    terminal: HashSet<String>,
    announced: HashSet<String>,
    milestones: HashMap<String, u8>,
    stats: Option<Arc<Stats>>,
    started: HashSet<String>,
}

impl ReceiveUi {
    fn new(
        out_dir: PathBuf,
        service: Arc<QuickService>,
        policy: ReceivePolicy,
        quiet: bool,
        stats: Option<Arc<Stats>>,
    ) -> Self {
        let out_dir = absolutize_path(&out_dir);
        let terminal_prompt = policy.interactive && !policy.auto_accept && !policy.gui_approval;
        Self {
            term: Term::stdout(),
            service,
            quiet,
            policy,
            out_dir,
            pending: VecDeque::new(),
            active_prompt: None,
            line_rx: if terminal_prompt {
                Some(spawn_stdin_lines())
            } else {
                None
            },
            last_state: HashMap::new(),
            terminal: HashSet::new(),
            announced: HashSet::new(),
            milestones: HashMap::new(),
            stats,
            started: HashSet::new(),
        }
    }

    fn begin_receive(&mut self, cm: &ChannelMessage) {
        if self.started.contains(&cm.id) {
            return;
        }
        let Some(meta) = cm.meta.as_ref() else {
            return;
        };
        let Some(stats) = &self.stats else {
            return;
        };
        let files = meta
            .files
            .as_ref()
            .map(|f| f.len() as u64)
            .filter(|n| *n > 0)
            .unwrap_or(1);
        let total = if meta.total_bytes > 0 {
            Some(meta.total_bytes)
        } else {
            None
        };
        stats.begin(
            &cm.id,
            TransferKind::QuickReceive,
            source_name(cm),
            files,
            total,
        );
        self.started.insert(cm.id.clone());
    }

    fn finish_receive(&mut self, id: &str, ok: bool) {
        if self.started.remove(id) {
            if let Some(stats) = &self.stats {
                stats.finish(id, ok);
            }
        }
    }

    fn cancel_receive(&mut self, id: &str) {
        if self.started.remove(id) {
            if let Some(stats) = &self.stats {
                stats.cancel(id);
            }
        }
    }

    fn finish_receive_with_paths(&mut self, id: &str, total: u64, paths: Vec<PathBuf>) {
        if self.started.remove(id) {
            if let Some(stats) = &self.stats {
                if total > 0 {
                    stats.set_done(id, total);
                }
                stats.finish_saved(id, paths);
            }
        }
    }

    async fn run(
        mut self,
        mut state_rx: broadcast::Receiver<ChannelMessage>,
        action_tx: broadcast::Sender<ChannelMessage>,
    ) {
        let mut progress_rx = subscribe_progress();
        let mut gate = ProgressGate::default();

        loop {
            tokio::select! {
                msg = state_rx.recv() => {
                    match msg {
                        Ok(cm) => {
                            gate.saw_state(&cm);
                            self.on_state(cm, &action_tx);
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                changed = progress_rx.changed() => {
                    if changed.is_err() {
                        continue;
                    }
                    let board = progress_rx.borrow_and_update().clone();
                    for pm in gate.fresh(&board) {
                        self.on_progress(&pm);
                    }
                }
                line = recv_line(&mut self.line_rx), if self.active_prompt.is_some() => {
                    match line {
                        Some(answer) => self.on_answer(&answer, &action_tx),
                        None => self.decline_active(&action_tx, "Terminal input closed"),
                    }
                }
            }
        }
    }

    fn on_state(&mut self, cm: ChannelMessage, action_tx: &broadcast::Sender<ChannelMessage>) {
        // When a sender vanishes the engine reports `Disconnected` without a
        // transfer type, so match it by the id of a receive we know.
        let lost = cm.rtype.is_none()
            && cm.state == Some(State::Disconnected)
            && self.last_state.contains_key(&cm.id);
        if cm.direction != ChannelDirection::LibToFront
            || (cm.rtype != Some(TransferType::Inbound) && !lost)
        {
            return;
        }
        let Some(state) = cm.state.clone() else {
            return;
        };
        let id = cm.id.clone();

        // A new consent request on a reused id starts a fresh transfer.
        if state == State::WaitingForUserConsent {
            self.terminal.remove(&id);
            self.announced.remove(&id);
            self.milestones.remove(&id);
            self.begin_receive(&cm);
            self.service.clear_incoming(&id);
            self.last_state.insert(id.clone(), state.clone());
            if self.policy.auto_accepts_now() {
                self.print_incoming(&cm, true);
                send_action(action_tx, &id, ChannelAction::AcceptTransfer);
            } else if self.policy.gui_approval {
                self.service.add_incoming(&cm);
            } else {
                self.pending.push_back(cm);
                self.maybe_prompt(action_tx);
            }
            return;
        }

        if self.terminal.contains(&id) {
            return;
        }

        match state {
            State::ReceivingFiles => {
                self.service.clear_incoming(&id);
                self.begin_receive(&cm);
                if self.announced.insert(id.clone()) && !self.quiet {
                    let t = &self.term;
                    let n = cm
                        .meta
                        .as_ref()
                        .and_then(|m| m.files.as_ref())
                        .map(|f| f.len());
                    let what = match n {
                        Some(n) if n > 0 => format!("{} {}", n, plural_files(n)),
                        _ => "data".to_string(),
                    };
                    println!(
                        "  {} Receiving {} from {}…",
                        t.orange("↓"),
                        what,
                        t.bold(&source_name(&cm))
                    );
                }
                self.last_state.insert(id, state);
            }
            State::Finished => {
                self.service.clear_incoming(&id);
                self.terminal.insert(id.clone());
                self.milestones.remove(&id);
                let total = cm
                    .meta
                    .as_ref()
                    .map(|m| m.total_bytes.max(m.ack_bytes))
                    .unwrap_or(0);
                let meta = cm.meta.as_ref();
                // Save a text/URL/Wi-Fi payload exactly once, before finishing
                // stats, so its final path can be recorded on success. A save
                // failure still finishes the transfer ok, just without paths.
                let saved_text = match meta.and_then(|m| m.text_payload.as_ref()) {
                    Some(payload) => {
                        let kind = match meta.and_then(|m| m.text_type.clone()) {
                            Some(TextPayloadType::Url) => "link",
                            Some(TextPayloadType::Wifi) => "wifi",
                            _ => "text",
                        };
                        Some(
                            save_text_payload(&self.out_dir, kind, payload)
                                .map_err(|e| e.to_string()),
                        )
                    }
                    None => None,
                };
                let paths = if let Some(result) = &saved_text {
                    result.as_ref().ok().cloned().into_iter().collect()
                } else if let Some(m) = meta {
                    saved_file_paths(
                        m.files.as_deref().unwrap_or(&[]),
                        m.destination.as_deref(),
                        &self.out_dir,
                    )
                } else {
                    Vec::new()
                };
                self.finish_receive_with_paths(&id, total, paths);
                self.last_state.insert(id.clone(), state);
                self.print_finished(&cm, saved_text.as_ref());
            }
            State::Rejected => {
                self.service.clear_incoming(&id);
                self.terminal.insert(id.clone());
                self.finish_receive(&id, false);
                if !self.quiet {
                    let t = &self.term;
                    println!(
                        "  {} Transfer from {} was declined.",
                        t.red("✕"),
                        source_name(&cm)
                    );
                }
            }
            State::Cancelled => {
                self.service.clear_incoming(&id);
                self.terminal.insert(id.clone());
                self.cancel_receive(&id);
                if !self.quiet {
                    let t = &self.term;
                    println!(
                        "  {} Transfer from {} was cancelled.",
                        t.yellow("✕"),
                        source_name(&cm)
                    );
                }
            }
            State::Disconnected => {
                self.service.clear_incoming(&id);
                let was_active = matches!(
                    self.last_state.get(&id),
                    Some(State::ReceivingFiles) | Some(State::WaitingForUserConsent)
                );
                self.terminal.insert(id.clone());
                self.finish_receive(&id, false);
                if was_active && !self.quiet {
                    let t = &self.term;
                    println!(
                        "  {} Connection from {} closed before the transfer finished.",
                        t.red("✕"),
                        source_name(&cm)
                    );
                }
            }
            other => {
                self.last_state.insert(id, other);
            }
        }
    }

    fn on_progress(&mut self, cm: &ChannelMessage) {
        if cm.rtype != Some(TransferType::Inbound) {
            return;
        }
        let Some(meta) = cm.meta.as_ref() else { return };
        if self.started.contains(&cm.id) {
            if let Some(stats) = &self.stats {
                stats.set_done(&cm.id, meta.ack_bytes.min(meta.total_bytes));
            }
        }
        if self.quiet || meta.total_bytes == 0 {
            return;
        }
        let ack = meta.ack_bytes.min(meta.total_bytes);
        let pct = ((ack as u128 * 100) / meta.total_bytes as u128) as u64;
        let step = (pct / 25) as u8;
        let prev = self.milestones.get(&cm.id).copied().unwrap_or(0);
        if step > prev {
            self.milestones.insert(cm.id.clone(), step);
            if step < 4 {
                let t = &self.term;
                println!(
                    "    {} {:>3}%  {} of {}",
                    t.orange("↓"),
                    step * 25,
                    human_size(ack),
                    human_size(meta.total_bytes)
                );
            }
        }
    }

    fn print_incoming(&self, cm: &ChannelMessage, auto_accept: bool) {
        if self.quiet {
            return;
        }
        let t = &self.term;
        let name = source_name(cm);
        println!();
        println!(
            "  {} {} {}",
            t.bold_orange("Incoming Quick Share"),
            t.dim("from"),
            t.bold(&name)
        );

        let meta = cm.meta.as_ref();
        let files = meta
            .and_then(|m| m.files.as_ref())
            .filter(|f| !f.is_empty());
        if let Some(files) = files {
            let total = meta.map(|m| m.total_bytes).unwrap_or(0);
            println!(
                "    {} {} · {}",
                files.len(),
                plural_files(files.len()),
                human_size(total)
            );
            for file in files.iter().take(5) {
                println!(
                    "      {} {}",
                    t.dim("•"),
                    ellipsize(&terminal_safe(file), 68)
                );
            }
            if files.len() > 5 {
                println!("      {} and {} more", t.dim("…"), files.len() - 5);
            }
        } else if let Some(m) = meta {
            let kind = match m.text_type {
                Some(TextPayloadType::Url) => "link",
                Some(TextPayloadType::Wifi) => "Wi-Fi details",
                _ => "text",
            };
            if let Some(preview) = m.text_description.as_ref().or(m.text_payload.as_ref()) {
                println!(
                    "    {} {}",
                    kind,
                    t.dim(&format!("“{}”", ellipsize(&terminal_safe(preview), 96)))
                );
            } else {
                println!("    {}", kind);
            }
        }

        if let Some(pin) = meta.and_then(|m| m.pin_code.as_ref()) {
            println!(
                "    {} {}  {}",
                t.dim("PIN"),
                t.bold_yellow(pin),
                t.dim("— make sure it matches the PIN on the phone")
            );
        }

        if auto_accept {
            println!("    {} {}", t.green("Auto-accepting"), t.dim("(--yes)"));
        } else {
            prompt_user("    Accept? [y/N] ");
        }
    }

    fn maybe_prompt(&mut self, action_tx: &broadcast::Sender<ChannelMessage>) {
        if self.active_prompt.is_some() {
            return;
        }
        let Some(cm) = self.pending.pop_front() else {
            return;
        };
        self.active_prompt = Some(cm.id.clone());
        self.print_incoming(&cm, false);
        let _ = action_tx;
    }

    fn on_answer(&mut self, answer: &str, action_tx: &broadcast::Sender<ChannelMessage>) {
        let Some(id) = self.active_prompt.take() else {
            return;
        };
        let a = answer.trim().to_ascii_lowercase();
        if matches!(a.as_str(), "y" | "yes") {
            send_action(action_tx, &id, ChannelAction::AcceptTransfer);
            if !self.quiet {
                println!("    {}", self.term.green("Accepted."));
            }
        } else {
            send_action(action_tx, &id, ChannelAction::RejectTransfer);
            if !self.quiet {
                println!("    {}", self.term.yellow("Declined."));
            }
        }
        self.maybe_prompt(action_tx);
    }

    fn decline_active(&mut self, action_tx: &broadcast::Sender<ChannelMessage>, why: &str) {
        if let Some(id) = self.active_prompt.take() {
            send_action(action_tx, &id, ChannelAction::RejectTransfer);
            if !self.quiet {
                println!("    {} {}", self.term.yellow("Declined:"), why);
            }
        }
        self.maybe_prompt(action_tx);
    }

    fn print_finished(&self, cm: &ChannelMessage, saved_text: Option<&Result<PathBuf, String>>) {
        let t = &self.term;
        let meta = cm.meta.as_ref();
        let from = source_name(cm);

        if let Some(m) = meta {
            if let Some(payload) = m.text_payload.as_ref() {
                let kind = match m.text_type {
                    Some(TextPayloadType::Url) => "link",
                    Some(TextPayloadType::Wifi) => "wifi",
                    _ => "text",
                };
                match saved_text {
                    Some(Ok(path)) if !self.quiet => {
                        println!(
                            "  {} Received {} from {} → {}",
                            t.green("✓"),
                            kind,
                            t.bold(&from),
                            t.cyan(&path.display().to_string())
                        );
                        println!(
                            "      {}",
                            t.dim(&ellipsize(&terminal_safe(payload.trim()), 100))
                        );
                    }
                    Some(Err(e)) if !self.quiet => {
                        println!(
                            "  {} Received {} from {} but could not save it: {}",
                            t.yellow("!"),
                            kind,
                            t.bold(&from),
                            e
                        );
                        println!("      {}", ellipsize(&terminal_safe(payload.trim()), 160));
                    }
                    _ => {}
                }
                return;
            }

            let files = m.files.as_deref().unwrap_or(&[]);
            let count = files.len();
            let size = m.total_bytes;
            let dest = m
                .destination
                .clone()
                .map(PathBuf::from)
                .unwrap_or_else(|| self.out_dir.clone());
            if !self.quiet {
                if count > 0 {
                    println!(
                        "  {} Received {} {} ({}) from {} → {}",
                        t.green("✓"),
                        count,
                        plural_files(count),
                        human_size(size),
                        t.bold(&from),
                        t.cyan(&dest.display().to_string())
                    );
                    for file in files.iter().take(8) {
                        println!(
                            "      {} {}",
                            t.dim("•"),
                            ellipsize(&terminal_safe(file), 72)
                        );
                    }
                    if count > 8 {
                        println!("      {} and {} more", t.dim("…"), count - 8);
                    }
                } else {
                    println!(
                        "  {} Transfer from {} finished.",
                        t.green("✓"),
                        t.bold(&from)
                    );
                }
            }
            return;
        }

        if !self.quiet {
            println!(
                "  {} Transfer from {} finished.",
                t.green("✓"),
                t.bold(&from)
            );
        }
    }
}

fn absolutize_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::path::absolute(path).unwrap_or_else(|_| {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    })
}

/// A received file name is usable only if it is a single normal path component
/// (no separators, no `.`/`..`, no NUL).
fn is_saved_file_name(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
}

/// Absolute on-disk paths for finished Quick Share files from the final names
/// reported by the engine, falling back to `out_dir` when no destination is
/// given. Unsafe names are dropped.
fn saved_file_paths(files: &[String], destination: Option<&str>, out_dir: &Path) -> Vec<PathBuf> {
    let dir = match destination {
        Some(dest) if !dest.is_empty() => absolutize_path(Path::new(dest)),
        _ => out_dir.to_path_buf(),
    };
    files
        .iter()
        .filter(|name| is_saved_file_name(name))
        .map(|name| dir.join(name))
        .collect()
}

fn save_text_payload(dir: &Path, kind: &str, payload: &str) -> std::io::Result<PathBuf> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    for n in 0..1000u32 {
        let name = if n == 0 {
            format!("quick-share-{kind}-{secs}.txt")
        } else {
            format!("quick-share-{kind}-{secs}-{n}.txt")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(payload.as_bytes())?;
                f.flush()?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "too many text files with the same timestamp",
    ))
}

// ===========================================================================
// Sending
// ===========================================================================

#[derive(Debug, Clone)]
pub struct SendRequest {
    pub files: Vec<PathBuf>,
    pub to: Option<String>,
    pub wait_secs: u64,
    pub device_name: String,
    pub no_qr: bool,
    /// Discovery target chosen by `--to` in tests; when true no stdin is read.
    pub quiet: bool,
}

impl Drop for ReceiveUi {
    fn drop(&mut self) {
        if let Some(stats) = &self.stats {
            for id in self.started.drain() {
                stats.cancel(&id);
            }
        }
    }
}

fn valid_endpoint(ei: &EndpointInfo) -> bool {
    if ei.present == Some(false) || ei.id.is_empty() {
        return false;
    }
    ei.ip.as_deref().is_some_and(|s| !s.is_empty())
        && ei.port.as_deref().is_some_and(|s| !s.is_empty())
}

fn endpoint_addr(ei: &EndpointInfo) -> String {
    format!(
        "{}:{}",
        ei.ip.as_deref().unwrap_or_default(),
        ei.port.as_deref().unwrap_or_default()
    )
}

fn is_ble(ei: &EndpointInfo) -> bool {
    ei.ip.as_deref() == Some("ble")
}

fn endpoint_label(ei: &EndpointInfo) -> String {
    let name = ei
        .name
        .as_deref()
        .map(|n| terminal_safe(n.trim()).trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Unknown device".to_string());
    let mut tags: Vec<&str> = Vec::new();
    if ei.qr_match == Some(true) {
        tags.push("QR");
    }
    if is_ble(ei) {
        tags.push("Bluetooth");
    }
    if tags.is_empty() {
        name
    } else {
        format!("{name} [{}]", tags.join(", "))
    }
}

/// Pick the best matching active endpoint: LAN before Bluetooth, then the one
/// that matched our QR code.
fn best_matching(devices: &[EndpointInfo], name_substring: &str) -> Option<EndpointInfo> {
    let needle = name_substring.to_ascii_lowercase();
    let mut matches: Vec<&EndpointInfo> = devices
        .iter()
        .filter(|d| {
            d.name
                .as_deref()
                .map(|n| n.to_ascii_lowercase().contains(&needle))
                .unwrap_or(false)
        })
        .collect();
    matches.sort_by_key(|d| (is_ble(d), d.qr_match != Some(true)));
    matches.first().map(|d| (*d).clone())
}

fn print_device_list(devices: &[EndpointInfo], term: &Term) {
    for (i, d) in devices.iter().enumerate() {
        println!(
            "    {} {}",
            term.orange(&format!("{}.", i + 1)),
            endpoint_label(d)
        );
    }
}

const SEND_QR_FALLBACK_SECS: u64 = 6;
const SEND_PROMPT: &str = "    Choose a device [number or name, l = list, r = show QR, q = quit]: ";

fn print_send_qr(term: &Term, url: &str, header: &str, quiet: bool) {
    if quiet {
        return;
    }
    println!("  {}", term.bold(header));
    match render_terminal(url) {
        Ok(qr) => {
            print!("{qr}");
            println!();
        }
        Err(e) => {
            println!(
                "  {} Could not draw the QR code ({e}); use this link:",
                term.yellow("!")
            );
        }
    }
    println!("  {}", term.cyan(url));
    println!();
    println!(
        "    {} Scan with your Android camera or Quick Share scanner",
        term.orange("1.")
    );
    println!(
        "    {} Or open Quick Share → Receive on the phone",
        term.orange("2.")
    );
    println!(
        "    {} Keep both devices on the same Wi-Fi or phone hotspot",
        term.orange("3.")
    );
    println!(
        "    {} Tap this device when Android shows the PIN",
        term.orange("4.")
    );
    println!();
}

async fn sleep_until_option(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(tokio::time::Instant::from_std(d)).await,
        None => std::future::pending().await,
    }
}

/// Send files to an Android Quick Share device. The QR code makes a phone
/// discoverable even when it is not in "Everyone" mode. Returns once the
/// transfer reaches a final state; Ctrl+C cancels cleanly.
pub async fn run_send(req: SendRequest, term: &Term) -> anyhow::Result<()> {
    let mut files_abs: Vec<PathBuf> = Vec::with_capacity(req.files.len());
    let mut total_size = 0u64;
    for f in &req.files {
        let md = std::fs::metadata(f).with_context(|| format!("cannot read '{}'", f.display()))?;
        if !md.is_file() {
            bail!(
                "lanslice send only sends files, not folders: '{}'. Zip it first or pick the files inside it.",
                f.display()
            );
        }
        let abs = std::fs::canonicalize(f)
            .with_context(|| format!("cannot resolve '{}'", f.display()))?;
        total_size = total_size.saturating_add(md.len());
        files_abs.push(abs);
    }
    let file_count = files_abs.len();
    let absolute_strings: Vec<String> = files_abs
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();

    if req.to.is_none() && !std::io::stdin().is_terminal() {
        bail!("No terminal available to choose a device. Pass --to <name> when running non-interactively.");
    }

    let mut rqs = RQS::new(Visibility::Invisible, None, None);
    rqs.set_device_name(Some(req.device_name.clone()));
    let (send_tx, _ble_rx) = rqs
        .run()
        .await
        .context("could not start the Quick Share service")?;

    let result: anyhow::Result<()> = async {
        if !req.quiet {
            println!();
            println!(
                "  {}  {}",
                term.bold_orange("Quick Share send"),
                term.dim("· native Android Quick Share")
            );
            println!(
                "  Sending {} {} ({}) from {}",
                file_count,
                plural_files(file_count),
                human_size(total_size),
                term.bold(&req.device_name)
            );
            println!();
            if req.no_qr {
                println!("  {}", term.bold("Make your phone discoverable:"));
                println!(
                    "    {} Open Quick Share → Receive on the phone",
                    term.orange("1.")
                );
                println!(
                    "    {} Keep both devices on the same Wi-Fi or phone hotspot",
                    term.orange("2.")
                );
                println!(
                    "    {} Tap this device when Android shows the PIN",
                    term.orange("3.")
                );
                println!();
            } else {
                println!(
                    "  {} Looking for nearby devices first. If none appear, a QR code will be shown so hidden phones can connect.",
                    term.dim("…")
                );
                println!();
            }
        }

        // --- discovery: plain mDNS first, QR only as a fallback ------------
        let (etx, mut erx) = broadcast::channel::<EndpointInfo>(64);
        rqs.discovery(etx.clone())
            .context("could not start Quick Share discovery")?;

        let mut line_rx = if req.to.is_none() {
            Some(spawn_stdin_lines())
        } else {
            None
        };
        let mut devices: Vec<EndpointInfo> = Vec::new();
        let mut listed_once = false;
        let mut waiting_prompt_shown = false;
        let mut qr_attempted = false;
        let deadline = if req.wait_secs == 0 {
            None
        } else {
            Some(Instant::now() + Duration::from_secs(req.wait_secs))
        };
        let qr_fallback_at = if req.no_qr {
            None
        } else {
            let at = Instant::now() + Duration::from_secs(SEND_QR_FALLBACK_SECS);
            Some(match deadline {
                Some(d) if d < at => d,
                _ => at,
            })
        };

        let target_filter = req.to.as_deref().map(|s| s.trim().to_string());
        let selected: EndpointInfo = loop {
            // An already-seen device may be the best match after an update.
            if let Some(filter) = target_filter.as_deref() {
                if let Some(found) = best_matching(&devices, filter) {
                    break found;
                }
            }

            if !req.quiet && !waiting_prompt_shown {
                match &target_filter {
                    Some(filter) => println!(
                        "  {} Looking for “{}”…",
                        term.dim("…"),
                        ellipsize(&terminal_safe(filter), 60)
                    ),
                    None => println!("  {} Looking for nearby Android devices…", term.dim("…")),
                }
                waiting_prompt_shown = true;
            }

            let qr_at = if qr_attempted { None } else { qr_fallback_at };
            tokio::select! {
                _ = sleep_until_option(qr_at) => {
                    qr_attempted = true;
                    if devices.is_empty() {
                        rqs.stop_discovery();
                        match rqs.discovery_with_qr(etx.clone()) {
                            Ok(url) => {
                                if !req.quiet {
                                    println!();
                                    print_send_qr(
                                        term,
                                        &url,
                                        "No nearby device found yet — scan this QR code with an Android phone:",
                                        false,
                                    );
                                }
                            }
                            Err(e) => {
                                if !req.quiet {
                                    println!(
                                        "  {} Could not start the QR code fallback ({e}). Still looking for nearby devices.",
                                        term.yellow("!")
                                    );
                                }
                            }
                        }
                    }
                }
                _ = sleep_until_option(deadline) => {
                    if !req.quiet {
                        println!();
                        if let Some(filter) = target_filter.as_deref() {
                            println!(
                                "  {} No device matching “{}” appeared within {}s.",
                                term.yellow("!"),
                                ellipsize(&terminal_safe(filter), 60),
                                req.wait_secs
                            );
                        } else {
                            println!("  {} No Android device appeared within {}s.", term.yellow("!"), req.wait_secs);
                        }
                        if qr_attempted {
                            println!("    • Scan the QR code above with the phone's camera; it opens Quick Share's receiver");
                        }
                        println!("    • Open Quick Share → Receive on the Android phone");
                        println!("    • Make sure both devices are on the same Wi-Fi or phone hotspot");
                        #[cfg(any(target_os = "linux", target_os = "windows"))]
                        println!("    • Bluetooth on this computer helps wake phones that hide from mDNS");
                        println!("    • Try again with --wait 120 if the phone needs longer");
                    }
                    bail!("No Android device selected");
                }
                ev = erx.recv() => {
                    match ev {
                        Ok(ei) => {
                            if ei.present == Some(false) {
                                devices.retain(|d| d.id != ei.id);
                                continue;
                            }
                            if !valid_endpoint(&ei) {
                                continue;
                            }
                            let existing = devices.iter().position(|d| d.id == ei.id);
                            let label = endpoint_label(&ei);
                            match existing {
                                Some(idx) => {
                                    // Only announce meaningful changes (name/tags).
                                    let old_label = endpoint_label(&devices[idx]);
                                    devices[idx] = ei;
                                    if !req.quiet && label != old_label {
                                        println!("  {} Found {}", term.green("●"), term.bold(&label));
                                    }
                                }
                                None => {
                                    devices.push(ei);
                                    if !req.quiet && req.to.is_none() {
                                        println!("  {} Found {}", term.green("●"), term.bold(&label));
                                        if !listed_once {
                                            listed_once = true;
                                            print_device_list(&devices, term);
                                            prompt_user(SEND_PROMPT);
                                        } else {
                                            println!("    {}", term.dim("Type l to list devices again."));
                                        }
                                    }
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => bail!("Device discovery stopped unexpectedly"),
                    }
                }
                line = recv_line(&mut line_rx), if req.to.is_none() => {
                    let Some(line) = line else {
                        bail!("Terminal input closed before a device was chosen");
                    };
                    let answer = line.trim();
                    if answer.is_empty() {
                        prompt_user(SEND_PROMPT);
                        continue;
                    }
                    let lower = answer.to_ascii_lowercase();
                    if matches!(lower.as_str(), "q" | "quit" | "exit") {
                        println!("  Cancelled.");
                        return Ok(());
                    }
                    if matches!(lower.as_str(), "l" | "list") {
                        if devices.is_empty() {
                            println!("    {}", term.dim("No devices yet."));
                        } else {
                            print_device_list(&devices, term);
                        }
                        prompt_user(SEND_PROMPT);
                        continue;
                    }
                    if matches!(lower.as_str(), "r" | "qr" | "show qr") {
                        if req.no_qr {
                            println!("    {} QR codes are disabled (--no-qr).", term.yellow("!"));
                        } else {
                            rqs.stop_discovery();
                            match rqs.discovery_with_qr(etx.clone()) {
                                Ok(url) => {
                                    qr_attempted = true;
                                    println!();
                                    print_send_qr(term, &url, "Quick Share QR code:", req.quiet);
                                }
                                Err(e) => println!(
                                    "    {} Could not create a QR code: {e}",
                                    term.yellow("!")
                                ),
                            }
                        }
                        prompt_user(SEND_PROMPT);
                        continue;
                    }
                    if let Ok(number) = lower.parse::<usize>() {
                        if number >= 1 && number <= devices.len() {
                            break devices[number - 1].clone();
                        }
                        println!("    {} No device number {number}.", term.yellow("!"));
                        prompt_user(SEND_PROMPT);
                        continue;
                    }
                    let needle = lower;
                    let matches: Vec<&EndpointInfo> = devices
                        .iter()
                        .filter(|d| d.name.as_deref().map(|n| n.to_ascii_lowercase().contains(&needle)).unwrap_or(false))
                        .collect();
                    match matches.len() {
                        1 => break matches[0].clone(),
                        0 => println!(
                            "    {} No device named “{}”.",
                            term.yellow("!"),
                            ellipsize(&terminal_safe(answer), 60)
                        ),
                        _ => {
                            println!(
                                "    {} More than one device matches “{}”; type a number instead.",
                                term.yellow("!"),
                                ellipsize(&terminal_safe(answer), 60)
                            );
                        }
                    }
                    prompt_user(SEND_PROMPT);
                }
            }
        };

        let target_name = selected
            .name
            .as_deref()
            .map(|n| terminal_safe(n.trim()).trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "the phone".to_string());
        rqs.stop_discovery();

        if !req.quiet {
            println!();
            println!(
                "  {} Connecting to {}…",
                term.orange("→"),
                term.bold(&endpoint_label(&selected))
            );
        }

        let sid = selected.id.clone();
        let si = SendInfo {
            id: selected.id.clone(),
            name: target_name.clone(),
            addr: endpoint_addr(&selected),
            ob: OutboundPayload::Files(absolute_strings),
        };

        let mut state_rx = rqs.message_sender.subscribe();
        let mut progress_rx = subscribe_progress();
        let mut gate = ProgressGate::default();
        send_tx
            .send(si)
            .await
            .map_err(|_| anyhow!("Quick Share send channel closed"))?;

        // --- transfer ------------------------------------------------------
        let mut last_activity = Instant::now();
        let inactivity = Duration::from_secs(120);
        let mut printed_pin: Option<String> = None;
        let mut announced_sending = false;
        let mut milestone = 0u8;

        let outcome: anyhow::Result<()> = loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    send_action(&rqs.message_sender, &sid, ChannelAction::CancelTransfer);
                    if !req.quiet {
                        println!();
                        println!("  {}", term.dim("Cancelled."));
                    }
                    break Ok(());
                }
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(last_activity + inactivity)) => {
                    send_action(&rqs.message_sender, &sid, ChannelAction::CancelTransfer);
                    break Err(anyhow!(
                        "Timed out waiting for the phone. Keep Quick Share open and the phone unlocked, then try again."
                    ));
                }
                msg = state_rx.recv() => {
                    match msg {
                        Ok(cm) => {
                            gate.saw_state(&cm);
                            if cm.id != sid || cm.direction != ChannelDirection::LibToFront {
                                continue;
                            }
                            if cm.rtype.is_some() && cm.rtype != Some(TransferType::Outbound) {
                                continue;
                            }
                            last_activity = Instant::now();
                            if let Some(pin) = cm.meta.as_ref().and_then(|m| m.pin_code.clone()) {
                                if printed_pin.as_deref() != Some(pin.as_str()) {
                                    if !req.quiet {
                                        println!(
                                            "    {} {}  {}",
                                            term.dim("PIN"),
                                            term.bold_yellow(&pin),
                                            term.dim("— confirm it matches the PIN on the phone")
                                        );
                                    }
                                    printed_pin = Some(pin);
                                }
                            }
                            match cm.state.clone() {
                                Some(State::SendingFiles) => {
                                    if !announced_sending {
                                        announced_sending = true;
                                        if !req.quiet {
                                            println!(
                                                "  {} Sending {} {} ({})…",
                                                term.orange("↑"),
                                                file_count,
                                                plural_files(file_count),
                                                human_size(total_size)
                                            );
                                        }
                                    }
                                }
                                Some(State::Finished) => {
                                    if !req.quiet {
                                        println!(
                                            "  {} Sent {} {} ({}) to {}.",
                                            term.green("✓"),
                                            file_count,
                                            plural_files(file_count),
                                            human_size(total_size),
                                            term.bold(&target_name)
                                        );
                                    }
                                    break Ok(());
                                }
                                Some(State::Rejected) => {
                                    break Err(anyhow!("{target_name} declined the transfer."));
                                }
                                Some(State::Cancelled) => {
                                    break Err(anyhow!("The transfer was cancelled."));
                                }
                                Some(State::Disconnected) => {
                                    break Err(anyhow!(
                                        "The connection to {target_name} closed before the transfer finished. Keep Quick Share open and the phone unlocked, then try again."
                                    ));
                                }
                                _ => {}
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => {
                            break Err(anyhow!("Quick Share event stream closed unexpectedly"));
                        }
                    }
                }
                changed = progress_rx.changed() => {
                    if changed.is_err() {
                        continue;
                    }
                    let board = progress_rx.borrow_and_update().clone();
                    for pm in gate.fresh(&board) {
                        if pm.id != sid || (pm.rtype.is_some() && pm.rtype != Some(TransferType::Outbound)) {
                            continue;
                        }
                        last_activity = Instant::now();
                        if let Some(meta) = pm.meta.as_ref() {
                            if meta.total_bytes > 0 {
                                let ack = meta.ack_bytes.min(meta.total_bytes);
                                let pct = ((ack as u128 * 100) / meta.total_bytes as u128) as u64;
                                let step = (pct / 25) as u8;
                                if step > milestone {
                                    milestone = step;
                                    if step < 4 && !req.quiet {
                                        println!(
                                            "    {} {:>3}%  {} of {}",
                                            term.orange("↑"),
                                            step * 25,
                                            human_size(ack),
                                            human_size(meta.total_bytes)
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };

        outcome
    }
    .await;

    rqs.stop_discovery();
    let _ = tokio::time::timeout(Duration::from_secs(5), rqs.stop()).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(id: &str, name: &str, ip: &str, port: &str, qr: bool) -> EndpointInfo {
        EndpointInfo {
            id: id.to_string(),
            name: Some(name.to_string()),
            ip: Some(ip.to_string()),
            port: Some(port.to_string()),
            present: Some(true),
            qr_match: Some(qr),
            ..Default::default()
        }
    }

    #[test]
    fn best_matching_prefers_lan_and_qr() {
        let devices = vec![
            ep("ble:aa", "Pixel 9", "ble", "AA:BB", false),
            ep("192.168.1.5:4000", "Pixel 9", "192.168.1.5", "4000", false),
            ep(
                "192.168.1.6:4000",
                "Pixel 9 Pro",
                "192.168.1.6",
                "4000",
                true,
            ),
        ];
        let pick = best_matching(&devices, "pixel 9").unwrap();
        assert_eq!(pick.id, "192.168.1.6:4000");
        let pick = best_matching(&devices, "pixel 9 pro").unwrap();
        assert_eq!(pick.id, "192.168.1.6:4000");
        let pick = best_matching(&devices, "pixel").unwrap();
        assert_eq!(pick.id, "192.168.1.6:4000");
        assert!(best_matching(&devices, "iphone").is_none());
    }

    #[test]
    fn ble_endpoint_addr_and_validation() {
        let b = ep("AA:BB", "Phone", "ble", "AA:BB", false);
        assert!(valid_endpoint(&b));
        assert!(is_ble(&b));
        assert_eq!(endpoint_addr(&b), "ble:AA:BB");
        let mut removed = b.clone();
        removed.present = Some(false);
        assert!(!valid_endpoint(&removed));
        let missing_port = ep("x", "Phone", "192.168.1.4", "", false);
        assert!(!valid_endpoint(&missing_port));
    }

    #[test]
    fn endpoint_label_marks_qr_and_bluetooth() {
        let d = ep("a", "Pixel", "192.168.1.5", "4000", true);
        assert_eq!(endpoint_label(&d), "Pixel [QR]");
        let b = ep("b", "Phone", "ble", "AA:BB", false);
        assert_eq!(endpoint_label(&b), "Phone [Bluetooth]");
    }

    #[test]
    fn text_payload_files_never_overwrite() {
        let td = tempfile::tempdir().unwrap();
        let a = save_text_payload(td.path(), "link", "https://example.com").unwrap();
        let b = save_text_payload(td.path(), "link", "https://example.org").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "https://example.com");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "https://example.org");
        assert!(a
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("quick-share-link-"));
    }

    #[test]
    fn saved_file_paths_use_destination_and_reject_unsafe_names() {
        let td = tempfile::tempdir().unwrap();
        let out_dir = td.path();
        let files = vec![
            "photo.jpg".to_string(),
            "renamed (1).txt".to_string(),
            "../x".to_string(),
            "sub/file.txt".to_string(),
            "..".to_string(),
            ".".to_string(),
            String::new(),
            "a\\b".to_string(),
        ];
        let dest = out_dir.join("dest");
        let paths = saved_file_paths(&files, Some(dest.to_str().unwrap()), out_dir);
        assert_eq!(
            paths,
            vec![dest.join("photo.jpg"), dest.join("renamed (1).txt")]
        );
        assert!(paths.iter().all(|p| p.is_absolute()));
        assert!(!paths.iter().any(|p| p.ends_with("x")));

        let paths = saved_file_paths(&files, None, out_dir);
        assert_eq!(
            paths,
            vec![out_dir.join("photo.jpg"), out_dir.join("renamed (1).txt")]
        );
    }

    fn outbound_msg(state: State) -> ChannelMessage {
        ChannelMessage {
            id: "192.168.1.5:4000".to_string(),
            direction: ChannelDirection::LibToFront,
            rtype: Some(TransferType::Outbound),
            state: Some(state),
            ..Default::default()
        }
    }

    async fn wait_transfer(
        svc: &QuickService,
        check: impl Fn(&TransferView) -> bool,
    ) -> TransferView {
        for _ in 0..200 {
            if let Some(t) = svc.snapshot().transfer {
                if check(&t) {
                    return t;
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!(
            "transfer never reached the expected state; last was {:?}",
            svc.snapshot().transfer
        );
    }

    fn test_service_with_device() -> (Arc<QuickService>, mpsc::Receiver<SendInfo>) {
        test_service_with_device_and_stats(None)
    }

    fn test_service_with_device_and_stats(
        stats: Option<Arc<Stats>>,
    ) -> (Arc<QuickService>, mpsc::Receiver<SendInfo>) {
        let rqs = RQS::new(Visibility::Invisible, None, None);
        let (send_tx, send_rx) = mpsc::channel::<SendInfo>(4);
        let svc = QuickService::new(rqs, send_tx, stats);
        let device = ep("192.168.1.5:4000", "Pixel 9", "192.168.1.5", "4000", false);
        svc.edit(|st| {
            st.discovering = true;
            st.devices.push(DeviceEntry {
                view: device_view(&device),
                ei: device,
            });
        });
        (svc, send_rx)
    }

    fn direction_files(snap: &crate::stats::StatsSnapshot, kind: TransferKind) -> (u64, u64) {
        let d = snap
            .directions
            .iter()
            .find(|d| d.kind == kind)
            .expect("direction present");
        (d.files, d.bytes)
    }

    #[test]
    fn vanished_sender_ends_pending_and_running_receives() {
        let stats = Arc::new(Stats::new());
        let (svc, _send_rx) = test_service_with_device_and_stats(Some(stats.clone()));
        let (action_tx, _action_rx) = broadcast::channel(8);
        let dir = tempfile::tempdir().unwrap();
        let mut ui = ReceiveUi::new(
            dir.path().to_path_buf(),
            svc.clone(),
            ReceivePolicy::gui(Vec::new()),
            true,
            Some(stats.clone()),
        );
        let inbound = |id: &str, state: State| {
            let mut cm = ChannelMessage {
                id: id.to_string(),
                direction: ChannelDirection::LibToFront,
                rtype: Some(TransferType::Inbound),
                state: Some(state),
                meta: Some(Default::default()),
                ..Default::default()
            };
            if let Some(meta) = cm.meta.as_mut() {
                meta.files = Some(vec!["a.jpg".into()]);
                meta.total_bytes = 10;
            }
            cm
        };
        // The engine's message for a lost connection: no type, no metadata.
        let lost = |id: &str| ChannelMessage {
            id: id.to_string(),
            direction: ChannelDirection::LibToFront,
            state: Some(State::Disconnected),
            ..Default::default()
        };

        ui.on_state(inbound("waiting", State::WaitingForUserConsent), &action_tx);
        ui.on_state(inbound("running", State::WaitingForUserConsent), &action_tx);
        ui.on_state(inbound("running", State::ReceivingFiles), &action_tx);
        assert_eq!(svc.snapshot().incoming.len(), 1);
        assert_eq!(stats.snapshot().active.len(), 2);

        ui.on_state(lost("outbound-device"), &action_tx);
        assert_eq!(stats.snapshot().active.len(), 2);

        ui.on_state(lost("waiting"), &action_tx);
        ui.on_state(lost("running"), &action_tx);
        assert!(svc.snapshot().incoming.is_empty());
        let snap = stats.snapshot();
        assert!(snap.active.is_empty());
        assert_eq!(snap.history.len(), 2);
        assert!(snap.history.iter().all(|h| !h.ok && !h.cancelled));
    }

    #[test]
    fn receive_policy_only_auto_accepts_when_allowed() {
        assert!(!ReceivePolicy::gui(Vec::new()).auto_accepts_now());
        assert!(ReceivePolicy::cli(true, false).auto_accepts_now());
        assert!(!ReceivePolicy::cli(false, true).auto_accepts_now());
        // Invalid trusted entries are ignored instead of auto-accepting.
        assert!(!ReceivePolicy::gui(vec!["bad".into()]).auto_accepts_now());
    }

    #[test]
    fn gui_incoming_requests_queue_accept_and_reject() {
        let rqs = RQS::new(Visibility::Invisible, None, None);
        let (send_tx, _send_rx) = mpsc::channel::<SendInfo>(4);
        let svc = QuickService::new(rqs, send_tx, None);
        let cm: ChannelMessage = serde_json::from_value(serde_json::json!({
            "id": "in-1",
            "direction": "LibToFront",
            "rtype": "Inbound",
            "state": "WaitingForUserConsent",
            "meta": {
                "id": "in-1",
                "source": { "name": "Pixel 9", "device_type": "Phone" },
                "pin_code": "4821",
                "files": ["photo.jpg", "notes.md"],
                "total_bytes": 4200,
                "ack_bytes": 0
            }
        }))
        .expect("consent message should deserialize");
        let mut actions = svc.msg_tx.subscribe();
        svc.add_incoming(&cm);
        let snap = svc.snapshot();
        assert_eq!(snap.incoming.len(), 1);
        let req = &snap.incoming[0];
        assert_eq!(req.id, "in-1");
        assert_eq!(req.from, "Pixel 9");
        assert_eq!(req.files, vec!["photo.jpg", "notes.md"]);
        assert_eq!(req.total_bytes, 4200);
        assert_eq!(req.pin.as_deref(), Some("4821"));

        // Re-adding the same request updates rather than duplicating it.
        svc.add_incoming(&cm);
        assert_eq!(svc.snapshot().incoming.len(), 1);

        assert!(svc.accept_incoming("in-1"));
        assert!(svc.snapshot().incoming.is_empty());
        let action = actions.try_recv().expect("accept action queued");
        assert_eq!(action.id, "in-1");
        assert_eq!(action.action, Some(ChannelAction::AcceptTransfer));
        assert!(!svc.accept_incoming("in-1"), "already handled");

        svc.add_incoming(&cm);
        assert!(svc.reject_incoming("in-1"));
        assert!(svc.snapshot().incoming.is_empty());
        let action = actions.try_recv().expect("reject action queued");
        assert_eq!(action.id, "in-1");
        assert_eq!(action.action, Some(ChannelAction::RejectTransfer));
        assert_eq!(svc.snapshot().incoming.len(), 0);
    }

    #[tokio::test]
    async fn service_send_tracks_outbound_transfer_until_finished() {
        let (svc, mut send_rx) = test_service_with_device();
        let state = svc.snapshot();
        assert_eq!(state.devices.len(), 1);
        assert_eq!(state.devices[0].label, "Pixel 9");
        assert_eq!(state.devices[0].kind, "lan");

        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let specs = vec![SendFileSpec {
            rel_path: "a.txt".into(),
            name: "a.txt".into(),
            size: 5,
            abs_path: path.clone(),
        }];
        let state = svc.send("192.168.1.5:4000", specs).await.unwrap();
        let t = state.transfer.as_ref().unwrap();
        assert_eq!(t.state, "connecting");
        assert_eq!(t.total_bytes, 5);
        assert_eq!(t.files[0].name, "a.txt");
        assert!(!state.discovering);
        assert!(state.devices.is_empty());

        let si = send_rx.recv().await.unwrap();
        assert_eq!(si.id, "192.168.1.5:4000");
        assert_eq!(si.addr, "192.168.1.5:4000");
        assert_eq!(si.name, "Pixel 9");
        match si.ob {
            OutboundPayload::Files(paths) => {
                assert_eq!(paths, vec![path.to_string_lossy().into_owned()])
            }
            _ => panic!("expected a files payload"),
        }

        svc.msg_tx.send(outbound_msg(State::SendingFiles)).unwrap();
        let t = wait_transfer(&svc, |t| t.state == "sending").await;
        assert!(!t.done);

        svc.msg_tx.send(outbound_msg(State::Finished)).unwrap();
        let t = wait_transfer(&svc, |t| t.done).await;
        assert_eq!(t.state, "finished");
        assert!(t.ok);
        assert_eq!(t.sent_bytes, 5);
        assert!(t.error.is_none());

        // Empty file lists are rejected before any device lookup.
        let err = svc.send("missing", Vec::new()).await.unwrap_err();
        assert_eq!(err.status(), 400);

        // A completed transfer is cleared when discovery restarts.
        let stopped = svc.stop_discovery().await;
        assert!(!stopped.discovering);
    }

    #[tokio::test]
    async fn service_send_can_be_cancelled_and_rejects_unknown_devices() {
        let (svc, _send_rx) = test_service_with_device();
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let spec = || SendFileSpec {
            rel_path: "a.txt".into(),
            name: "a.txt".into(),
            size: 5,
            abs_path: path.clone(),
        };

        let err = svc.send("nope", vec![spec()]).await.unwrap_err();
        assert_eq!(err.status(), 404);

        let state = svc.send("192.168.1.5:4000", vec![spec()]).await.unwrap();
        assert!(state.transfer.is_some());

        let mut actions = svc.msg_tx.subscribe();
        let state = svc.cancel();
        assert_eq!(state.transfer.unwrap().state, "cancelling");
        let action = loop {
            let cm = actions.recv().await.unwrap();
            if cm.action.is_some() {
                break cm;
            }
        };
        assert_eq!(action.action, Some(ChannelAction::CancelTransfer));

        svc.msg_tx.send(outbound_msg(State::Cancelled)).unwrap();
        let t = wait_transfer(&svc, |t| t.done).await;
        assert_eq!(t.state, "cancelled");
        assert!(!t.ok);
        assert!(t.error.is_none());
    }
    #[tokio::test]
    async fn service_send_records_quick_send_stats_on_success() {
        let stats = Arc::new(Stats::new());
        let (svc, mut send_rx) = test_service_with_device_and_stats(Some(stats.clone()));
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let specs = vec![SendFileSpec {
            rel_path: "a.txt".into(),
            name: "a.txt".into(),
            size: 5,
            abs_path: path.clone(),
        }];
        svc.send("192.168.1.5:4000", specs).await.unwrap();
        let _ = send_rx.recv().await.unwrap();

        let active = stats.snapshot();
        assert_eq!(active.active.len(), 1);
        assert_eq!(active.active[0].kind, TransferKind::QuickSend);
        assert_eq!(active.active[0].files, 1);
        assert_eq!(active.active[0].total_bytes, Some(5));

        svc.msg_tx.send(outbound_msg(State::Finished)).unwrap();
        let t = wait_transfer(&svc, |t| t.done).await;
        assert_eq!(t.state, "finished");
        assert!(t.ok);

        let snap = stats.snapshot();
        assert_eq!(snap.total_files, 1);
        assert_eq!(snap.total_bytes, 5);
        assert_eq!(direction_files(&snap, TransferKind::QuickSend), (1, 5));
        assert_eq!(snap.history.len(), 1);
        let h = &snap.history[0];
        assert_eq!(h.kind, TransferKind::QuickSend);
        assert!(h.ok);
        assert_eq!(h.files, 1);
        assert!(snap.active.is_empty());
    }

    #[tokio::test]
    async fn service_send_records_failure_stats_on_cancel() {
        let stats = Arc::new(Stats::new());
        let (svc, mut send_rx) = test_service_with_device_and_stats(Some(stats.clone()));
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let specs = vec![SendFileSpec {
            rel_path: "a.txt".into(),
            name: "a.txt".into(),
            size: 5,
            abs_path: path.clone(),
        }];
        svc.send("192.168.1.5:4000", specs).await.unwrap();
        let _ = send_rx.recv().await.unwrap();
        svc.cancel();
        svc.msg_tx.send(outbound_msg(State::Cancelled)).unwrap();
        let t = wait_transfer(&svc, |t| t.done).await;
        assert_eq!(t.state, "cancelled");

        let snap = stats.snapshot();
        assert_eq!(snap.total_files, 0);
        assert_eq!(direction_files(&snap, TransferKind::QuickSend), (0, 0));
        assert_eq!(snap.history.len(), 1);
        assert_eq!(snap.history[0].kind, TransferKind::QuickSend);
        assert!(!snap.history[0].ok);
        assert!(snap.active.is_empty());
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

    fn consent_cm(id: &str) -> ChannelMessage {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "direction": "LibToFront",
            "rtype": "Inbound",
            "state": "WaitingForUserConsent",
            "meta": {
                "id": id,
                "source": { "name": "Pixel 9", "device_type": "Phone" },
                "pin_code": "4821",
                "files": ["photo.jpg"],
                "total_bytes": 4200,
                "ack_bytes": 0
            }
        }))
        .expect("consent message should deserialize")
    }

    #[test]
    fn reannounce_schedule_is_2s_then_8s_for_2_minutes_then_30s() {
        let mut elapsed = Duration::ZERO;
        let mut delays = Vec::new();
        for _ in 0..20 {
            let delay = reannounce_delay(elapsed);
            delays.push(delay.as_secs());
            elapsed = elapsed.saturating_add(delay);
        }
        assert_eq!(delays[0], 2);
        assert!(
            delays[1..=14].iter().all(|&d| d == 8),
            "expected 8 s for the first two minutes: {delays:?}"
        );
        assert!(
            delays[15..].iter().all(|&d| d == 30),
            "expected 30 s after the first two minutes: {delays:?}"
        );
        // Boundary: the last 8 s step lands at 2 + 14 * 8 = 114 s; the next
        // would pass the two-minute mark, so it switches to 30 s.
        assert_eq!(
            reannounce_delay(Duration::from_secs(114)),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn service_changes_bump_on_queue_mutations_without_runtime() {
        let (svc, _send_rx) = test_service_with_device();
        let mut changes = svc.changes();
        let mut last = *changes.borrow_and_update();
        assert_eq!(last, 1, "setup mutation bumped before we subscribed");

        // Creating a receiver and reading snapshots are not changes.
        let _ = svc.changes();
        let _ = svc.snapshot();
        let _ = svc.qr_svg();
        assert_not_bumped(&mut changes, last, "reads");

        let cm = consent_cm("in-1");
        svc.add_incoming(&cm);
        assert_bumped(&mut changes, &mut last, "add_incoming");
        svc.add_incoming(&cm);
        assert_bumped(&mut changes, &mut last, "add_incoming update");
        assert!(svc.accept_incoming("in-1"));
        assert_bumped(&mut changes, &mut last, "accept_incoming");

        svc.add_incoming(&cm);
        assert_bumped(&mut changes, &mut last, "add_incoming");
        assert!(svc.reject_incoming("in-1"));
        assert_bumped(&mut changes, &mut last, "reject_incoming");

        svc.clear_incoming("in-1");
        assert_bumped(&mut changes, &mut last, "clear_incoming");
        svc.cancel_active();
        assert_bumped(&mut changes, &mut last, "cancel_active");
        let _ = svc.cancel();
        assert_bumped(&mut changes, &mut last, "cancel");
    }

    #[tokio::test]
    async fn service_changes_bump_on_discovery_send_and_engine_mutations() {
        // An unstarted engine fails discovery cleanly while still exercising
        // the state writes and their bumps.
        let rqs = RQS::new(Visibility::Invisible, None, None);
        let (send_tx, _send_rx) = mpsc::channel::<SendInfo>(4);
        let svc = QuickService::new(rqs, send_tx, None);
        let mut changes = svc.changes();
        let mut last = *changes.borrow_and_update();

        svc.reannounce().await;
        assert_not_bumped(&mut changes, last, "reannounce");
        assert!(svc.start_discovery(false).await.is_err());
        assert_bumped(&mut changes, &mut last, "start_discovery");
        let _ = svc.stop_discovery().await;
        assert_bumped(&mut changes, &mut last, "stop_discovery");
        svc.stop_engine().await;
        assert_bumped(&mut changes, &mut last, "stop_engine");

        let (svc, mut send_rx) = test_service_with_device();
        let mut changes = svc.changes();
        let mut last = *changes.borrow_and_update();
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let specs = vec![SendFileSpec {
            rel_path: "a.txt".into(),
            name: "a.txt".into(),
            size: 5,
            abs_path: path,
        }];
        svc.send("192.168.1.5:4000", specs).await.unwrap();
        assert_bumped(&mut changes, &mut last, "send");
        let _ = send_rx.recv().await.unwrap();
        svc.cancel();
        assert_bumped(&mut changes, &mut last, "cancel");
    }

    #[test]
    fn changes_work_without_receivers_before_subscribing() {
        let rqs = RQS::new(Visibility::Invisible, None, None);
        let (send_tx, _send_rx) = mpsc::channel::<SendInfo>(4);
        let svc = QuickService::new(rqs, send_tx, None);
        svc.add_incoming(&consent_cm("a"));
        svc.add_incoming(&consent_cm("b"));
        assert!(svc.accept_incoming("a"));

        let mut changes = svc.changes();
        let mut last = *changes.borrow_and_update();
        assert_eq!(last, 3);
        assert_eq!(svc.snapshot().incoming.len(), 1);
        assert!(svc.reject_incoming("b"));
        assert_bumped(&mut changes, &mut last, "reject after subscribe");
    }
}
