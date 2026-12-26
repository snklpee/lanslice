//! Top-level command dispatch for the CLI.

use std::io::{IsTerminal as _, Write as _};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tracing_subscriber::EnvFilter;

use crate::cli::{resolve_device_name, Cli, Command, SendArgs};
use crate::net::{self, Selection};
use crate::qr::render_terminal;
use crate::quick::{self, QuickReceiver, QuickService, SendRequest};
use crate::term::Term;
use crate::tls;
use crate::util::{human_size, random_token};
use crate::web::{self, AppState, WebConfig};

const MAX_SEND_WAIT_SECS: u64 = 7 * 24 * 60 * 60;

/// Run the parsed CLI.
pub async fn run(cli: Cli) -> anyhow::Result<()> {
    cli.validate().map_err(anyhow::Error::msg)?;
    setup_logging(cli.verbose);
    let term = Term::stdout();
    let mut cli = cli;
    match cli.command.take() {
        Some(Command::Control) => crate::control::run(cli).await,
        Some(Command::Send(args)) => run_send_command(cli, args, &term).await,
        None => run_receive_command(cli, &term).await,
    }
}

fn setup_logging(verbose: bool) {
    // Engine logs go to stderr and are off by default so the QR code and
    // prompts stay clean. --verbose (or RUST_LOG with --verbose) turns them on.
    let filter = if verbose {
        std::env::var("RUST_LOG").unwrap_or_else(|_| {
            "info,rqs_lib=debug,mdns_sd=warn,btleplug=off,bluez_async=off,neli=off,polling=off"
                .to_string()
        })
    } else {
        "off".to_string()
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(EnvFilter::new(filter))
        .with_target(false)
        .without_time()
        .try_init();
}

async fn run_send_command(cli: Cli, args: SendArgs, term: &Term) -> anyhow::Result<()> {
    let device_name = resolve_device_name(&cli.name).map_err(anyhow::Error::msg)?;
    let req = SendRequest {
        files: args.files,
        to: args.to,
        wait_secs: args.wait.min(MAX_SEND_WAIT_SECS),
        device_name,
        no_qr: cli.no_qr,
        quiet: false,
    };
    quick::run_send(req, term).await
}

fn quick_status(term: &Term, ready: bool, cli: &Cli) -> String {
    if ready {
        format!(
            "{} {}",
            term.green("ready"),
            term.dim("— Android can send from its share sheet")
        )
    } else if cli.read_only {
        term.dim("off (read-only share)")
    } else if cli.no_quick_share {
        term.dim("off (--no-quick-share)")
    } else if cli.url_only {
        term.dim("off (--url-only)")
    } else {
        term.red("unavailable — browser sharing only")
    }
}

async fn run_receive_command(cli: Cli, term: &Term) -> anyhow::Result<()> {
    // --- validate arguments before touching the network ---------------------
    let root = match std::fs::canonicalize(&cli.dir) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("Directory not found: {}", cli.dir.display())
        }
        Err(e) => bail!("Cannot open '{}': {e}", cli.dir.display()),
    };
    let md =
        std::fs::metadata(&root).with_context(|| format!("cannot inspect '{}'", root.display()))?;
    if !md.is_dir() {
        bail!("Not a folder: {}", cli.dir.display());
    }
    let folder_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "Shared folder".to_string());
    let device_name = resolve_device_name(&cli.name).map_err(anyhow::Error::msg)?;

    let url_only = cli.url_only;
    let enable_quick = !cli.no_quick_share && !url_only && !cli.read_only;
    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if enable_quick && !cli.yes && !interactive {
        bail!(
            "Quick Share receive needs an interactive terminal for the accept prompt.\n  \
             Use --yes to auto-accept, --no-quick-share for browser sharing only, or --read-only."
        );
    }

    // --- bind the browser server first so port errors don't leave engines up -
    let token = random_token().context("could not generate a share token")?;
    let candidates = net::system_candidates();
    let selection = net::select(&candidates, cli.host);
    let listener = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], cli.port)))
        .await
        .with_context(|| {
            if cli.port == 0 {
                "could not bind the web server".to_string()
            } else {
                format!(
                    "could not listen on port {} (is another program using it?)",
                    cli.port
                )
            }
        })?;
    let port = listener.local_addr()?.port();
    let url = net::share_url(selection.primary, port, &token);

    // --- ephemeral TLS certificate for this session -------------------------
    let advertised: Vec<std::net::Ipv4Addr> = std::iter::once(selection.primary)
        .chain(selection.alternates.iter().map(|c| c.ip))
        .collect();
    let identity = tls::generate(&advertised).context("could not generate TLS certificate")?;
    let fingerprint = identity.fingerprint.clone();

    // --- start the Android Quick Share receiver -----------------------------
    let mut quick_receiver: Option<QuickReceiver> = None;
    let mut quick_service: Option<Arc<QuickService>> = None;
    if enable_quick {
        match QuickReceiver::start(
            root.clone(),
            device_name.clone(),
            cli.yes,
            interactive,
            false,
        )
        .await
        {
            Ok(q) => {
                quick_service = Some(q.service());
                quick_receiver = Some(q);
            }
            Err(e) => {
                eprintln!(
                    "  ! Quick Share could not start: {e:#}\n    Browser/QR sharing will continue."
                );
            }
        }
    }
    let quick_ready = quick_receiver.is_some();

    // --- start the web server and print the banner ---------------------------
    let state = AppState::new(WebConfig {
        root: root.clone(),
        token: token.clone(),
        folder_name: folder_name.clone(),
        read_only: cli.read_only,
        include_hidden: cli.include_hidden,
        max_upload: cli.max_upload,
        quick_share: quick_ready,
        quick: quick_service,
        device_name: device_name.clone(),
        quiet: url_only,
        stats: None,
    });
    let app = web::router(state);
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let acceptor = identity.acceptor;
    let mut server = tokio::spawn(async move {
        tls::serve(listener, acceptor, app, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    if url_only {
        println!("{url}");
        let _ = std::io::stdout().flush();
        eprintln!("TLS certificate SHA-256: {fingerprint}");
        let _ = std::io::stderr().flush();
    } else {
        print_banner(
            term,
            &root,
            &device_name,
            &url,
            &token,
            port,
            &selection,
            &quick_status(term, quick_ready, &cli),
            quick_ready,
            cli.read_only,
            cli.yes,
            cli.max_upload,
            cli.no_qr,
        );
        eprintln!("  {} {fingerprint}", term.dim("TLS certificate SHA-256:"));
        let _ = std::io::stderr().flush();
    }

    // --- wait for Ctrl+C or a server failure --------------------------------
    let ctrl = tokio::signal::ctrl_c();
    tokio::pin!(ctrl);
    let outcome: anyhow::Result<()> = tokio::select! {
        _ = &mut ctrl => Ok(()),
        joined = &mut server => {
            match joined {
                Ok(Ok(())) => Err(anyhow!("the web server stopped unexpectedly")),
                Ok(Err(e)) => Err(anyhow!("the web server failed: {e}")),
                Err(e) => Err(anyhow!("the web server task failed: {e}")),
            }
        }
    };

    // Best-effort graceful shutdown; never let mDNS/Bluetooth teardown or a
    // stuck upload keep the process alive.
    let _ = shutdown_tx.send(());
    if let Some(q) = quick_receiver.take() {
        q.stop().await;
    }
    if outcome.is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(2), &mut server).await;
        if !server.is_finished() {
            server.abort();
        }
        if !url_only {
            println!("\n  {}", term.dim("Stopped."));
        }
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
fn print_banner(
    term: &Term,
    root: &Path,
    device_name: &str,
    url: &str,
    token: &str,
    port: u16,
    selection: &Selection,
    quick_note: &str,
    quick_ready: bool,
    read_only: bool,
    auto_accept: bool,
    max_upload: Option<u64>,
    no_qr: bool,
) {
    println!();
    println!(
        "  {}  {}",
        term.bold_orange("lanslice"),
        term.dim("· every nearby screen, one scan")
    );
    println!();

    let field = |label: &str, value: String| {
        println!("  {} {}", term.dim(&format!("{label:<14}")), value);
    };
    field("Shared folder", term.bold(&root.display().to_string()));
    field("On this device", device_name.to_string());
    field("Quick Share", quick_note.to_string());
    let writes = if read_only {
        term.yellow("read-only — no uploads are accepted")
    } else {
        match max_upload {
            Some(max) => format!(
                "enabled — uploads land in this folder (browser limit {} per file)",
                human_size(max)
            ),
            None => "enabled — uploads land in this folder".to_string(),
        }
    };
    field("Writes", writes);
    println!();

    if selection.primary_is_fallback_loopback {
        println!("  {}", term.bold("Open on this computer:"));
    } else {
        println!(
            "  {}",
            term.bold("Scan with any phone camera to open in a browser:")
        );
    }
    println!();

    if !no_qr {
        match render_terminal(url) {
            Ok(qr) => {
                for line in qr.lines() {
                    println!("{line}");
                }
                println!();
            }
            Err(e) => {
                println!(
                    "  {} Could not draw the QR code ({e}); use the link below.",
                    term.yellow("!")
                );
                println!();
            }
        }
    }

    println!("  {}", term.cyan(url));
    if let (Some(iface), false) = (
        selection.primary_iface.as_deref(),
        selection.primary_is_fallback_loopback,
    ) {
        let label = if selection.alternates.is_empty() {
            format!("via {iface}")
        } else {
            format!("via {iface} — if your phone cannot reach this address, try one below")
        };
        println!("  {}", term.dim(&label));
    }

    if !selection.alternates.is_empty() {
        println!();
        println!("  {}", term.dim("Other addresses on this computer:"));
        for c in &selection.alternates {
            let alt_url = net::share_url(c.ip, port, token);
            println!("    {}  {}", alt_url, term.dim(&format!("({})", c.name)));
        }
    }

    if selection.primary_is_fallback_loopback {
        println!();
        println!(
            "  {} No LAN address was found, so this link only works on this computer.",
            term.yellow("!")
        );
        println!(
            "    Connect to Wi-Fi or a phone hotspot, or pass {} with this computer's LAN IP.",
            term.bold("--host <ip>")
        );
    }

    println!();
    if quick_ready {
        println!(
            "  {} Quick Share → Send → {}",
            term.bold("Android:"),
            term.bold(device_name)
        );
        if auto_accept {
            println!(
                "  {} Incoming Quick Share transfers are auto-accepted ({}).",
                term.dim("Prompt:"),
                term.bold("--yes")
            );
        } else {
            println!(
                "  {} Approve incoming Quick Share transfers here; check the PIN matches the phone.",
                term.dim("Prompt:")
            );
        }
    }
    if !read_only {
        println!(
            "  {} No Wi-Fi router? Join your phone's hotspot (or share this computer's connection) — same command.",
            term.dim("Offline:")
        );
    }
    println!("  {}", term.dim("Press Ctrl+C to stop."));
    println!();
    let _ = std::io::stdout().flush();
}
