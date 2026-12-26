//! Local JSON lines control protocol: `lanslice control [DIR]`.
//!
//! One JSON object per stdout line reports responses to commands and
//! unsolicited state events. stdin carries one JSON command per line. The
//! session reuses the same [`session`] and [`QuickService`] machinery as the
//! desktop GUI, with incoming Quick Share approvals always queued until an
//! explicit `approve`/`reject` command names the request id.

use std::collections::HashSet;
use std::io::{BufRead, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};

use crate::cli::{resolve_device_name, Cli};
use crate::quick::{
    IncomingRequestView, QuickErr, QuickReceiver, QuickService, QuickStateView, SendFileSpec,
};
use crate::session::{self, ReceiveSettings, ShareHandle, ShareInfo, ShareSettings};
use crate::stats::Stats;

const PROTOCOL_VERSION: u32 = 1;
const MAX_SEND_FILES: usize = 200;
const EVENT_THROTTLE: Duration = Duration::from_millis(100);

/// Run `lanslice control [OPTIONS] [DIR]` until `shutdown`, Ctrl+C, or stdin
/// close, then stop the share session.
pub async fn run(cli: Cli) -> anyhow::Result<()> {
    let mut session = match start_session(&cli).await {
        Ok(session) => session,
        Err(err) => {
            emit_fatal(&err);
            return Err(err);
        }
    };

    let (out_tx, out_rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(writer_task(out_rx));

    // Subscribe before emitting `ready` and use the same Quick Share snapshot
    // for both the ready event and the incoming baseline, so changes around
    // startup cannot fall between the initial state and the event stream.
    let quick_changes = session.quick.as_ref().map(|quick| quick.changes());
    let stats_changes = session.stats.changes();
    let quick_baseline = session.quick_snapshot();
    let ready = session.status_with_quick(quick_baseline.clone());
    emit_serialized(&out_tx, "ready", &ready);

    protocol_loop(
        &session,
        &out_tx,
        quick_changes,
        stats_changes,
        quick_baseline,
    )
    .await;

    session.stop().await;
    drop(out_tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
    Ok(())
}

enum StopHandle {
    Share(Box<ShareHandle>),
    Receiver(Box<QuickReceiver>),
}

impl StopHandle {
    async fn stop(self) {
        match self {
            StopHandle::Share(handle) => (*handle).stop().await,
            StopHandle::Receiver(receiver) => (*receiver).stop().await,
        }
    }
}

struct Session {
    info: Option<ShareInfo>,
    root: PathBuf,
    folder_name: String,
    device_name: String,
    quick: Option<Arc<QuickService>>,
    stats: Arc<Stats>,
    stop: Option<StopHandle>,
    read_only: bool,
    include_hidden: bool,
    max_upload: Option<u64>,
}

impl Session {
    async fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.stop().await;
        }
    }

    fn quick_snapshot(&self) -> Option<QuickStateView> {
        self.quick.as_ref().map(|quick| quick.snapshot())
    }

    fn quick_service(&self) -> Result<Arc<QuickService>, ProtoError> {
        self.quick.clone().ok_or_else(|| {
            ProtoError::new(
                "quick_unavailable",
                "Quick Share is not running for this session",
            )
        })
    }

    fn status(&self) -> StatusView {
        self.status_with_quick(self.quick_snapshot())
    }

    fn status_with_quick(&self, quick: Option<QuickStateView>) -> StatusView {
        let incoming = quick
            .as_ref()
            .map(|snapshot| snapshot.incoming.clone())
            .unwrap_or_default();
        if let Some(info) = self.info.as_ref() {
            StatusView {
                protocol: PROTOCOL_VERSION,
                version: env!("CARGO_PKG_VERSION"),
                ready: true,
                web_enabled: true,
                receiver_only: false,
                running: true,
                root: info.root.display().to_string(),
                folder_name: info.folder_name.clone(),
                device_name: info.device_name.clone(),
                read_only: info.read_only,
                include_hidden: info.include_hidden,
                max_upload: info.max_upload,
                url: Some(info.url.clone()),
                token: Some(info.token.clone()),
                qr_svg: Some(info.qr_svg.clone()),
                fingerprint: Some(info.fingerprint.clone()),
                cert_der: Some(STANDARD.encode(&info.cert_der)),
                port: Some(info.port),
                ip: Some(info.ip.to_string()),
                iface: info.iface.clone(),
                fallback_loopback: Some(info.fallback_loopback),
                quick_ready: info.quick_ready,
                quick_available: self.quick.is_some(),
                quick_warning: info.quick_warning.clone(),
                incoming,
                quick,
            }
        } else {
            StatusView {
                protocol: PROTOCOL_VERSION,
                version: env!("CARGO_PKG_VERSION"),
                ready: true,
                web_enabled: false,
                receiver_only: true,
                running: true,
                root: self.root.display().to_string(),
                folder_name: self.folder_name.clone(),
                device_name: self.device_name.clone(),
                read_only: self.read_only,
                include_hidden: self.include_hidden,
                max_upload: self.max_upload,
                url: None,
                token: None,
                qr_svg: None,
                fingerprint: None,
                cert_der: None,
                port: None,
                ip: None,
                iface: None,
                fallback_loopback: None,
                quick_ready: self.quick.is_some(),
                quick_available: self.quick.is_some(),
                quick_warning: None,
                incoming,
                quick,
            }
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusView {
    protocol: u32,
    version: &'static str,
    ready: bool,
    web_enabled: bool,
    receiver_only: bool,
    running: bool,
    root: String,
    folder_name: String,
    device_name: String,
    read_only: bool,
    include_hidden: bool,
    max_upload: Option<u64>,
    url: Option<String>,
    token: Option<String>,
    qr_svg: Option<String>,
    fingerprint: Option<String>,
    /// Base64 (standard alphabet, padded) DER bytes of the session certificate.
    cert_der: Option<String>,
    port: Option<u16>,
    ip: Option<String>,
    iface: Option<String>,
    fallback_loopback: Option<bool>,
    quick_ready: bool,
    quick_available: bool,
    quick_warning: Option<String>,
    incoming: Vec<IncomingRequestView>,
    quick: Option<QuickStateView>,
}

async fn start_session(cli: &Cli) -> anyhow::Result<Session> {
    let stats = Arc::new(Stats::new());
    if cli.no_web {
        let root = validate_dir(&cli.dir)?;
        let folder_name = folder_name_for(&root);
        let device_name = resolve_device_name(&cli.name).map_err(anyhow::Error::msg)?;
        let receiver = session::start_receiver_with_stats(
            ReceiveSettings {
                dir: root.clone(),
                device_name: cli.name.clone(),
                trusted_networks: Vec::new(),
            },
            Some(stats.clone()),
        )
        .await
        .context("could not start the Quick Share receiver")?;
        let quick = Some(receiver.service());
        Ok(Session {
            info: None,
            root,
            folder_name,
            device_name,
            quick,
            stats,
            stop: Some(StopHandle::Receiver(Box::new(receiver))),
            read_only: false,
            include_hidden: cli.include_hidden,
            max_upload: None,
        })
    } else {
        let settings = ShareSettings {
            dir: cli.dir.clone(),
            device_name: cli.name.clone(),
            read_only: cli.read_only,
            include_hidden: cli.include_hidden,
            max_upload: cli.max_upload,
            port: cli.port,
            host: cli.host,
            quick_share: !cli.no_quick_share,
            trusted_networks: Vec::new(),
        };
        let handle = session::start_share_with_stats(settings, Some(stats.clone())).await?;
        let info = handle.info().clone();
        let quick = handle.quick();
        Ok(Session {
            root: info.root.clone(),
            folder_name: info.folder_name.clone(),
            device_name: info.device_name.clone(),
            read_only: info.read_only,
            include_hidden: info.include_hidden,
            max_upload: info.max_upload,
            info: Some(info),
            quick,
            stats,
            stop: Some(StopHandle::Share(Box::new(handle))),
        })
    }
}

fn validate_dir(dir: &Path) -> anyhow::Result<PathBuf> {
    let root = match std::fs::canonicalize(dir) {
        Ok(path) => path,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            bail!("Directory not found: {}", dir.display())
        }
        Err(err) => bail!("Cannot open '{}': {err}", dir.display()),
    };
    let md =
        std::fs::metadata(&root).with_context(|| format!("cannot inspect '{}'", root.display()))?;
    if !md.is_dir() {
        bail!("Not a folder: {}", dir.display());
    }
    Ok(root)
}

fn folder_name_for(root: &Path) -> String {
    root.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "Shared folder".to_string())
}

fn emit_fatal(err: &anyhow::Error) {
    let line = json!({
        "type": "response",
        "id": Value::Null,
        "ok": false,
        "error": {
            "code": "start_failed",
            "message": format!("{err:#}"),
        }
    });
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

async fn writer_task(mut rx: mpsc::UnboundedReceiver<String>) {
    use tokio::io::AsyncWriteExt;
    let mut stdout = tokio::io::stdout();
    while let Some(line) = rx.recv().await {
        if stdout.write_all(line.as_bytes()).await.is_err() {
            break;
        }
        if stdout.write_all(b"\n").await.is_err() {
            break;
        }
        if stdout.flush().await.is_err() {
            break;
        }
    }
}

fn send_json(out: &mpsc::UnboundedSender<String>, value: Value) {
    if let Ok(line) = serde_json::to_string(&value) {
        let _ = out.send(line);
    }
}

fn emit_event(out: &mpsc::UnboundedSender<String>, event: &str, data: Value) {
    send_json(
        out,
        json!({
            "type": "event",
            "event": event,
            "data": data,
        }),
    );
}

fn emit_serialized<T: Serialize>(out: &mpsc::UnboundedSender<String>, event: &str, data: &T) {
    if let Ok(value) = serde_json::to_value(data) {
        emit_event(out, event, value);
    }
}

fn emit_response(
    out: &mpsc::UnboundedSender<String>,
    id: Option<Value>,
    result: Result<Value, ProtoError>,
) {
    let id = id.unwrap_or(Value::Null);
    let value = match result {
        Ok(result) => json!({
            "type": "response",
            "id": id,
            "ok": true,
            "result": result,
        }),
        Err(err) => json!({
            "type": "response",
            "id": id,
            "ok": false,
            "error": {
                "code": err.code,
                "message": err.message,
            },
        }),
    };
    send_json(out, value);
}

#[derive(Debug)]
struct ProtoError {
    code: &'static str,
    message: String,
}

impl ProtoError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_request", message)
    }
}

impl From<crate::web::FsError> for ProtoError {
    fn from(err: crate::web::FsError) -> Self {
        use crate::web::FsError::{BadRequest, Forbidden, Internal, NotFound};
        match err {
            BadRequest(message) => Self::new("bad_request", message),
            Forbidden(message) => Self::new("forbidden", message),
            NotFound(message) => Self::new("not_found", message),
            Internal(message) => Self::new("internal", message),
        }
    }
}

fn from_quick_err(err: QuickErr) -> ProtoError {
    match err {
        QuickErr::BadRequest(message) => ProtoError::new("bad_request", message),
        QuickErr::NotFound(message) => ProtoError::new("not_found", message),
        QuickErr::Conflict(message) => ProtoError::new("conflict", message),
        QuickErr::Internal(message) => ProtoError::new("internal", message),
    }
}

fn to_value<T: Serialize>(value: T) -> Result<Value, ProtoError> {
    serde_json::to_value(value)
        .map_err(|err| ProtoError::new("internal", format!("Could not encode response: {err}")))
}

enum CommandOutcome {
    Continue,
    Shutdown { id: Option<Value> },
}

fn spawn_stdin_lines() -> mpsc::UnboundedReceiver<String> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf);
                    let line = text.trim_end_matches(['\r', '\n']).to_string();
                    if tx.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    rx
}

async fn wait_watch(rx: &mut Option<watch::Receiver<u64>>) {
    if let Some(rx) = rx {
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    } else {
        std::future::pending::<()>().await;
    }
}

async fn wait_stats_changed(rx: &mut watch::Receiver<u64>) {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn protocol_loop(
    session: &Session,
    out: &mpsc::UnboundedSender<String>,
    mut quick_changes: Option<watch::Receiver<u64>>,
    mut stats_changes: watch::Receiver<u64>,
    quick_baseline: Option<QuickStateView>,
) {
    let mut lines = spawn_stdin_lines();
    let mut last_incoming = quick_baseline
        .map(|snapshot| snapshot.incoming)
        .unwrap_or_default();
    let mut quick_dirty = false;
    let mut stats_dirty = false;
    let mut tick = tokio::time::interval(EVENT_THROTTLE);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick.tick().await;
    let mut ctrl_c = Box::pin(tokio::signal::ctrl_c());
    let mut shutdown: Option<Option<Value>> = None;

    loop {
        tokio::select! {
            line = lines.recv() => {
                match line {
                    None => break,
                    Some(line) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match handle_line(session, trimmed, out).await {
                            CommandOutcome::Continue => {}
                            CommandOutcome::Shutdown { id } => {
                                shutdown = Some(id);
                                break;
                            }
                        }
                    }
                }
            }
            _ = wait_watch(&mut quick_changes) => {
                quick_dirty = true;
            }
            _ = wait_stats_changed(&mut stats_changes) => {
                stats_dirty = true;
            }
            _ = tick.tick() => {
                flush_state(
                    session,
                    out,
                    &mut last_incoming,
                    &mut quick_dirty,
                    &mut stats_dirty,
                    false,
                );
            }
            _ = &mut ctrl_c => {
                break;
            }
        }
    }

    // Always deliver the final snapshots before the session is stopped, and
    // before the shutdown response so a client that stops reading after the
    // response has still seen the final state.
    flush_state(
        session,
        out,
        &mut last_incoming,
        &mut quick_dirty,
        &mut stats_dirty,
        true,
    );
    if let Some(id) = shutdown {
        emit_response(out, id, Ok(json!({ "stopping": true })));
    }
}

fn flush_state(
    session: &Session,
    out: &mpsc::UnboundedSender<String>,
    last_incoming: &mut Vec<IncomingRequestView>,
    quick_dirty: &mut bool,
    stats_dirty: &mut bool,
    force: bool,
) {
    if force || *quick_dirty {
        *quick_dirty = false;
        if let Some(quick) = session.quick.as_ref() {
            let snapshot = quick.snapshot();
            if snapshot.incoming != *last_incoming {
                let added: Vec<IncomingRequestView> = snapshot
                    .incoming
                    .iter()
                    .filter(|request| {
                        !last_incoming
                            .iter()
                            .any(|old| old.id == request.id && old == *request)
                    })
                    .cloned()
                    .collect();
                let removed: Vec<String> = last_incoming
                    .iter()
                    .filter(|old| !snapshot.incoming.iter().any(|request| request.id == old.id))
                    .map(|old| old.id.clone())
                    .collect();
                emit_event(
                    out,
                    "incoming",
                    json!({
                        "incoming": snapshot.incoming,
                        "added": added,
                        "removed": removed,
                    }),
                );
                *last_incoming = snapshot.incoming.clone();
            }
            emit_serialized(out, "quick", &snapshot);
        }
    }
    if force || *stats_dirty {
        *stats_dirty = false;
        emit_serialized(out, "stats", &session.stats.snapshot());
    }
}

async fn handle_line(
    session: &Session,
    line: &str,
    out: &mpsc::UnboundedSender<String>,
) -> CommandOutcome {
    let value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(err) => {
            emit_response(
                out,
                None,
                Err(ProtoError::new(
                    "parse_error",
                    format!("Invalid JSON: {err}"),
                )),
            );
            return CommandOutcome::Continue;
        }
    };
    let Some(obj) = value.as_object() else {
        emit_response(
            out,
            None,
            Err(ProtoError::new(
                "parse_error",
                "Each input line must be a JSON object",
            )),
        );
        return CommandOutcome::Continue;
    };
    let id = obj.get("id").cloned();
    let Some(raw_cmd) = obj.get("cmd").or_else(|| obj.get("command")) else {
        emit_response(out, id, Err(ProtoError::invalid("Missing 'cmd' field")));
        return CommandOutcome::Continue;
    };
    let Some(raw_cmd) = raw_cmd.as_str() else {
        emit_response(out, id, Err(ProtoError::invalid("'cmd' must be a string")));
        return CommandOutcome::Continue;
    };
    let command = normalize_command(raw_cmd);
    if command == "shutdown" || command == "quit" || command == "exit" || command == "close" {
        return CommandOutcome::Shutdown { id };
    }
    let result = dispatch(session, &command, obj).await;
    emit_response(out, id, result);
    CommandOutcome::Continue
}

fn normalize_command(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('_', "-")
}

async fn dispatch(
    session: &Session,
    command: &str,
    obj: &Map<String, Value>,
) -> Result<Value, ProtoError> {
    match command {
        "help" | "?" | "commands" => Ok(help_value(obj)),
        "status" | "info" => to_value(session.status()),
        "qr" | "share-qr" | "qrcode" => cmd_qr(session, obj),
        "fingerprint" | "certificate" | "cert" => cmd_fingerprint(session),
        "stats" | "statistics" | "metrics" => cmd_stats(session, obj),
        "stats-reset" | "reset-stats" => {
            session.stats.reset();
            to_value(session.stats.snapshot())
        }
        "progress" | "activity" => to_value(json!({
            "quick": session.quick_snapshot(),
            "stats": session.stats.snapshot(),
        })),
        "quick" | "quick-state" | "state" => {
            let quick = session.quick_service()?;
            to_value(quick.snapshot())
        }
        "discover" | "find" | "find-devices" | "discover-devices" | "search" => {
            cmd_discover(session, obj, false).await
        }
        "discover-qr" | "qr-discover" | "find-qr" => cmd_discover(session, obj, true).await,
        "stop-discovery" | "discover-stop" | "quick-stop" | "stop-quick" => {
            cmd_stop_discovery(session).await
        }
        "send" | "quick-send" => cmd_send(session, obj).await,
        "cancel" | "quick-cancel" => cmd_cancel(session),
        "approve" | "accept" | "approve-incoming" | "accept-incoming" => {
            cmd_approval(session, obj, true)
        }
        "reject" | "decline" | "reject-incoming" | "decline-incoming" => {
            cmd_approval(session, obj, false)
        }
        other => Err(ProtoError::new(
            "unknown_command",
            format!("Unknown command '{other}'. Send {{\"cmd\":\"help\"}} for the command list."),
        )),
    }
}

fn field<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    for key in keys {
        if let Some(value) = obj.get(*key) {
            return Some(value);
        }
    }
    for container in ["params", "args"] {
        if let Some(map) = obj.get(container).and_then(Value::as_object) {
            for key in keys {
                if let Some(value) = map.get(*key) {
                    return Some(value);
                }
            }
        }
    }
    None
}

fn bool_field(obj: &Map<String, Value>, keys: &[&str], default: bool) -> Result<bool, ProtoError> {
    match field(obj, keys) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(Value::String(text)) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(true),
            "false" | "0" | "no" => Ok(false),
            other => Err(ProtoError::invalid(format!(
                "'{}' must be true or false, not '{other}'",
                keys[0]
            ))),
        },
        Some(_) => Err(ProtoError::invalid(format!(
            "'{}' must be a boolean",
            keys[0]
        ))),
    }
}

fn string_field_opt(obj: &Map<String, Value>, keys: &[&str]) -> Result<Option<String>, ProtoError> {
    match field(obj, keys) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(ProtoError::invalid(format!(
            "'{}' must be a string",
            keys[0]
        ))),
    }
}

fn cmd_qr(session: &Session, obj: &Map<String, Value>) -> Result<Value, ProtoError> {
    let scope = string_field_opt(obj, &["scope", "which"])?
        .map(|scope| scope.trim().to_ascii_lowercase())
        .filter(|scope| !scope.is_empty())
        .unwrap_or_else(|| "share".to_string());
    match scope.as_str() {
        "share" | "web" | "link" => {
            let Some(info) = session.info.as_ref() else {
                return Err(ProtoError::new(
                    "web_disabled",
                    "No web server is running (receiver-only mode)",
                ));
            };
            Ok(json!({
                "scope": "share",
                "url": info.url,
                "svg": info.qr_svg,
                "fingerprint": info.fingerprint,
                "certDer": STANDARD.encode(&info.cert_der),
            }))
        }
        "quick" | "discovery" | "quickshare" => {
            let quick = session.quick_service()?;
            let snapshot = quick.snapshot();
            let svg = match quick.qr_svg() {
                Some(Ok(svg)) => Some(svg),
                Some(Err(err)) => {
                    return Err(ProtoError::new(
                        "internal",
                        format!("Could not render Quick Share QR: {err}"),
                    ))
                }
                None => None,
            };
            Ok(json!({
                "scope": "quick",
                "url": snapshot.qr_url,
                "svg": svg,
                "active": snapshot.qr_url.is_some(),
            }))
        }
        "all" | "both" => {
            let share = match session.info.as_ref() {
                Some(info) => json!({
                    "url": info.url,
                    "svg": info.qr_svg,
                    "fingerprint": info.fingerprint,
                    "certDer": STANDARD.encode(&info.cert_der),
                }),
                None => Value::Null,
            };
            let quick = match session.quick.as_ref() {
                Some(quick) => {
                    let snapshot = quick.snapshot();
                    let svg = match quick.qr_svg() {
                        Some(Ok(svg)) => Some(svg),
                        Some(Err(_)) => None,
                        None => None,
                    };
                    json!({
                        "url": snapshot.qr_url,
                        "svg": svg,
                        "active": snapshot.qr_url.is_some(),
                    })
                }
                None => Value::Null,
            };
            Ok(json!({ "scope": "all", "share": share, "quick": quick }))
        }
        other => Err(ProtoError::invalid(format!(
            "Unknown QR scope '{other}' (use 'share', 'quick' or 'all')"
        ))),
    }
}

fn cmd_fingerprint(session: &Session) -> Result<Value, ProtoError> {
    let Some(info) = session.info.as_ref() else {
        return Err(ProtoError::new(
            "web_disabled",
            "No web server is running (receiver-only mode)",
        ));
    };
    Ok(json!({
        "algorithm": "sha256",
        "fingerprint": info.fingerprint,
        "certDer": STANDARD.encode(&info.cert_der),
    }))
}

fn cmd_stats(session: &Session, obj: &Map<String, Value>) -> Result<Value, ProtoError> {
    if bool_field(obj, &["reset"], false)? {
        session.stats.reset();
    }
    to_value(session.stats.snapshot())
}

async fn cmd_discover(
    session: &Session,
    obj: &Map<String, Value>,
    force_qr: bool,
) -> Result<Value, ProtoError> {
    let quick = session.quick_service()?;
    let qr = force_qr || bool_field(obj, &["qr", "withQr", "withQR"], false)?;
    quick
        .start_discovery(qr)
        .await
        .map_err(|message| ProtoError::new("quick_error", message))?;
    to_value(quick.snapshot())
}

async fn cmd_stop_discovery(session: &Session) -> Result<Value, ProtoError> {
    let quick = session.quick_service()?;
    to_value(quick.stop_discovery().await)
}

fn paths_field(obj: &Map<String, Value>) -> Result<Vec<String>, ProtoError> {
    let Some(value) = field(obj, &["paths", "files"]) else {
        return Err(ProtoError::invalid("Missing 'paths' array of file paths"));
    };
    match value {
        Value::String(path) => Ok(vec![path.clone()]),
        Value::Array(items) => {
            let mut paths = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                match item {
                    Value::String(path) => paths.push(path.clone()),
                    Value::Object(map) => {
                        let Some(path) = map.get("path").and_then(Value::as_str) else {
                            return Err(ProtoError::invalid(format!(
                                "'paths[{index}]' must contain a string 'path'"
                            )));
                        };
                        paths.push(path.to_string());
                    }
                    _ => {
                        return Err(ProtoError::invalid(format!(
                            "'paths[{index}]' must be a string or an object with a 'path'"
                        )))
                    }
                }
            }
            Ok(paths)
        }
        _ => Err(ProtoError::invalid(
            "'paths' must be an array of file paths",
        )),
    }
}

fn resolve_device_id(
    quick: &Arc<QuickService>,
    obj: &Map<String, Value>,
) -> Result<String, ProtoError> {
    if let Some(id) = string_field_opt(obj, &["deviceId", "device"])? {
        if id.trim().is_empty() {
            return Err(ProtoError::invalid("'deviceId' cannot be empty"));
        }
        return Ok(id);
    }
    if let Some(to) = string_field_opt(obj, &["to", "deviceName"])? {
        let needle = to.trim().to_lowercase();
        if needle.is_empty() {
            return Err(ProtoError::invalid("'to' cannot be empty"));
        }
        let snapshot = quick.snapshot();
        let matches: Vec<_> = snapshot
            .devices
            .iter()
            .filter(|device| {
                device.name.to_lowercase().contains(&needle)
                    || device.label.to_lowercase().contains(&needle)
                    || device.id.to_lowercase().contains(&needle)
            })
            .collect();
        return match matches.len() {
            1 => Ok(matches[0].id.clone()),
            0 => Err(ProtoError::new(
                "not_found",
                format!("No nearby device matches '{to}'"),
            )),
            _ => Err(ProtoError::new(
                "bad_request",
                format!("Multiple nearby devices match '{to}'; use deviceId"),
            )),
        };
    }
    Err(ProtoError::invalid(
        "Missing 'deviceId' (or 'to' device-name substring)",
    ))
}

fn resolve_send_paths(raw_paths: &[String]) -> Result<Vec<SendFileSpec>, ProtoError> {
    if raw_paths.is_empty() {
        return Err(ProtoError::new(
            "bad_request",
            "Choose at least one file to send",
        ));
    }
    if raw_paths.len() > MAX_SEND_FILES {
        return Err(ProtoError::new(
            "bad_request",
            format!("Too many files for one Quick Share transfer (maximum {MAX_SEND_FILES})"),
        ));
    }
    let mut specs = Vec::with_capacity(raw_paths.len());
    let mut seen_names: HashSet<String> = HashSet::new();
    for raw in raw_paths {
        let raw_path = Path::new(raw);
        if !raw_path.is_absolute() {
            return Err(ProtoError::new(
                "bad_request",
                format!("Send paths must be absolute: {raw}"),
            ));
        }
        let metadata = std::fs::symlink_metadata(raw_path).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                ProtoError::new("not_found", format!("File not found: {raw}"))
            } else if err.kind() == std::io::ErrorKind::PermissionDenied {
                ProtoError::new("forbidden", format!("Permission denied: {raw}"))
            } else {
                ProtoError::new("bad_request", format!("Could not read '{raw}': {err}"))
            }
        })?;
        if metadata.file_type().is_symlink() {
            return Err(ProtoError::new(
                "forbidden",
                format!("Symlinks are not allowed: {raw}"),
            ));
        }
        if !metadata.is_file() {
            return Err(ProtoError::new("not_found", format!("Not a file: {raw}")));
        }
        let Some(name) = raw_path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
        else {
            return Err(ProtoError::new(
                "bad_request",
                format!("Invalid file name: {raw}"),
            ));
        };
        let canonical = std::fs::canonicalize(raw_path).map_err(|err| {
            ProtoError::new("bad_request", format!("Could not resolve '{raw}': {err}"))
        })?;
        if !seen_names.insert(name.to_lowercase()) {
            return Err(ProtoError::new(
                "bad_request",
                format!(
                    "Two selected files are both named '{name}'. Rename one or send them separately."
                ),
            ));
        }
        specs.push(SendFileSpec {
            rel_path: name.to_string(),
            name: name.to_string(),
            size: metadata.len(),
            abs_path: canonical,
        });
    }
    Ok(specs)
}

async fn cmd_send(session: &Session, obj: &Map<String, Value>) -> Result<Value, ProtoError> {
    let quick = session.quick_service()?;
    let device_id = resolve_device_id(&quick, obj)?;
    let raw_paths = paths_field(obj)?;
    let specs = resolve_send_paths(&raw_paths)?;
    quick
        .send(&device_id, specs)
        .await
        .map_err(from_quick_err)?;
    to_value(quick.snapshot())
}

fn cmd_cancel(session: &Session) -> Result<Value, ProtoError> {
    let quick = session.quick_service()?;
    to_value(quick.cancel())
}

fn approval_id(obj: &Map<String, Value>) -> Result<String, ProtoError> {
    let value = field(
        obj,
        &["requestId", "approvalId", "transferId", "incomingId"],
    );
    let Some(value) = value else {
        return Err(ProtoError::invalid(
            "Missing 'requestId' (the incoming transfer id)",
        ));
    };
    match value {
        Value::String(id) if !id.trim().is_empty() => Ok(id.clone()),
        _ => Err(ProtoError::invalid(
            "'requestId' must be a non-empty string",
        )),
    }
}

fn cmd_approval(
    session: &Session,
    obj: &Map<String, Value>,
    approve: bool,
) -> Result<Value, ProtoError> {
    let id = approval_id(obj)?;
    let quick = session.quick_service()?;
    let handled = if approve {
        quick.accept_incoming(&id)
    } else {
        quick.reject_incoming(&id)
    };
    if !handled {
        return Err(ProtoError::new(
            "not_found",
            format!("No pending incoming transfer with id '{id}'"),
        ));
    }
    let snapshot = quick.snapshot();
    if approve {
        Ok(json!({
            "id": &id,
            "requestId": &id,
            "approved": true,
            "accepted": true,
            "quick": snapshot,
        }))
    } else {
        Ok(json!({
            "id": &id,
            "requestId": &id,
            "approved": false,
            "rejected": true,
            "accepted": false,
            "quick": snapshot,
        }))
    }
}

const HELP_TEXT: &str = "\
lanslice control protocol v1 — one JSON object per line on stdin and stdout.
Send {\"id\":\"1\",\"cmd\":\"status\"} and read lines until a response with id \"1\".
Unsolicited {\"type\":\"event\"} lines (ready, incoming, quick, stats) arrive between responses;
progress events are coalesced (~100 ms) and may be delayed while a command runs. Final state is
flushed before shutdown. Commands: help, status, qr, fingerprint, stats, progress, quick, discover,
discover-qr, stop-discovery, send, cancel, approve, reject, shutdown. Use approve/reject with an
explicit requestId; transfers are never auto-accepted. Full docs: docs/CLI.md.";

fn help_value(obj: &Map<String, Value>) -> Value {
    let commands = json!([
        {
            "name": "help",
            "aliases": ["?", "commands"],
            "description": "Describe the protocol, commands and events.",
            "params": { "topic": "optional command name to focus" }
        },
        {
            "name": "status",
            "aliases": ["info"],
            "description": "Return the current share session, Quick Share state, URL, QR, fingerprint and pending approvals."
        },
        {
            "name": "qr",
            "aliases": ["share-qr", "qrcode"],
            "description": "Return the QR URL/SVG and certificate fingerprint. Scope 'share' (default), 'quick' (Quick Share discovery QR), or 'all'.",
            "params": { "scope": "share | quick | all" }
        },
        {
            "name": "fingerprint",
            "aliases": ["certificate", "cert"],
            "description": "Return the SHA-256 certificate fingerprint (lowercase hex) and the DER certificate as base64."
        },
        {
            "name": "stats",
            "aliases": ["statistics", "metrics", "stats-reset", "reset-stats"],
            "description": "Return the session statistics snapshot; pass reset:true (or use stats-reset) to clear counters first."
        },
        {
            "name": "progress",
            "aliases": ["activity"],
            "description": "Return the current Quick Share state and statistics snapshot together."
        },
        {
            "name": "quick",
            "aliases": ["quick-state", "state"],
            "description": "Return the Quick Share state: discovery, QR, nearby devices, active transfer and pending approvals."
        },
        {
            "name": "discover",
            "aliases": ["find", "find-devices", "discover-devices", "search", "discover-qr"],
            "description": "Start nearby Quick Share discovery. Pass qr:true (or use discover-qr) to also start a QR session.",
            "params": { "qr": "optional boolean, default false" }
        },
        {
            "name": "stop-discovery",
            "aliases": ["discover-stop", "quick-stop", "stop-quick"],
            "description": "Stop Quick Share discovery and clear nearby devices."
        },
        {
            "name": "send",
            "aliases": ["quick-send"],
            "description": "Send files to a discovered device. Paths must be explicit absolute local file paths selected by the trusted controller (max 200, unique basenames); relative paths and symlinks are rejected.",
            "params": { "deviceId": "id from quick/discover", "to": "optional device-name substring instead of deviceId", "paths": "array of absolute file paths" }
        },
        {
            "name": "cancel",
            "aliases": ["quick-cancel"],
            "description": "Ask Quick Share to cancel the active outbound transfer."
        },
        {
            "name": "approve",
            "aliases": ["accept", "approve-incoming", "accept-incoming"],
            "description": "Accept one pending incoming Quick Share request by explicit requestId.",
            "params": { "requestId": "pending incoming request id (required; aliases approvalId, transferId, incomingId)" }
        },
        {
            "name": "reject",
            "aliases": ["decline", "reject-incoming", "decline-incoming"],
            "description": "Decline one pending incoming Quick Share request by explicit requestId.",
            "params": { "requestId": "pending incoming request id (required; aliases approvalId, transferId, incomingId)" }
        },
        {
            "name": "shutdown",
            "aliases": ["quit", "exit", "close"],
            "description": "Flush final quick/stats state, stop the web server/Quick Share engine and exit cleanly."
        }
    ]);
    let events = json!([
        {
            "event": "ready",
            "description": "Emitted once after startup with the same shape as the status result; subscriptions are established before it and its incoming list is the baseline for later incoming events."
        },
        {
            "event": "incoming",
            "description": "Pending approval list changed (queued, updated or resolved).",
            "data": { "incoming": "all pending requests", "added": "new or updated requests", "removed": "resolved ids" }
        },
        {
            "event": "quick",
            "description": "Quick Share state changed: discovery, QR, devices, active transfer progress/state or incoming approvals. Coalesced (~100 ms) and best-effort while a command is running.",
            "data": "QuickStateView"
        },
        {
            "event": "stats",
            "description": "Session statistics changed: browser uploads/downloads and Quick Share transfers. Coalesced (~100 ms) and best-effort while a command is running.",
            "data": "StatsSnapshot"
        }
    ]);
    let errors = json!([
        "parse_error",
        "invalid_request",
        "unknown_command",
        "web_disabled",
        "quick_unavailable",
        "quick_error",
        "not_found",
        "bad_request",
        "forbidden",
        "conflict",
        "internal"
    ]);
    let topic = field(obj, &["topic", "about"])
        .and_then(Value::as_str)
        .map(normalize_command);
    let mut result = json!({
        "protocol": PROTOCOL_VERSION,
        "transport": "JSON lines on stdin/stdout",
        "description": "Local control protocol for a lanslice share session. Every stdout line is a JSON object.",
        "commands": commands,
        "events": events,
        "errors": errors,
        "text": HELP_TEXT,
    });
    if let Some(topic) = topic {
        let filtered: Vec<Value> = commands
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry["name"].as_str() == Some(topic.as_str())
                    || entry["aliases"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|alias| alias.as_str() == Some(topic.as_str()))
            })
            .cloned()
            .collect();
        if !filtered.is_empty() {
            result["topic"] = Value::String(topic);
            result["commands"] = Value::Array(filtered);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receiver_only_session() -> Session {
        Session {
            info: None,
            root: PathBuf::from("/tmp/shared"),
            folder_name: "shared".to_string(),
            device_name: "lanslice (Test)".to_string(),
            quick: None,
            stats: Arc::new(Stats::new()),
            stop: None,
            read_only: false,
            include_hidden: false,
            max_upload: None,
        }
    }

    #[test]
    fn receiver_only_status_has_no_web_or_certificate() {
        let session = receiver_only_session();
        let status = session.status();
        assert!(!status.web_enabled);
        assert!(status.receiver_only);
        assert!(status.running);
        assert_eq!(status.root, "/tmp/shared");
        assert_eq!(status.folder_name, "shared");
        assert!(status.url.is_none());
        assert!(status.qr_svg.is_none());
        assert!(status.fingerprint.is_none());
        assert!(status.cert_der.is_none());
        assert!(status.token.is_none());
        assert!(status.quick.is_none());
    }

    #[test]
    fn receiver_only_rejects_web_commands() {
        let session = receiver_only_session();
        let err = cmd_qr(&session, &Map::new()).unwrap_err();
        assert_eq!(err.code, "web_disabled");
        let err = cmd_fingerprint(&session).unwrap_err();
        assert_eq!(err.code, "web_disabled");
        let err = cmd_cancel(&session).unwrap_err();
        assert_eq!(err.code, "quick_unavailable");
    }

    #[test]
    fn help_lists_core_commands_and_filters_topic() {
        let all = help_value(&Map::new());
        let names: Vec<&str> = all["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["name"].as_str().unwrap())
            .collect();
        for expected in [
            "help",
            "status",
            "qr",
            "fingerprint",
            "stats",
            "progress",
            "discover",
            "send",
            "cancel",
            "approve",
            "reject",
            "shutdown",
        ] {
            assert!(names.contains(&expected), "missing help entry {expected}");
        }
        let mut obj = Map::new();
        obj.insert("topic".into(), json!("approve"));
        let one = help_value(&obj);
        assert_eq!(one["commands"].as_array().unwrap().len(), 1);
        assert_eq!(one["commands"][0]["name"], "approve");
    }

    #[test]
    fn approval_id_requires_explicit_request_id_not_correlation_id() {
        let mut obj = Map::new();
        assert!(approval_id(&obj).is_err());
        obj.insert("requestId".into(), json!("req-1"));
        assert_eq!(approval_id(&obj).unwrap(), "req-1");
        let obj: Map<String, Value> =
            serde_json::from_str(r#"{"cmd":"approve","id":"req-2"}"#).unwrap();
        assert!(approval_id(&obj).is_err());
        let obj: Map<String, Value> =
            serde_json::from_str(r#"{"cmd":"approve","id":"msg","requestId":"req-3"}"#).unwrap();
        assert_eq!(approval_id(&obj).unwrap(), "req-3");
        let obj: Map<String, Value> =
            serde_json::from_str(r#"{"cmd":"approve","params":{"requestId":"req-4"}}"#).unwrap();
        assert_eq!(approval_id(&obj).unwrap(), "req-4");
        let obj: Map<String, Value> =
            serde_json::from_str(r#"{"cmd":"approve","params":{"id":"req-5"}}"#).unwrap();
        assert!(approval_id(&obj).is_err());
        let obj: Map<String, Value> =
            serde_json::from_str(r#"{"cmd":"approve","approvalId":"req-6"}"#).unwrap();
        assert_eq!(approval_id(&obj).unwrap(), "req-6");
    }

    #[test]
    fn send_paths_require_absolute_regular_non_symlink_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("a.txt");
        std::fs::write(&file, b"hello").unwrap();
        let file_str = file.to_string_lossy().into_owned();

        let specs = resolve_send_paths(std::slice::from_ref(&file_str)).unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "a.txt");
        assert_eq!(specs[0].rel_path, "a.txt");
        assert_eq!(specs[0].size, 5);
        assert_eq!(specs[0].abs_path, file);

        let err = resolve_send_paths(&["a.txt".to_string()]).unwrap_err();
        assert_eq!(err.code, "bad_request");

        let missing = root.join("missing.txt");
        let err = resolve_send_paths(&[missing.to_string_lossy().into_owned()]).unwrap_err();
        assert_eq!(err.code, "not_found");

        let err = resolve_send_paths(&[root.to_string_lossy().into_owned()]).unwrap_err();
        assert_eq!(err.code, "not_found");

        #[cfg(unix)]
        {
            let link = root.join("link.txt");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            let err = resolve_send_paths(&[link.to_string_lossy().into_owned()]).unwrap_err();
            assert_eq!(err.code, "forbidden");
        }

        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let other = sub.join("a.txt");
        std::fs::write(&other, b"other").unwrap();
        let err =
            resolve_send_paths(&[file_str, other.to_string_lossy().into_owned()]).unwrap_err();
        assert_eq!(err.code, "bad_request");
    }

    #[test]
    fn command_names_normalize_case_and_underscores() {
        assert_eq!(normalize_command(" Stop_Discovery "), "stop-discovery");
        assert_eq!(normalize_command("QR"), "qr");
    }
}
