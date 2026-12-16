//! Native Android Quick Share integration.
//!
//! All cryptography, protobuf framing, mDNS, BLE and QR-token matching live in
//! the pinned `rqs_lib` engine (asulwer/rquickshare). This module is the
//! terminal front end: receive prompts + progress, and the send flow with QR
//! discovery.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::OpenOptions;
use std::io::{IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context};
use rqs_lib::channel::{
    subscribe_progress, ChannelAction, ChannelDirection, ChannelMessage, ProgressGate, TransferType,
};
use rqs_lib::{EndpointInfo, OutboundPayload, SendInfo, State, TextPayloadType, Visibility, RQS};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

use crate::qr::render_terminal;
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

/// A running Quick Share receiver. Dropping it leaves cleanup to the caller;
/// call [`QuickReceiver::stop`] on shutdown.
pub struct QuickReceiver {
    rqs: RQS,
    ui_task: JoinHandle<()>,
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
        let mut rqs = RQS::new(Visibility::Visible, None, Some(share_dir.clone()));
        rqs.set_device_name(Some(device_name));
        let (_send_tx, _ble_rx) = rqs
            .run()
            .await
            .context("could not start the Quick Share receiver")?;

        let action_tx = rqs.message_sender.clone();
        let state_rx = action_tx.subscribe();
        let ui = ReceiveUi::new(share_dir, auto_accept, interactive, quiet);
        let ui_task = tokio::spawn(async move { ui.run(state_rx, action_tx).await });

        Ok(Self { rqs, ui_task })
    }

    /// Stop discovery and the engine with a bounded wait so mDNS/Bluetooth
    /// teardown can never wedge the process.
    pub async fn stop(mut self) {
        self.ui_task.abort();
        self.rqs.stop_discovery();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.rqs.stop()).await;
    }
}

struct ReceiveUi {
    term: Term,
    quiet: bool,
    auto_accept: bool,
    out_dir: PathBuf,
    pending: VecDeque<ChannelMessage>,
    active_prompt: Option<String>,
    line_rx: Option<mpsc::UnboundedReceiver<String>>,
    last_state: HashMap<String, State>,
    terminal: HashSet<String>,
    announced: HashSet<String>,
    milestones: HashMap<String, u8>,
}

impl ReceiveUi {
    fn new(out_dir: PathBuf, auto_accept: bool, interactive: bool, quiet: bool) -> Self {
        Self {
            term: Term::stdout(),
            quiet,
            auto_accept,
            out_dir,
            pending: VecDeque::new(),
            active_prompt: None,
            line_rx: if interactive && !auto_accept {
                Some(spawn_stdin_lines())
            } else {
                None
            },
            last_state: HashMap::new(),
            terminal: HashSet::new(),
            announced: HashSet::new(),
            milestones: HashMap::new(),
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
        if cm.direction != ChannelDirection::LibToFront || cm.rtype != Some(TransferType::Inbound) {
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
            self.last_state.insert(id.clone(), state.clone());
            if self.auto_accept {
                self.print_incoming(&cm, true);
                send_action(action_tx, &id, ChannelAction::AcceptTransfer);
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
                self.terminal.insert(id.clone());
                self.milestones.remove(&id);
                self.last_state.insert(id.clone(), state);
                self.print_finished(&cm);
            }
            State::Rejected => {
                self.terminal.insert(id.clone());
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
                self.terminal.insert(id.clone());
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
                let was_active = matches!(
                    self.last_state.get(&id),
                    Some(State::ReceivingFiles) | Some(State::WaitingForUserConsent)
                );
                self.terminal.insert(id.clone());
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
        if cm.rtype != Some(TransferType::Inbound) || self.quiet {
            return;
        }
        let Some(meta) = cm.meta.as_ref() else { return };
        if meta.total_bytes == 0 {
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

    fn print_finished(&self, cm: &ChannelMessage) {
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
                match save_text_payload(&self.out_dir, kind, payload) {
                    Ok(path) => {
                        if !self.quiet {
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
                    }
                    Err(e) => {
                        if !self.quiet {
                            println!(
                                "  {} Received {} from {} but could not save it: {}",
                                t.yellow("!"),
                                kind,
                                t.bold(&from),
                                e
                            );
                            println!("      {}", ellipsize(&terminal_safe(payload.trim()), 160));
                        }
                    }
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
    if req.to.is_none() && !std::io::stdin().is_terminal() {
        bail!("No terminal available to choose a device. Pass --to <name> when running non-interactively.");
    }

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

    let mut rqs = RQS::new(Visibility::Invisible, None, None);
    rqs.set_device_name(Some(req.device_name.clone()));
    let (send_tx, _ble_rx) = rqs
        .run()
        .await
        .context("could not start the Quick Share service")?;

    let result: anyhow::Result<()> = async {
        let (etx, mut erx) = broadcast::channel::<EndpointInfo>(64);
        let qr_url = rqs
            .discovery_with_qr(etx)
            .context("could not start Quick Share discovery")?;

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
            println!("  {}", term.bold("Make your phone discoverable:"));
            println!(
                "    {} Scan this QR with your Android camera or Quick Share scanner",
                term.orange("1.")
            );
            println!("    {} Or open Quick Share → Receive on the phone", term.orange("2."));
            println!(
                "    {} Keep both devices on the same Wi-Fi or phone hotspot",
                term.orange("3.")
            );
            println!("    {} Tap this device when Android shows the PIN", term.orange("4."));
            println!();
        }
        if !req.no_qr {
            let qr = render_terminal(&qr_url).map_err(anyhow::Error::msg)?;
            if !req.quiet {
                print!("{qr}");
                println!();
            }
        } else if !req.quiet {
            println!("  Quick Share QR link: {qr_url}");
            println!();
        }

        // --- discovery -----------------------------------------------------
        let mut line_rx = if req.to.is_none() {
            Some(spawn_stdin_lines())
        } else {
            None
        };
        let mut devices: Vec<EndpointInfo> = Vec::new();
        let mut listed_once = false;
        let mut waiting_prompt_shown = false;
        let deadline = if req.wait_secs == 0 {
            None
        } else {
            Some(Instant::now() + Duration::from_secs(req.wait_secs))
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

            tokio::select! {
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
                        println!("    • Scan the QR code above with the phone's camera; it opens Quick Share's receiver");
                        println!("    • Or open Quick Share → Receive on the Android phone");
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
                                            prompt_user("    Choose a device [number or name, l = list, q = quit]: ");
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
                        prompt_user("    Choose a device [number or name, l = list, q = quit]: ");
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
                        prompt_user("    Choose a device [number or name, l = list, q = quit]: ");
                        continue;
                    }
                    if let Ok(number) = lower.parse::<usize>() {
                        if number >= 1 && number <= devices.len() {
                            break devices[number - 1].clone();
                        }
                        println!("    {} No device number {number}.", term.yellow("!"));
                        prompt_user("    Choose a device [number or name, l = list, q = quit]: ");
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
                    prompt_user("    Choose a device [number or name, l = list, q = quit]: ");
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
}
