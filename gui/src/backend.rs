//! Background Tokio runtime that owns the lanslice share session.
//!
//! The UI thread talks to it with [`Command`]s and drains [`Event`]s in its
//! `poll` hook; the backend wakes Rune with the `Waker` after every event.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use lanslice::quick::{QuickService, SendFileSpec};
use lanslice::session::{start_share, ShareHandle, ShareInfo, ShareSettings};
use rune::Waker;
use tokio::sync::mpsc::UnboundedSender;

pub enum Command {
    Start(ShareSettings),
    Stop,
    QuickDiscover { with_qr: bool },
    QuickStop,
    QuickCancel,
    QuickSend {
        device_id: String,
        paths: Vec<PathBuf>,
    },
}

pub enum Event {
    Started {
        info: ShareInfo,
        quick: Option<Arc<QuickService>>,
    },
    StartFailed(String),
    Stopped,
    /// Result of a Quick Share action; `Ok(())` means the action was accepted.
    QuickResult(Result<(), String>),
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
            let emit = |ev: Event| {
                let _ = event_tx.send(ev);
                thread_waker();
            };
            rt.block_on(async move {
                let mut handle: Option<ShareHandle> = None;
                while let Some(cmd) = cmd_rx.recv().await {
                    match cmd {
                        Command::Start(settings) => {
                            if let Some(old) = handle.take() {
                                old.stop().await;
                            }
                            match start_share(settings).await {
                                Ok(new_handle) => {
                                    let info = new_handle.info().clone();
                                    let quick = new_handle.quick();
                                    handle = Some(new_handle);
                                    emit(Event::Started { info, quick });
                                }
                                Err(e) => emit(Event::StartFailed(format!("{e:#}"))),
                            }
                        }
                        Command::Stop => {
                            if let Some(old) = handle.take() {
                                old.stop().await;
                            }
                            emit(Event::Stopped);
                        }
                        Command::QuickDiscover { with_qr } => {
                            let Some(quick) = handle.as_ref().and_then(|h| h.quick()) else {
                                emit(Event::QuickResult(Err(
                                    "Quick Share is not available in this share".to_string(),
                                )));
                                continue;
                            };
                            let result = quick.start_discovery(with_qr).await.map(|_| ());
                            emit(Event::QuickResult(result));
                        }
                        Command::QuickStop => {
                            let Some(quick) = handle.as_ref().and_then(|h| h.quick()) else {
                                emit(Event::QuickResult(Err(
                                    "Quick Share is not available in this share".to_string(),
                                )));
                                continue;
                            };
                            let _ = quick.stop_discovery().await;
                            emit(Event::QuickResult(Ok(())));
                        }
                        Command::QuickCancel => {
                            if let Some(quick) = handle.as_ref().and_then(|h| h.quick()) {
                                let _ = quick.cancel();
                            }
                            emit(Event::QuickResult(Ok(())));
                        }
                        Command::QuickSend { device_id, paths } => {
                            let Some(quick) = handle.as_ref().and_then(|h| h.quick()) else {
                                emit(Event::QuickResult(Err(
                                    "Quick Share is not available in this share".to_string(),
                                )));
                                continue;
                            };
                            let result = match build_specs(paths) {
                                Ok(specs) => quick
                                    .send(&device_id, specs)
                                    .await
                                    .map(|_| ())
                                    .map_err(|e| e.message().to_string()),
                                Err(e) => Err(e),
                            };
                            emit(Event::QuickResult(result));
                        }
                    }
                }
                // The UI dropped its command sender (app closing): clean up.
                if let Some(old) = handle.take() {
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
