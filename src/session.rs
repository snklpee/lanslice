//! Headless share session used by the desktop GUI.
//!
//! Starts the same token-scoped web server and Quick Share receiver as the CLI
//! without touching the terminal, returns the URL + QR SVG the UI needs, and
//! exposes the shared [`QuickService`] for discovery and sending.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{bail, Context};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::cli::resolve_device_name;
use crate::net;
use crate::qr::render_svg;
use crate::quick::{QuickReceiver, QuickService, ReceivePolicy};
use crate::stats::Stats;
use crate::tls;
use crate::util::random_token;
use crate::web::{self, AppState, WebConfig};

/// Everything needed to start one share session. The GUI fills this from its
/// persisted settings; the CLI keeps its own argument parsing.
#[derive(Debug, Clone)]
pub struct ShareSettings {
    pub dir: PathBuf,
    /// `None` uses `lanslice (<hostname>)`.
    pub device_name: Option<String>,
    pub read_only: bool,
    pub include_hidden: bool,
    pub max_upload: Option<u64>,
    pub port: u16,
    pub host: Option<Ipv4Addr>,
    pub quick_share: bool,
    /// IPv4 CIDRs (canonical `a.b.c.d/prefix`) where inbound Quick Share
    /// transfers are auto-accepted; empty means always ask in-app.
    pub trusted_networks: Vec<String>,
}

/// Settings for the always-on Quick Share receiver that runs while no browser
/// share link is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveSettings {
    pub dir: PathBuf,
    /// `None` uses `lanslice (<hostname>)`.
    pub device_name: Option<String>,
    /// IPv4 CIDRs where inbound transfers are auto-accepted.
    pub trusted_networks: Vec<String>,
}

/// Public facts about a running share.
#[derive(Debug, Clone)]
pub struct ShareInfo {
    pub root: PathBuf,
    pub folder_name: String,
    pub token: String,
    pub url: String,
    /// Lowercase hex SHA-256 of the ephemeral self-signed certificate.
    pub fingerprint: String,
    /// DER-encoded certificate for this session (memory only).
    pub cert_der: Vec<u8>,
    pub port: u16,
    pub ip: IpAddr,
    pub iface: Option<String>,
    pub fallback_loopback: bool,
    pub device_name: String,
    pub quick_ready: bool,
    pub quick_warning: Option<String>,
    pub qr_svg: String,
    pub read_only: bool,
    pub include_hidden: bool,
    pub max_upload: Option<u64>,
}

/// A live share. Call [`ShareHandle::stop`] to shut the server and engine down.
pub struct ShareHandle {
    info: ShareInfo,
    quick: Option<Arc<QuickService>>,
    stats: Arc<Stats>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    server: Option<JoinHandle<()>>,
    quick_receiver: Option<QuickReceiver>,
}

impl ShareHandle {
    pub fn info(&self) -> &ShareInfo {
        &self.info
    }

    /// Shared Quick Share engine, when Quick Share is enabled and started.
    pub fn quick(&self) -> Option<Arc<QuickService>> {
        self.quick.clone()
    }

    /// Shared transfer statistics for this session.
    pub fn stats(&self) -> Arc<Stats> {
        self.stats.clone()
    }

    /// Kindly stop the HTTP server (with a short grace period for in-flight
    /// requests) and shut down Quick Share.
    pub async fn stop(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(q) = self.quick_receiver.take() {
            q.stop().await;
        }
        if let Some(mut server) = self.server.take() {
            if tokio::time::timeout(Duration::from_secs(2), &mut server)
                .await
                .is_err()
            {
                server.abort();
            }
        }
    }
}

/// Ensure the receive folder exists, then start the visible Quick Share
/// receiver with the GUI approval policy. Used for the always-on receiver.
pub async fn start_receiver_with_stats(
    settings: ReceiveSettings,
    stats: Option<Arc<Stats>>,
) -> anyhow::Result<QuickReceiver> {
    std::fs::create_dir_all(&settings.dir)
        .with_context(|| format!("cannot create '{}'", settings.dir.display()))?;
    let root = std::fs::canonicalize(&settings.dir)
        .with_context(|| format!("cannot open '{}'", settings.dir.display()))?;
    let md =
        std::fs::metadata(&root).with_context(|| format!("cannot inspect '{}'", root.display()))?;
    if !md.is_dir() {
        bail!("Not a folder: {}", settings.dir.display());
    }
    let device_name = resolve_device_name(&settings.device_name).map_err(anyhow::Error::msg)?;
    QuickReceiver::start_with_policy(
        root,
        device_name,
        ReceivePolicy::gui(settings.trusted_networks),
        true,
        stats,
    )
    .await
}

/// Validate `dir` and start sharing it. Must be called inside a Tokio runtime.
pub async fn start_share(settings: ShareSettings) -> anyhow::Result<ShareHandle> {
    start_share_with_stats(settings, None).await
}

/// Like [`start_share`], recording transfers into `stats` (or a fresh tracker
/// when `None`).
pub async fn start_share_with_stats(
    settings: ShareSettings,
    stats: Option<Arc<Stats>>,
) -> anyhow::Result<ShareHandle> {
    let stats = stats.unwrap_or_else(|| Arc::new(Stats::new()));
    let root = match std::fs::canonicalize(&settings.dir) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("Directory not found: {}", settings.dir.display())
        }
        Err(e) => bail!("Cannot open '{}': {e}", settings.dir.display()),
    };
    let md =
        std::fs::metadata(&root).with_context(|| format!("cannot inspect '{}'", root.display()))?;
    if !md.is_dir() {
        bail!("Not a folder: {}", settings.dir.display());
    }
    let folder_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "Shared folder".to_string());
    let device_name = resolve_device_name(&settings.device_name).map_err(anyhow::Error::msg)?;

    let token = random_token().context("could not generate a share token")?;
    let candidates = net::system_candidates();
    let selection = net::select(&candidates, settings.host);
    let listener = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], settings.port)))
        .await
        .with_context(|| {
            if settings.port == 0 {
                "could not bind the web server".to_string()
            } else {
                format!(
                    "could not listen on port {} (is another program using it?)",
                    settings.port
                )
            }
        })?;
    let port = listener.local_addr()?.port();
    let url = net::share_url(selection.primary, port, &token);
    let qr_svg = render_svg(&url).unwrap_or_default();

    let advertised: Vec<Ipv4Addr> = std::iter::once(selection.primary)
        .chain(selection.alternates.iter().map(|c| c.ip))
        .collect();
    let identity = tls::generate(&advertised).context("could not generate TLS certificate")?;
    let fingerprint = identity.fingerprint.clone();
    let cert_der = identity.cert_der.clone();

    // Mirror the CLI: a read-only share accepts no incoming Quick Share
    // transfers, so the engine is not started for it.
    let mut quick_warning: Option<String> = None;
    let mut quick_receiver: Option<QuickReceiver> = None;
    let mut quick_service: Option<Arc<QuickService>> = None;
    let want_quick = settings.quick_share && !settings.read_only;
    if want_quick {
        // The GUI has no terminal prompt. Incoming transfers require explicit
        // approval unless the current network is in the trusted list.
        match QuickReceiver::start_with_policy(
            root.clone(),
            device_name.clone(),
            ReceivePolicy::gui(settings.trusted_networks.clone()),
            true,
            Some(stats.clone()),
        )
        .await
        {
            Ok(q) => {
                quick_service = Some(q.service());
                quick_receiver = Some(q);
            }
            Err(e) => {
                quick_warning = Some(format!(
                    "Quick Share could not start: {e:#}. Browser sharing still works."
                ));
            }
        }
    }
    let quick_ready = quick_receiver.is_some();

    let state = AppState::new(WebConfig {
        root: root.clone(),
        token: token.clone(),
        folder_name: folder_name.clone(),
        read_only: settings.read_only,
        include_hidden: settings.include_hidden,
        max_upload: settings.max_upload,
        quick_share: quick_ready,
        quick: quick_service.clone(),
        device_name: device_name.clone(),
        quiet: true,
        stats: Some(stats.clone()),
    });
    let app = web::router(state);
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let acceptor = identity.acceptor;
    let mut server: JoinHandle<()> = tokio::spawn(async move {
        if let Err(e) = tls::serve(listener, acceptor, app, async move {
            let _ = shutdown_rx.await;
        })
        .await
        {
            eprintln!("lanslice web server error: {e}");
        }
    });

    // If the server task fails immediately (rare: the listener was already
    // bound), surface that before reporting success. Stop the Quick Share
    // engine we just started so a retry does not stack listeners and mDNS
    // advertisements.
    if let Ok(joined) = tokio::time::timeout(Duration::from_millis(50), &mut server).await {
        if let Some(q) = quick_receiver.take() {
            q.stop().await;
        }
        return match joined {
            Ok(()) => Err(anyhow::anyhow!("the web server stopped unexpectedly")),
            Err(e) => Err(anyhow::anyhow!("the web server task failed: {e}")),
        };
    }

    let info = ShareInfo {
        root,
        folder_name,
        token,
        url,
        fingerprint,
        cert_der,
        port,
        ip: IpAddr::V4(selection.primary),
        iface: selection.primary_iface.clone(),
        fallback_loopback: selection.primary_is_fallback_loopback,
        device_name,
        quick_ready,
        quick_warning,
        qr_svg,
        read_only: settings.read_only,
        include_hidden: settings.include_hidden,
        max_upload: settings.max_upload,
    };

    Ok(ShareHandle {
        info,
        quick: quick_service,
        stats,
        shutdown_tx: Some(shutdown_tx),
        server: Some(server),
        quick_receiver,
    })
}

/// One entry in the shared folder, for the GUI's file list.
#[derive(Debug, Clone)]
pub struct FolderItem {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

/// Read the immediate children of `root` using the same visibility rules as the
/// web listing: dirs first, then files, case-insensitive name order; symlinks,
/// special files, dotfiles (unless `include_hidden`) and `.lanslice-*` names
/// are skipped.
pub fn list_folder(root: &Path, include_hidden: bool) -> std::io::Result<Vec<FolderItem>> {
    let mut items: Vec<FolderItem> = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let Ok(entry) = entry else { continue };
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if crate::web::validate_segment(name, include_hidden).is_err() {
            continue;
        }
        let Ok(md) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if md.file_type().is_symlink() {
            continue;
        }
        let is_dir = md.is_dir();
        if !is_dir && !md.is_file() {
            continue;
        }
        let modified_ms = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64);
        items.push(FolderItem {
            name: name.to_owned(),
            is_dir,
            size: if is_dir { 0 } else { md.len() },
            modified_ms,
        });
        if items.len() >= crate::web::MAX_LIST_ENTRIES {
            break;
        }
    }
    items.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_listing_skips_hidden_symlinks_and_reserved_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("b.txt"), b"hello").unwrap();
        std::fs::write(dir.path().join("A.txt"), b"hi").unwrap();
        std::fs::write(dir.path().join(".secret"), b"x").unwrap();
        std::fs::write(dir.path().join(".lanslice-upload-1.part"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("b.txt"), dir.path().join("link.txt")).unwrap();

        let items = list_folder(dir.path(), false).unwrap();
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["sub", "A.txt", "b.txt"]);
        assert!(items[0].is_dir);
        assert_eq!(items[2].size, 5);
        assert!(items[2].modified_ms.is_some());

        let with_hidden = list_folder(dir.path(), true).unwrap();
        let names: Vec<&str> = with_hidden.iter().map(|i| i.name.as_str()).collect();
        assert!(names.contains(&".secret"));
        assert!(!names.contains(&".lanslice-upload-1.part"));
        assert!(!names.contains(&"link.txt"));
    }
}
