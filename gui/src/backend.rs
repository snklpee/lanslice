//! Background Tokio runtime that owns the lanslice share session.
//!
//! The UI thread talks to it with [`Command`]s and drains [`Event`]s in its
//! `poll` hook; the backend wakes Rune with the `Waker` after every event.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use lanslice::quick::{QuickReceiver, QuickSender, QuickService, SendFileSpec};
use lanslice::session::{
    start_receiver_with_stats, start_share_with_stats, ReceiveSettings, ShareHandle, ShareInfo,
    ShareSettings,
};
use lanslice::stats::Stats;
use rune::Waker;
use tokio::sync::mpsc::UnboundedSender;

pub enum Command {
    Start(ShareSettings),
    Stop,
    /// Start, update, or stop the always-on Quick Share receiver. `None`
    /// disables it (Quick Share off or read-only).
    ConfigureReceiver(Option<ReceiveSettings>),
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

/// Keep the desired idle receiver in sync with `idle`. The link-share engine
/// takes priority; callers only invoke this while no `ShareHandle` is active.
async fn sync_idle_receiver(
    idle: &mut Option<(QuickReceiver, ReceiveSettings)>,
    desired: Option<ReceiveSettings>,
    stats: &Arc<Stats>,
    emit: &mut impl FnMut(Event),
) {
    if idle
        .as_ref()
        .is_some_and(|(_, cfg)| Some(cfg) == desired.as_ref())
    {
        return;
    }
    let had_idle = if let Some((old, _)) = idle.take() {
        old.stop().await;
        true
    } else {
        false
    };
    let Some(cfg) = desired else {
        if had_idle {
            emit(Event::QuickStopped);
        }
        return;
    };
    match start_receiver_with_stats(cfg.clone(), Some(stats.clone())).await {
        Ok(receiver) => {
            let quick = receiver.service();
            *idle = Some((receiver, cfg));
            emit(Event::QuickReady {
                quick,
                stats: stats.clone(),
            });
        }
        Err(e) => emit(Event::ReceiverFailed(format!(
            "Quick Share receive could not start: {e:#}"
        ))),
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
                let mut idle: Option<(QuickReceiver, ReceiveSettings)> = None;
                let mut desired_receiver: Option<ReceiveSettings> = None;
                let mut send_only: Option<QuickSender> = None;
                let mut send_only_name: Option<String> = None;
                while let Some(cmd) = cmd_rx.recv().await {
                    match cmd {
                        Command::Start(settings) => {
                            if let Some(old) = handle.take() {
                                old.stop().await;
                            }
                            if let Some(old) = send_only.take() {
                                old.stop().await;
                            }
                            send_only_name = None;
                            if let Some((old, _)) = idle.take() {
                                old.stop().await;
                            }
                            match start_share_with_stats(settings, Some(stats.clone())).await {
                                Ok(new_handle) => {
                                    let info = new_handle.info().clone();
                                    let quick = new_handle.quick();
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
                                    sync_idle_receiver(
                                        &mut idle,
                                        desired_receiver.clone(),
                                        &stats,
                                        &mut emit,
                                    )
                                    .await;
                                }
                            }
                        }
                        Command::Stop => {
                            if let Some(old) = handle.take() {
                                old.stop().await;
                            }
                            emit(Event::Stopped);
                            sync_idle_receiver(
                                &mut idle,
                                desired_receiver.clone(),
                                &stats,
                                &mut emit,
                            )
                            .await;
                        }
                        Command::ConfigureReceiver(cfg) => {
                            desired_receiver = cfg;
                            if handle.is_none() {
                                // The idle receiver replaces any transient
                                // invisible send-only engine.
                                if let Some(old) = send_only.take() {
                                    old.stop().await;
                                }
                                send_only_name = None;
                                sync_idle_receiver(
                                    &mut idle,
                                    desired_receiver.clone(),
                                    &stats,
                                    &mut emit,
                                )
                                .await;
                            }
                        }
                        Command::IncomingAccept(id) => {
                            let service = handle
                                .as_ref()
                                .and_then(|h| h.quick())
                                .or_else(|| idle.as_ref().map(|(q, _)| q.service()));
                            if let Some(service) = service {
                                let _ = service.accept_incoming(&id);
                            }
                        }
                        Command::IncomingReject(id) => {
                            let service = handle
                                .as_ref()
                                .and_then(|h| h.quick())
                                .or_else(|| idle.as_ref().map(|(q, _)| q.service()));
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
                            } else if let Some((receiver, _)) = idle.as_ref() {
                                receiver.service()
                            } else {
                                let reuse = send_only.is_some() && send_only_name == device_name;
                                if !reuse {
                                    if let Some(old) = send_only.take() {
                                        old.stop().await;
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
                                .or_else(|| idle.as_ref().map(|(q, _)| q.service()))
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
                                .or_else(|| idle.as_ref().map(|(q, _)| q.service()))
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
                                .or_else(|| idle.as_ref().map(|(q, _)| q.service()))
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
                            }
                            send_only_name = None;
                            emit(Event::QuickStopped);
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
                if let Some((old, _)) = idle.take() {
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
    use std::time::Duration;

    fn touch(dir: &std::path::Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"hello").unwrap();
        path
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
        let started = backend
            .events
            .recv_timeout(Duration::from_secs(10))
            .expect("backend should report Started");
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
        match backend
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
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
        match backend.events.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::QuickResult(Err(msg)) => assert!(msg.contains("Find nearby devices")),
            _ => panic!("expected a QuickResult error"),
        }

        backend.send(Command::Stop);
        match backend
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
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
        match backend
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            Event::StartFailed(msg) => assert!(msg.contains("Directory not found")),
            _ => panic!("expected StartFailed event"),
        }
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
}
