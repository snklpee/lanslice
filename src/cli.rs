//! Command-line interface.

use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::path::PathBuf;

use clap::{ArgMatches, Args, CommandFactory, FromArgMatches, Parser, Subcommand};

const EXAMPLES: &str = "\
Examples:
  lanslice                         Share the current folder (web QR + Quick Share)
  lanslice ~/Photos                Share a specific folder
  lanslice --read-only --yes       Share read-only and auto-accept Quick Share
  lanslice --port 8080 ~/Public    Use a fixed web port
  lanslice send video.mp4          Send a file to an Android phone via Quick Share
  lanslice control ~/Photos        Drive a share over JSON lines on stdin/stdout

On the phone: scan the QR code with any camera, or open Quick Share and pick this device.";

const ABOUT: &str = "Share a folder with every nearby screen: QR/browser transfers for any device, plus native Android Quick Share.";
const USAGE: &str = "lanslice [OPTIONS] [DIR]\n       lanslice send [OPTIONS] <FILE>...\n       lanslice control [OPTIONS] [DIR]";

/// Parsed command-line arguments.
#[derive(Debug)]
pub struct Cli {
    /// Send files to an Android device using Quick Share, or run the JSON lines control protocol
    pub command: Option<Command>,

    /// Directory to share (default: current directory)
    pub dir: PathBuf,

    /// Quick Share device name shown on nearby phones (default: lanslice (<hostname>))
    pub name: Option<String>,

    /// Do not draw QR codes in the terminal
    pub no_qr: bool,

    /// Print engine debug logs
    pub verbose: bool,

    /// Auto-accept incoming Quick Share transfers (no terminal prompt)
    pub yes: bool,

    /// Do not accept uploads from browsers or Quick Share
    pub read_only: bool,

    /// Expose dotfiles in the browser and Quick Share discovery metadata
    pub include_hidden: bool,

    /// Maximum size per browser upload, e.g. 500MB or 4GiB (default: unlimited)
    pub max_upload: Option<u64>,

    /// Web server port (default: random free port)
    pub port: u16,

    /// IPv4 address to put in the QR link (default: auto-detected LAN address)
    pub host: Option<Ipv4Addr>,

    /// Browser/QR sharing only; do not advertise as a Quick Share device
    pub no_quick_share: bool,

    /// Print only the browser URL and serve (implies --no-qr and --no-quick-share)
    pub url_only: bool,

    /// With `control`: run the Quick Share receiver only, without the HTTPS web server
    pub no_web: bool,
}

/// The derive macro cannot express the `control [DIR]` positional-after-
/// subcommand form with a unit subcommand, so parse the same fields through a
/// private helper and move `control` after its arguments before clap sees them.
#[derive(Debug, Parser)]
#[command(
    name = "lanslice",
    version,
    about = ABOUT,
    after_help = EXAMPLES,
    override_usage = USAGE,
    subcommand_negates_reqs = true,
    disable_help_subcommand = true
)]
struct RawCli {
    /// Send files to an Android device using Quick Share, or run the JSON lines control protocol
    #[command(subcommand)]
    command: Option<Command>,

    /// Directory to share (default: current directory)
    #[arg(value_name = "DIR", default_value = ".")]
    dir: PathBuf,

    /// Quick Share device name shown on nearby phones (default: lanslice (<hostname>))
    #[arg(long, global = true, value_name = "NAME")]
    name: Option<String>,

    /// Do not draw QR codes in the terminal
    #[arg(long, global = true)]
    no_qr: bool,

    /// Print engine debug logs
    #[arg(long, global = true)]
    verbose: bool,

    /// Auto-accept incoming Quick Share transfers (no terminal prompt)
    #[arg(short = 'y', long)]
    yes: bool,

    /// Do not accept uploads from browsers or Quick Share
    #[arg(long)]
    read_only: bool,

    /// Expose dotfiles in the browser and Quick Share discovery metadata
    #[arg(long)]
    include_hidden: bool,

    /// Maximum size per browser upload, e.g. 500MB or 4GiB (default: unlimited)
    #[arg(long, value_name = "SIZE", value_parser = parse_size)]
    max_upload: Option<u64>,

    /// Web server port (default: random free port)
    #[arg(short = 'p', long, value_name = "PORT", default_value_t = 0)]
    port: u16,

    /// IPv4 address to put in the QR link (default: auto-detected LAN address)
    #[arg(long, value_name = "IP")]
    host: Option<Ipv4Addr>,

    /// Browser/QR sharing only; do not advertise as a Quick Share device
    #[arg(long)]
    no_quick_share: bool,

    /// Print only the browser URL and serve (implies --no-qr and --no-quick-share)
    #[arg(long)]
    url_only: bool,

    /// With `control`: run the Quick Share receiver only, without the HTTPS web server
    #[arg(long, visible_aliases = ["receiver-only", "receive-only"])]
    no_web: bool,
}

impl From<RawCli> for Cli {
    fn from(raw: RawCli) -> Self {
        Self {
            command: raw.command,
            dir: raw.dir,
            name: raw.name,
            no_qr: raw.no_qr,
            verbose: raw.verbose,
            yes: raw.yes,
            read_only: raw.read_only,
            include_hidden: raw.include_hidden,
            max_upload: raw.max_upload,
            port: raw.port,
            host: raw.host,
            no_quick_share: raw.no_quick_share,
            url_only: raw.url_only,
            no_web: raw.no_web,
        }
    }
}

impl CommandFactory for Cli {
    fn command() -> clap::Command {
        <RawCli as CommandFactory>::command()
    }

    fn command_for_update() -> clap::Command {
        <RawCli as CommandFactory>::command_for_update()
    }
}

impl FromArgMatches for Cli {
    fn from_arg_matches(matches: &ArgMatches) -> Result<Self, clap::Error> {
        RawCli::from_arg_matches(matches).map(Cli::from)
    }

    fn update_from_arg_matches(&mut self, matches: &ArgMatches) -> Result<(), clap::Error> {
        *self = RawCli::from_arg_matches(matches)?.into();
        Ok(())
    }
}

impl Parser for Cli {
    fn parse() -> Self {
        let args = preprocess_control_args(std::env::args_os());
        match <RawCli as Parser>::try_parse_from(args) {
            Ok(raw) => raw.into(),
            Err(err) => err.exit(),
        }
    }

    fn try_parse() -> Result<Self, clap::Error> {
        let args = preprocess_control_args(std::env::args_os());
        <RawCli as Parser>::try_parse_from(args).map(Cli::from)
    }

    fn parse_from<I, T>(itr: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        let args = preprocess_control_args(itr);
        match <RawCli as Parser>::try_parse_from(args) {
            Ok(raw) => raw.into(),
            Err(err) => err.exit(),
        }
    }

    fn try_parse_from<I, T>(itr: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        let args = preprocess_control_args(itr);
        <RawCli as Parser>::try_parse_from(args).map(Cli::from)
    }
}

fn option_takes_value(arg: &str) -> bool {
    matches!(arg, "--name" | "--max-upload" | "--port" | "-p" | "--host")
}

/// Find a `--` separator in the arguments after `control`, ignoring tokens
/// consumed as option values, and report whether a positional DIR appeared
/// before it.
fn scan_control_suffix(suffix: &[OsString]) -> (Option<usize>, bool) {
    let mut j = 0;
    let mut has_positional = false;
    while j < suffix.len() {
        let Some(token) = suffix[j].to_str() else {
            has_positional = true;
            j += 1;
            continue;
        };
        if token == "--" {
            return (Some(j), has_positional);
        }
        if token.starts_with('-') && token != "-" {
            if option_takes_value(token) {
                j += 2;
            } else {
                j += 1;
            }
            continue;
        }
        has_positional = true;
        j += 1;
    }
    (None, has_positional)
}

/// Rewrite `lanslice control [OPTIONS] [DIR]` into the equivalent root
/// invocation `lanslice [OPTIONS] [DIR] control` so the shared positional DIR
/// and root options work before or after the subcommand.
fn preprocess_control_args<I, T>(itr: I) -> Vec<OsString>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let mut args: Vec<OsString> = itr.into_iter().map(Into::into).collect();
    let mut i = 1;
    let mut saw_root_dir = false;
    while i < args.len() {
        let Some(arg) = args[i].to_str() else {
            break;
        };
        if arg == "--" {
            break;
        }
        if arg.starts_with('-') && arg != "-" {
            // Root options that take a separate value consume the next token.
            if option_takes_value(arg) {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if arg == "control" {
            let control = args.remove(i);
            let (dashdash, has_positional) = scan_control_suffix(&args[i..]);
            if let Some(dd) = dashdash {
                let trailing_len = args.len() - (i + dd + 1);
                if trailing_len <= 1 && !has_positional && !(saw_root_dir && trailing_len > 0) {
                    let dir = if trailing_len == 1 {
                        Some(args[i + dd + 1].clone())
                    } else {
                        None
                    };
                    args.truncate(i + dd);
                    if let Some(dir) = dir {
                        let dir = if dir.to_str().is_some_and(|s| s.starts_with('-')) {
                            let mut prefixed = OsString::from("./");
                            prefixed.push(dir);
                            prefixed
                        } else {
                            dir
                        };
                        args.push(dir);
                    }
                    args.push(control);
                    break;
                }
                // Invalid combination (for example two positionals after --):
                // restore the original order so clap reports the error.
                args.insert(i, control);
                break;
            }
            args.push(control);
            break;
        }
        if arg == "send" || saw_root_dir {
            break;
        }
        // The root DIR may appear before the subcommand too.
        saw_root_dir = true;
        i += 1;
    }
    args
}

impl Cli {
    /// Reject options that do not make sense with the chosen command.
    pub fn validate(&self) -> Result<(), String> {
        if self.no_web && !matches!(self.command, Some(Command::Control)) {
            return Err("--no-web/--receiver-only can only be used with 'control'".to_string());
        }
        match self.command {
            Some(Command::Send(_)) => {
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
            Some(Command::Control) => {
                if self.yes {
                    return Err(
                        "--yes is not supported with 'control'; approve incoming transfers explicitly by id"
                            .to_string(),
                    );
                }
                if self.url_only {
                    return Err(
                        "--url-only cannot be used with 'control'; use the status or qr command"
                            .to_string(),
                    );
                }
                if self.no_web {
                    if self.no_quick_share {
                        return Err("--no-web cannot be combined with --no-quick-share".to_string());
                    }
                    if self.read_only {
                        return Err("--no-web cannot be combined with --read-only".to_string());
                    }
                    if self.port != 0 {
                        return Err("--port cannot be used with --no-web".to_string());
                    }
                    if self.host.is_some() {
                        return Err("--host cannot be used with --no-web".to_string());
                    }
                    if self.max_upload.is_some() {
                        return Err("--max-upload cannot be used with --no-web".to_string());
                    }
                }
                Ok(())
            }
            None => Ok(()),
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Send files to an Android device using its built-in Quick Share
    Send(SendArgs),
    /// Drive a share session with JSON lines on stdin/stdout (see docs/CLI.md)
    Control,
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
    fn parses_control_with_dir_and_receiver_only_aliases() {
        let cli = Cli::try_parse_from(["lanslice", "control", "/tmp/share"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Control)));
        assert_eq!(cli.dir, PathBuf::from("/tmp/share"));
        assert!(!cli.no_web);
        assert!(cli.validate().is_ok());

        let cli = Cli::try_parse_from([
            "lanslice",
            "control",
            "--no-web",
            "--name",
            "Desk",
            "/tmp/share",
        ])
        .unwrap();
        assert!(matches!(cli.command, Some(Command::Control)));
        assert!(cli.no_web);
        assert_eq!(cli.name.as_deref(), Some("Desk"));
        assert_eq!(cli.dir, PathBuf::from("/tmp/share"));
        assert!(cli.validate().is_ok());

        let cli =
            Cli::try_parse_from(["lanslice", "/tmp/share", "control", "--receiver-only"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Control)));
        assert!(cli.no_web);
        assert_eq!(cli.dir, PathBuf::from("/tmp/share"));
        assert!(cli.validate().is_ok());

        let cli = Cli::try_parse_from(["lanslice", "control", "--receive-only"]).unwrap();
        assert!(cli.no_web);
        assert_eq!(cli.dir, PathBuf::from("."));
    }

    #[test]
    fn parses_control_with_double_dash_before_dir() {
        let cli = Cli::try_parse_from(["lanslice", "control", "--", "/tmp/share"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Control)));
        assert_eq!(cli.dir, PathBuf::from("/tmp/share"));
        assert!(cli.validate().is_ok());

        let cli =
            Cli::try_parse_from(["lanslice", "control", "--name", "Desk", "--", "/tmp/share"])
                .unwrap();
        assert!(matches!(cli.command, Some(Command::Control)));
        assert_eq!(cli.name.as_deref(), Some("Desk"));
        assert_eq!(cli.dir, PathBuf::from("/tmp/share"));
        assert!(cli.validate().is_ok());

        let cli = Cli::try_parse_from(["lanslice", "control", "--"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Control)));
        assert_eq!(cli.dir, PathBuf::from("."));

        let cli = Cli::try_parse_from(["lanslice", "control", "--", "-weird"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Control)));
        assert_eq!(cli.dir, PathBuf::from("./-weird"));

        assert!(Cli::try_parse_from(["lanslice", "control", "--", "/tmp/a", "/tmp/b"]).is_err());
    }

    #[test]
    fn control_rejects_incompatible_flags() {
        let cli = Cli::try_parse_from(["lanslice", "control", "--yes", "/tmp"]).unwrap();
        let err = cli.validate().unwrap_err();
        assert!(err.contains("explicitly by id"), "{err}");

        let cli = Cli::try_parse_from(["lanslice", "control", "--url-only", "/tmp"]).unwrap();
        assert!(cli.validate().is_err());

        let cli = Cli::try_parse_from(["lanslice", "--no-web", "/tmp"]).unwrap();
        assert!(cli.validate().is_err());

        let cli = Cli::try_parse_from([
            "lanslice",
            "control",
            "--no-web",
            "--no-quick-share",
            "/tmp",
        ])
        .unwrap();
        assert!(cli.validate().is_err());

        let cli = Cli::try_parse_from(["lanslice", "control", "--no-web", "--read-only"]).unwrap();
        assert!(cli.validate().is_err());

        let cli =
            Cli::try_parse_from(["lanslice", "control", "--no-web", "--port", "8080"]).unwrap();
        assert!(cli.validate().is_err());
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
