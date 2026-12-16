//! Command-line interface.

use std::net::Ipv4Addr;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

const EXAMPLES: &str = "\
Examples:
  lanslice                         Share the current folder (web QR + Quick Share)
  lanslice ~/Photos                Share a specific folder
  lanslice --read-only --yes       Share read-only and auto-accept Quick Share
  lanslice --port 8080 ~/Public    Use a fixed web port
  lanslice send video.mp4          Send a file to an Android phone via Quick Share

On the phone: scan the QR code with any camera, or open Quick Share and pick this device.";

#[derive(Debug, Parser)]
#[command(
    name = "lanslice",
    version,
    about = "Share a folder with every nearby screen: QR/browser transfers for any device, plus native Android Quick Share.",
    after_help = EXAMPLES,
    override_usage = "lanslice [OPTIONS] [DIR]\n       lanslice send [OPTIONS] <FILE>...",
    subcommand_negates_reqs = true,
    disable_help_subcommand = true
)]
pub struct Cli {
    /// Send files to an Android device using Quick Share
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Directory to share (default: current directory)
    #[arg(value_name = "DIR", default_value = ".")]
    pub dir: PathBuf,

    /// Quick Share device name shown on nearby phones (default: lanslice (<hostname>))
    #[arg(long, global = true, value_name = "NAME")]
    pub name: Option<String>,

    /// Do not draw QR codes in the terminal
    #[arg(long, global = true)]
    pub no_qr: bool,

    /// Print engine debug logs
    #[arg(long, global = true)]
    pub verbose: bool,

    /// Auto-accept incoming Quick Share transfers (no terminal prompt)
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// Do not accept uploads from browsers or Quick Share
    #[arg(long)]
    pub read_only: bool,

    /// Expose dotfiles in the browser and Quick Share discovery metadata
    #[arg(long)]
    pub include_hidden: bool,

    /// Maximum size per browser upload, e.g. 500MB or 4GiB (default: unlimited)
    #[arg(long, value_name = "SIZE", value_parser = parse_size)]
    pub max_upload: Option<u64>,

    /// Web server port (default: random free port)
    #[arg(short = 'p', long, value_name = "PORT", default_value_t = 0)]
    pub port: u16,

    /// IPv4 address to put in the QR link (default: auto-detected LAN address)
    #[arg(long, value_name = "IP")]
    pub host: Option<Ipv4Addr>,

    /// Browser/QR sharing only; do not advertise as a Quick Share device
    #[arg(long)]
    pub no_quick_share: bool,

    /// Print only the browser URL and serve (implies --no-qr and --no-quick-share)
    #[arg(long)]
    pub url_only: bool,
}

impl Cli {
    /// Reject options that only make sense when sharing a folder when they
    /// are combined with `send` (for example `lanslice --yes send file`).
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.command, Some(Command::Send(_))) {
            return Ok(());
        }
        let mut used: Vec<&str> = Vec::new();
        if self.yes {
            used.push("--yes");
        }
        if self.read_only {
            used.push("--read-only");
        }
        if self.include_hidden {
            used.push("--include-hidden");
        }
        if self.max_upload.is_some() {
            used.push("--max-upload");
        }
        if self.port != 0 {
            used.push("--port");
        }
        if self.host.is_some() {
            used.push("--host");
        }
        if self.no_quick_share {
            used.push("--no-quick-share");
        }
        if self.url_only {
            used.push("--url-only");
        }
        if used.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "{} can only be used when sharing a folder, not with 'send'",
                used.join(", ")
            ))
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Send files to an Android device using its built-in Quick Share
    Send(SendArgs),
}

#[derive(Debug, Args)]
pub struct SendArgs {
    /// Files to send (folders are not supported by Quick Share)
    #[arg(value_name = "FILE", required = true, num_args = 1..)]
    pub files: Vec<PathBuf>,

    /// Choose a discovered device by name substring (required without a terminal)
    #[arg(long, value_name = "NAME")]
    pub to: Option<String>,

    /// Seconds to wait for a device to appear; 0 waits forever
    #[arg(long, value_name = "SECONDS", default_value_t = 45)]
    pub wait: u64,
}

/// Parse a human size like `500MB`, `4GiB`, `1.5 GB` or plain bytes.
/// Decimal units are powers of 1000; `KiB`/`MiB`/`GiB` (and short `Ki`/`Mi`)
/// are powers of 1024.
pub fn parse_size(raw: &str) -> Result<u64, String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err("size cannot be empty".to_string());
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (number, unit) = s.split_at(split);
    let unit = unit.trim();
    if number.is_empty() {
        return Err(format!("'{raw}' has no number"));
    }
    let multiplier: u64 = match unit {
        "" | "b" => 1,
        "k" | "kb" => 1_000,
        "ki" | "kib" => 1024,
        "m" | "mb" => 1_000_000,
        "mi" | "mib" => 1024 * 1024,
        "g" | "gb" => 1_000_000_000,
        "gi" | "gib" => 1024 * 1024 * 1024,
        "t" | "tb" => 1_000_000_000_000,
        "ti" | "tib" => 1024_u64.pow(4),
        _ => {
            return Err(format!(
                "unknown unit '{unit}' (use B, KB/KiB, MB/MiB, GB/GiB or TB/TiB)"
            ))
        }
    };
    let value = if let Some((whole, frac)) = number.split_once('.') {
        if whole.is_empty() && frac.is_empty() {
            return Err(format!("'{raw}' is not a valid size"));
        }
        if number.matches('.').count() > 1 {
            return Err(format!("'{raw}' is not a valid size"));
        }
        if !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("'{raw}' is not a valid size"));
        }
        let whole_v: f64 = if whole.is_empty() {
            0.0
        } else {
            whole
                .parse::<f64>()
                .map_err(|_| format!("'{raw}' is too large"))?
        };
        let frac_v: f64 = if frac.is_empty() {
            0.0
        } else {
            frac.parse::<f64>()
                .map_err(|_| format!("'{raw}' is too large"))?
        };
        let frac_scaled = frac_v / 10f64.powi(frac.len() as i32);
        let value = (whole_v + frac_scaled) * multiplier as f64;
        if !value.is_finite() || value < 0.0 || value > u64::MAX as f64 {
            return Err(format!("'{raw}' is too large"));
        }
        value.round() as u64
    } else {
        let n: u64 = number
            .parse()
            .map_err(|_| format!("'{raw}' is not a valid size"))?;
        n.checked_mul(multiplier)
            .ok_or_else(|| format!("'{raw}' is too large"))?
    };
    if value == 0 {
        return Err("size must be greater than zero".to_string());
    }
    Ok(value)
}

/// `lanslice (<hostname>)`, without a trailing `.local`.
pub fn default_device_name() -> String {
    let host = hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .map(|h| h.trim().trim_end_matches(".local").to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this device".to_string());
    format!("lanslice ({host})")
}

/// Resolve the device name option, rejecting whitespace-only names.
pub fn resolve_device_name(name: &Option<String>) -> Result<String, String> {
    match name {
        Some(n) => {
            let trimmed = n.trim();
            if trimmed.is_empty() {
                Err("--name cannot be empty".to_string())
            } else if trimmed.chars().any(|c| c.is_control()) {
                Err("--name cannot contain control characters or newlines".to_string())
            } else {
                Ok(trimmed.to_string())
            }
        }
        None => Ok(default_device_name()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_receive_defaults() {
        let cli = Cli::try_parse_from(["lanslice"]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.dir, PathBuf::from("."));
        assert!(!cli.yes);
        assert!(!cli.read_only);
        assert_eq!(cli.port, 0);
        assert!(cli.host.is_none());
        assert!(cli.max_upload.is_none());
    }

    #[test]
    fn parses_receive_options() {
        let cli = Cli::try_parse_from([
            "lanslice",
            "--yes",
            "--read-only",
            "--no-quick-share",
            "--max-upload",
            "1.5GiB",
            "--port",
            "8080",
            "--host",
            "192.168.1.9",
            "--name",
            "Desk",
            "/tmp/share",
        ])
        .unwrap();
        assert!(cli.yes && cli.read_only && cli.no_quick_share);
        assert_eq!(
            cli.max_upload,
            Some((1.5 * 1024.0 * 1024.0 * 1024.0) as u64)
        );
        assert_eq!(cli.port, 8080);
        assert_eq!(cli.host, Some("192.168.1.9".parse().unwrap()));
        assert_eq!(cli.dir, PathBuf::from("/tmp/share"));
        assert_eq!(cli.name.as_deref(), Some("Desk"));
    }

    #[test]
    fn parses_send_with_global_flags() {
        let cli =
            Cli::try_parse_from(["lanslice", "send", "--to", "Pixel", "a.txt", "b.txt"]).unwrap();
        let Some(Command::Send(s)) = cli.command else {
            panic!("expected send")
        };
        assert_eq!(s.to.as_deref(), Some("Pixel"));
        assert_eq!(s.files.len(), 2);
        assert_eq!(s.wait, 45);

        let cli = Cli::try_parse_from(["lanslice", "--name", "Desk", "send", "a.txt"]).unwrap();
        assert_eq!(cli.name.as_deref(), Some("Desk"));
    }

    #[test]
    fn receive_only_flags_are_not_accepted_by_send() {
        assert!(Cli::try_parse_from(["lanslice", "send", "--yes", "a.txt"]).is_err());
        let cli = Cli::try_parse_from(["lanslice", "--yes", "send", "a.txt"]).unwrap();
        assert!(cli.validate().is_err());
        let cli = Cli::try_parse_from(["lanslice", "-p", "8080", "send", "a.txt"]).unwrap();
        assert!(cli.validate().is_err());
        let cli = Cli::try_parse_from(["lanslice", "send", "a.txt"]).unwrap();
        assert!(cli.validate().is_ok());
        let cli = Cli::try_parse_from(["lanslice", "--yes"]).unwrap();
        assert!(cli.validate().is_ok());
    }

    #[test]
    fn size_parser_handles_units_and_decimals() {
        assert_eq!(parse_size("1"), Ok(1));
        assert_eq!(parse_size("512B"), Ok(512));
        assert_eq!(parse_size("500KB"), Ok(500_000));
        assert_eq!(parse_size("500 KiB"), Ok(512_000));
        assert_eq!(parse_size("1.5MB"), Ok(1_500_000));
        assert_eq!(parse_size("4GiB"), Ok(4 * 1024 * 1024 * 1024));
        assert_eq!(parse_size("2g"), Ok(2_000_000_000));
        assert_eq!(parse_size(" 10 MiB "), Ok(10 * 1024 * 1024));
        assert!(parse_size("0").is_err());
        assert!(parse_size("0MB").is_err());
        assert!(parse_size("").is_err());
        assert!(parse_size("abc").is_err());
        assert!(parse_size("10XB").is_err());
        assert!(parse_size("1.2.3MB").is_err());
        assert!(parse_size("999999999999999999999999999TB").is_err());
    }

    #[test]
    fn device_name_rejects_blank_override() {
        assert!(resolve_device_name(&Some("   ".into())).is_err());
        assert!(resolve_device_name(&Some("Desk\nEvil".into())).is_err());
        assert_eq!(
            resolve_device_name(&Some("  Desk  ".into())).unwrap(),
            "Desk"
        );
        assert!(default_device_name().starts_with("lanslice ("));
    }
}
