//! Integration tests for `lanslice control` JSON lines stdin/stdout protocol.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};
use tempfile::TempDir;

struct ControlProc {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl ControlProc {
    fn spawn(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lanslice"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn lanslice control");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout piped");
        let stderr = child.stderr.take().expect("stderr piped");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        // Drain stderr so verbose/debug or error output can never block a pipe.
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for _ in reader.lines() {}
        });
        Self {
            child,
            stdin,
            lines: rx,
        }
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin still open");
        stdin.write_all(line.as_bytes()).expect("write stdin");
        stdin.write_all(b"\n").expect("write newline");
        stdin.flush().expect("flush stdin");
    }

    fn send(&mut self, value: Value) {
        self.send_raw(&value.to_string());
    }

    fn recv_json(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|err| panic!("timed out waiting for control stdout: {err:?}"));
        serde_json::from_str(&line)
            .unwrap_or_else(|err| panic!("stdout line was not JSON ({err}): {line:?}"))
    }

    fn request(&mut self, id: &str, cmd: &str, extra: Value) -> (Value, Vec<Value>) {
        let mut req = json!({ "id": id, "cmd": cmd });
        if let Value::Object(extra) = extra {
            let map = req.as_object_mut().expect("request object");
            for (key, value) in extra {
                map.insert(key, value);
            }
        }
        self.send(req);
        let mut events = Vec::new();
        loop {
            let line = self.recv_json();
            match line["type"].as_str() {
                Some("event") => events.push(line),
                Some("response") if line["id"] == id => return (line, events),
                other => panic!("unexpected control line ({other:?}): {line}"),
            }
        }
    }

    fn recv_response(&mut self) -> Value {
        loop {
            let line = self.recv_json();
            if line["type"] == "response" {
                return line;
            }
        }
    }

    fn wait_exit(&mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self.child.try_wait().expect("poll child") {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "control process did not exit within 15s"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn shutdown(mut self) {
        let (response, _) = self.request("shutdown", "shutdown", json!({}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["result"]["stopping"], true);
        let status = self.wait_exit();
        assert!(status.success(), "control process exited with {status}");
    }
}

impl Drop for ControlProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn temp_shared_dir() -> (TempDir, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical tempdir");
    std::fs::write(root.join("hello.txt"), b"hello").unwrap();
    let root_str = root.to_string_lossy().into_owned();
    (dir, root_str)
}

#[test]
fn control_web_session_protocol_commands_and_errors() {
    let (_dir, root) = temp_shared_dir();
    let expected_folder = std::path::Path::new(&root)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut proc = ControlProc::spawn(&[
        "control",
        "--no-quick-share",
        "--no-qr",
        "--name",
        "Desk",
        &root,
    ]);

    // First line is always the ready event with the full status shape.
    let ready = proc.recv_json();
    assert_eq!(ready["type"], "event", "{ready}");
    assert_eq!(ready["event"], "ready", "{ready}");
    let data = &ready["data"];
    assert_eq!(data["protocol"], 1);
    assert_eq!(data["ready"], true);
    assert_eq!(data["webEnabled"], true);
    assert_eq!(data["receiverOnly"], false);
    assert_eq!(data["running"], true);
    assert_eq!(data["deviceName"], "Desk");
    assert_eq!(data["root"], root);
    assert_eq!(data["folderName"], expected_folder);
    assert_eq!(data["readOnly"], false);
    assert_eq!(data["includeHidden"], false);
    let url = data["url"].as_str().expect("share URL");
    assert!(url.starts_with("https://"), "{url}");
    assert_eq!(data["quickReady"], false);
    assert_eq!(data["quickAvailable"], false);
    assert_eq!(data["quick"], Value::Null);
    assert_eq!(data["incoming"], json!([]));
    let fingerprint = data["fingerprint"].as_str().expect("fingerprint");
    assert_eq!(fingerprint.len(), 64);
    assert!(
        fingerprint.chars().all(|c| c.is_ascii_hexdigit()),
        "{fingerprint}"
    );
    assert!(data["qrSvg"].as_str().unwrap().contains("<svg"));
    assert!(data["certDer"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(data["port"].as_u64().is_some_and(|p| p > 0));

    // help works for humans and agents.
    let (help, _) = proc.request("h", "help", json!({}));
    assert_eq!(help["ok"], true, "{help}");
    assert_eq!(help["result"]["protocol"], 1);
    assert!(help["result"]["text"]
        .as_str()
        .unwrap()
        .contains("approve/reject"));
    let commands = help["result"]["commands"].as_array().unwrap();
    let names: Vec<&str> = commands
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    for expected in [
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
        assert!(
            names.contains(&expected),
            "help missing {expected}: {names:?}"
        );
    }
    let (focused, _) = proc.request("h2", "help", json!({"topic": "send"}));
    assert_eq!(focused["result"]["commands"].as_array().unwrap().len(), 1);
    assert_eq!(focused["result"]["commands"][0]["name"], "send");

    // status mirrors the ready info and works via the nested params form.
    let (status, _) = proc.request("s1", "status", json!({"params": {}}));
    assert_eq!(status["ok"], true, "{status}");
    assert_eq!(status["result"]["url"], url);
    assert_eq!(status["result"]["fingerprint"], fingerprint);
    assert_eq!(status["result"]["quick"], Value::Null);

    // qr (default share scope) returns URL, SVG and fingerprint.
    let (qr, _) = proc.request("q1", "qr", json!({}));
    assert_eq!(qr["ok"], true, "{qr}");
    assert_eq!(qr["result"]["scope"], "share");
    assert_eq!(qr["result"]["url"], url);
    assert!(qr["result"]["svg"].as_str().unwrap().contains("<svg"));
    assert_eq!(qr["result"]["fingerprint"], fingerprint);

    // fingerprint returns hex SHA-256 and base64 DER certificate.
    let (fp, _) = proc.request("f1", "fingerprint", json!({}));
    assert_eq!(fp["ok"], true, "{fp}");
    assert_eq!(fp["result"]["algorithm"], "sha256");
    assert_eq!(fp["result"]["fingerprint"], fingerprint);
    let cert_b64 = fp["result"]["certDer"].as_str().expect("certDer");
    let cert = STANDARD.decode(cert_b64).expect("valid base64 DER");
    assert!(!cert.is_empty());
    assert_eq!(
        cert[0], 0x30,
        "DER certificate should start with a SEQUENCE"
    );

    // stats and progress start empty and have the StatsSnapshot shape.
    let (stats, _) = proc.request("st1", "stats", json!({}));
    assert_eq!(stats["ok"], true, "{stats}");
    assert_eq!(stats["result"]["totalFiles"], 0);
    assert_eq!(stats["result"]["totalBytes"], 0);
    assert_eq!(stats["result"]["active"], json!([]));
    assert_eq!(stats["result"]["directions"].as_array().unwrap().len(), 4);
    assert_eq!(stats["result"]["series"].as_array().unwrap().len(), 60);

    let (progress, _) = proc.request("p1", "progress", json!({}));
    assert_eq!(progress["ok"], true, "{progress}");
    assert_eq!(progress["result"]["quick"], Value::Null);
    assert_eq!(progress["result"]["stats"]["totalBytes"], 0);

    // Quick Share commands report a clean error without an engine.
    for (id, cmd, extra) in [
        ("qk", "quick", json!({})),
        ("d1", "discover", json!({})),
        ("d2", "discover-qr", json!({})),
        ("sd", "stop-discovery", json!({})),
        (
            "se",
            "send",
            json!({"deviceId": "dev", "paths": [format!("{root}/hello.txt")]}),
        ),
        ("ca", "cancel", json!({})),
        ("ap", "approve", json!({"requestId": "req-1"})),
        ("rj", "reject", json!({"requestId": "req-1"})),
        ("pq", "qr", json!({"scope": "quick"})),
    ] {
        let (response, _) = proc.request(id, cmd, extra);
        assert_eq!(response["ok"], false, "{cmd}: {response}");
        assert_eq!(
            response["error"]["code"], "quick_unavailable",
            "{cmd}: {response}"
        );
    }

    // Approval requires an explicit requestId; the correlation id is never
    // used as the incoming request id.
    proc.send(json!({"cmd": "approve"}));
    let approve_missing = proc.recv_response();
    assert_eq!(approve_missing["id"], Value::Null);
    assert_eq!(approve_missing["ok"], false);
    assert_eq!(approve_missing["error"]["code"], "invalid_request");

    proc.send(json!({"id": "corr-approve", "cmd": "approve"}));
    let approve_corr = proc.recv_response();
    assert_eq!(approve_corr["id"], "corr-approve");
    assert_eq!(approve_corr["ok"], false);
    assert_eq!(approve_corr["error"]["code"], "invalid_request");

    proc.send(json!({"id": "corr-reject", "cmd": "reject"}));
    let reject_corr = proc.recv_response();
    assert_eq!(reject_corr["id"], "corr-reject");
    assert_eq!(reject_corr["ok"], false);
    assert_eq!(reject_corr["error"]["code"], "invalid_request");

    // Missing fields, unknown commands and malformed JSON return errors and
    // keep the session alive.
    let (missing_cmd, _) = proc.request("m1", "status", json!({}));
    assert_eq!(missing_cmd["ok"], true);
    proc.send(json!({"id": "m2"}));
    let no_cmd = proc.recv_response();
    assert_eq!(no_cmd["id"], "m2");
    assert_eq!(no_cmd["ok"], false);
    assert_eq!(no_cmd["error"]["code"], "invalid_request");

    let (unknown, _) = proc.request("u1", "does-not-exist", json!({}));
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["error"]["code"], "unknown_command");

    proc.send_raw("{not valid json");
    let parse_err = proc.recv_response();
    assert_eq!(parse_err["id"], Value::Null);
    assert_eq!(parse_err["ok"], false);
    assert_eq!(parse_err["error"]["code"], "parse_error");

    proc.send(json!([1, 2, 3]));
    let not_object = proc.recv_response();
    assert_eq!(not_object["ok"], false);
    assert_eq!(not_object["error"]["code"], "parse_error");

    // Empty lines are ignored; the session still responds afterward.
    proc.send_raw("");
    let (still_alive, _) = proc.request("ok", "status", json!({}));
    assert_eq!(still_alive["ok"], true);

    // stats reset is accepted and keeps working.
    let (reset, _) = proc.request("st2", "stats", json!({"reset": true}));
    assert_eq!(reset["ok"], true, "{reset}");
    assert_eq!(reset["result"]["totalBytes"], 0);

    proc.shutdown();
}

#[test]
fn control_stdin_eof_stops_cleanly() {
    let (_dir, root) = temp_shared_dir();
    let mut proc = ControlProc::spawn(&["control", "--no-quick-share", &root]);
    let ready = proc.recv_json();
    assert_eq!(ready["event"], "ready");
    proc.stdin.take();
    let status = proc.wait_exit();
    assert!(status.success(), "control exited with {status}");
}

#[test]
fn control_accepts_double_dash_before_dir() {
    let (_dir, root) = temp_shared_dir();
    let mut proc = ControlProc::spawn(&["control", "--no-quick-share", "--", &root]);
    let ready = proc.recv_json();
    assert_eq!(ready["type"], "event", "{ready}");
    assert_eq!(ready["event"], "ready", "{ready}");
    assert_eq!(ready["data"]["root"], root);
    proc.shutdown();
}

#[test]
fn control_flushes_final_state_before_shutdown_response() {
    let (_dir, root) = temp_shared_dir();
    let mut proc = ControlProc::spawn(&["control", "--no-quick-share", "--no-qr", &root]);
    let ready = proc.recv_json();
    assert_eq!(ready["event"], "ready", "{ready}");
    let (response, events) = proc.request("sd", "shutdown", json!({}));
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["result"]["stopping"], true);
    assert!(
        events.iter().any(|event| event["event"] == "stats"),
        "expected final stats event before shutdown response: {events:?}"
    );
    let status = proc.wait_exit();
    assert!(status.success(), "control exited with {status}");
}

#[test]
fn control_startup_error_is_reported_as_json_and_nonzero_exit() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().canonicalize().unwrap().join("missing");
    let output = Command::new(env!("CARGO_BIN_EXE_lanslice"))
        .args(["control", "--no-quick-share", missing.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .expect("run control");
    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .next()
        .unwrap_or_else(|| panic!("expected JSON error on stdout, got {stdout:?}"));
    let value: Value = serde_json::from_str(line).expect("startup error should be JSON");
    assert_eq!(value["type"], "response");
    assert_eq!(value["id"], Value::Null);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "start_failed");
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Directory not found"),
        "{value}"
    );
}

#[test]
fn control_receiver_only_validates_before_starting_quick_share() {
    let (_dir, root) = temp_shared_dir();
    let mut proc = ControlProc::spawn(&["control", "--no-web", "--name", "Bad\nName", &root]);
    let line = proc.recv_json();
    assert_eq!(line["type"], "response");
    assert_eq!(line["ok"], false);
    assert_eq!(line["error"]["code"], "start_failed");
    assert!(
        line["error"]["message"]
            .as_str()
            .unwrap()
            .contains("control characters"),
        "{line}"
    );
    let status = proc.wait_exit();
    assert!(!status.success());
}

#[test]
fn control_cli_accepts_dir_before_or_after_subcommand_and_receiver_only_alias() {
    use clap::Parser;
    use lanslice::cli::{Cli, Command};

    let cli = Cli::try_parse_from(["lanslice", "control", "/tmp/share"]).unwrap();
    assert!(matches!(cli.command, Some(Command::Control)));
    assert_eq!(cli.dir, std::path::PathBuf::from("/tmp/share"));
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
    assert_eq!(cli.dir, std::path::PathBuf::from("/tmp/share"));
    assert!(cli.validate().is_ok());

    let cli =
        Cli::try_parse_from(["lanslice", "/tmp/share", "control", "--receiver-only"]).unwrap();
    assert!(matches!(cli.command, Some(Command::Control)));
    assert!(cli.no_web);
    assert_eq!(cli.dir, std::path::PathBuf::from("/tmp/share"));
    assert!(cli.validate().is_ok());

    let cli = Cli::try_parse_from(["lanslice", "control", "--", "/tmp/share"]).unwrap();
    assert!(matches!(cli.command, Some(Command::Control)));
    assert_eq!(cli.dir, std::path::PathBuf::from("/tmp/share"));
    assert!(cli.validate().is_ok());

    let cli =
        Cli::try_parse_from(["lanslice", "control", "--name", "Desk", "--", "/tmp/share"]).unwrap();
    assert!(matches!(cli.command, Some(Command::Control)));
    assert_eq!(cli.name.as_deref(), Some("Desk"));
    assert_eq!(cli.dir, std::path::PathBuf::from("/tmp/share"));
    assert!(cli.validate().is_ok());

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

    let cli = Cli::try_parse_from(["lanslice", "control", "--no-web", "--port", "8080"]).unwrap();
    assert!(cli.validate().is_err());
}
