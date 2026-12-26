//! Integration tests for the headless share session used by the desktop GUI.
//!
//! These exercise the real HTTP server bound to an ephemeral port and talk to
//! it with hand-written HTTP/1.1 requests over a loopback socket.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use lanslice::session::{list_folder, start_share, ShareHandle, ShareInfo, ShareSettings};
use lanslice::stats::TransferKind;
use std::sync::Arc;

use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::rustls::pki_types::{CertificateDer, IpAddr as TlsIpAddr, ServerName};
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("shared");
        std::fs::create_dir_all(root.join("subdir")).unwrap();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::write(root.join("subdir/nested.txt"), b"nested").unwrap();
        std::fs::write(root.join(".hidden"), b"secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("a.txt"), root.join("link.txt")).unwrap();
        Self { _dir: dir, root }
    }

    fn settings(&self) -> ShareSettings {
        ShareSettings {
            dir: self.root.clone(),
            device_name: None,
            read_only: false,
            include_hidden: false,
            max_upload: None,
            port: 0,
            host: None,
            quick_share: false,
            trusted_networks: Vec::new(),
        }
    }
}

async fn start_ok(settings: ShareSettings) -> ShareHandle {
    start_share(settings).await.expect("share should start")
}

struct HttpReply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpReply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("body should be JSON ({e}): {:?}", self.text()))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
        let line = String::from_utf8_lossy(&data[..pos]);
        let size_hex = line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_hex, 16) else {
            break;
        };
        data = &data[pos + 2..];
        if size == 0 || data.len() < size {
            break;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    out
}

fn parse_reply(raw: &[u8]) -> HttpReply {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response should contain a header terminator");
    let head = std::str::from_utf8(&raw[..split]).expect("headers should be UTF-8");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("numeric status code");
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| {
            line.split_once(':')
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        })
        .collect();
    let mut body = raw[split + 4..].to_vec();
    if headers
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"))
    {
        body = decode_chunked(&body);
    }
    HttpReply {
        status,
        headers,
        body,
    }
}

#[allow(deprecated)] // ring provider is the pinned crypto backend for this crate
fn tls_client_config(cert_der: &[u8]) -> ClientConfig {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(cert_der.to_vec()))
        .expect("session certificate should be valid DER");
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth()
}

async fn tls_connect(cert_der: &[u8], port: u16) -> tokio_rustls::client::TlsStream<TcpStream> {
    let config = tls_client_config(cert_der);
    let connector = TlsConnector::from(Arc::new(config));
    let tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("connect to share server");
    let server_name = ServerName::IpAddress(TlsIpAddr::from(Ipv4Addr::LOCALHOST));
    connector
        .connect(server_name, tcp)
        .await
        .expect("TLS handshake with session certificate")
}

async fn http_request(
    cert_der: &[u8],
    port: u16,
    method: &str,
    target: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> HttpReply {
    tokio::time::timeout(Duration::from_secs(5), async move {
        let mut stream = tls_connect(cert_der, port).await;
        let mut req = format!(
            "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n"
        );
        for (k, v) in extra_headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if !body.is_empty() || method != "GET" {
            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        if !body.is_empty() {
            stream.write_all(body).await.unwrap();
        }
        // The server may close with an RST after an early error response (for
        // example a rejected upload whose body was never read), so treat a
        // reset once we already have response bytes as end-of-stream.
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match stream.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset && !raw.is_empty() => {
                    break;
                }
                Err(e) => panic!("could not read HTTP response: {e}"),
            }
        }
        parse_reply(&raw)
    })
    .await
    .expect("HTTP request timed out")
}

async fn http_get(cert_der: &[u8], port: u16, target: &str) -> HttpReply {
    http_request(cert_der, port, "GET", target, &[], &[]).await
}

async fn http_put(cert_der: &[u8], port: u16, target: &str, body: &[u8]) -> HttpReply {
    http_request(
        cert_der,
        port,
        "PUT",
        target,
        &[("content-type", "application/octet-stream")],
        body,
    )
    .await
}

/// Parse the advertised URL and verify it is built from the session's facts.
fn parse_share_url(info: &ShareInfo) -> (Ipv4Addr, u16, String) {
    let rest = info
        .url
        .strip_prefix("https://")
        .expect("url should use https");
    let (authority, path) = rest.split_once('/').expect("url should have a path");
    let (host, port) = authority.split_once(':').expect("url should have a port");
    let host: Ipv4Addr = host.parse().expect("url host should be an IPv4 address");
    let port: u16 = port.parse().expect("url port should be numeric");
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    assert_eq!(segments.len(), 2, "path was {path}");
    assert_eq!(segments[0], "s");
    let token = segments[1].to_string();
    assert_eq!(info.url, format!("https://{host}:{port}/s/{token}/"));
    (host, port, token)
}

fn assert_valid_token(token: &str) {
    assert_eq!(token.len(), 22, "token was {token:?}");
    assert!(
        token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "token was {token:?}"
    );
}

#[tokio::test]
async fn start_share_returns_complete_info_with_valid_qr() {
    let fx = Fixture::new();
    let handle = start_ok(fx.settings()).await;
    let info = handle.info();

    assert_eq!(info.root, fx.root.canonicalize().unwrap());
    assert_eq!(info.folder_name, "shared");
    assert_ne!(info.port, 0);
    assert_valid_token(&info.token);
    assert!(info.url.contains(&format!("/s/{}/", info.token)));
    let (host, port, url_token) = parse_share_url(info);
    assert_eq!(host, info.ip);
    assert_eq!(port, info.port);
    assert_eq!(url_token, info.token);
    assert!(
        info.device_name.starts_with("lanslice ("),
        "{}",
        info.device_name
    );
    assert!(!info.read_only);
    assert!(!info.include_hidden);
    assert_eq!(info.max_upload, None);
    assert!(!info.quick_ready);
    assert_eq!(info.quick_warning, None);
    assert!(handle.quick().is_none());

    // Ephemeral certificate and fingerprint are exposed for trusted tests.
    assert!(!info.cert_der.is_empty());
    assert_eq!(info.fingerprint.len(), 64);
    assert!(info
        .fingerprint
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest as _;
    hasher.update(&info.cert_der);
    let expected: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(info.fingerprint, expected);

    assert!(
        info.qr_svg.starts_with("<?xml"),
        "qr was {}",
        &info.qr_svg[..info.qr_svg.len().min(80)]
    );
    assert!(
        info.qr_svg.contains("<svg"),
        "qr should contain an svg element"
    );
    assert!(info.qr_svg.len() > 200);

    handle.stop().await;
}

#[tokio::test]
async fn advertised_url_serves_info_list_download_and_upload() {
    let fx = Fixture::new();
    let handle = start_ok(fx.settings()).await;
    let info = handle.info().clone();
    let (_, port, token) = parse_share_url(&info);
    assert_eq!(port, info.port);
    assert_eq!(token, info.token);

    // API info.
    let r = http_get(&info.cert_der, port, &format!("/s/{token}/api/info")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type"), Some("application/json"));
    let j = r.json();
    assert_eq!(j["folder"], "shared");
    assert_eq!(j["readOnly"], false);
    assert_eq!(j["quickShare"], false);
    assert_eq!(j["includeHidden"], false);
    assert!(j["maxUpload"].is_null());
    assert_eq!(j["deviceName"], info.device_name.as_str());
    assert_eq!(j["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(j["platform"], std::env::consts::OS);

    // API list: dirs before files, dotfiles and symlinks hidden.
    let r = http_get(&info.cert_der, port, &format!("/s/{token}/api/list")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(j["path"], "");
    assert_eq!(j["folder"], "shared");
    let names: Vec<&str> = j["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["subdir", "a.txt"]);
    assert_eq!(j["entries"][0]["kind"], "dir");
    assert_eq!(j["entries"][1]["kind"], "file");
    assert_eq!(j["entries"][1]["size"], 5);
    assert_eq!(j["dirCount"], 1);
    assert_eq!(j["fileCount"], 1);
    assert_eq!(j["totalSize"], 5);

    // Root UI page is served too.
    let r = http_get(&info.cert_der, port, &format!("/s/{token}/")).await;
    assert_eq!(r.status, 200);
    assert!(r.header("content-type").unwrap().starts_with("text/html"));

    // Wrong token returns a bare 404.
    let r = http_get(&info.cert_der, port, "/s/wrong-token/api/info").await;
    assert_eq!(r.status, 404);
    assert!(r.body.is_empty());
    let r = http_get(&info.cert_der, port, &format!("/s/{token}x/api/list")).await;
    assert_eq!(r.status, 404);

    // Upload raw bytes over HTTP and verify they land on disk.
    let payload = b"uploaded over raw HTTP\n\x00\x01\xff".to_vec();
    let r = http_put(
        &info.cert_der,
        port,
        &format!("/s/{token}/api/upload?path=up.bin"),
        &payload,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.text());
    let j = r.json();
    assert_eq!(j["path"], "up.bin");
    assert_eq!(j["name"], "up.bin");
    assert_eq!(j["size"], payload.len());
    assert_eq!(j["renamed"], false);
    assert_eq!(std::fs::read(fx.root.join("up.bin")).unwrap(), payload);

    // And download it back through the API.
    let r = http_get(
        &info.cert_der,
        port,
        &format!("/s/{token}/api/download?path=up.bin"),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body, payload);

    handle.stop().await;
}

#[tokio::test]
async fn read_only_share_rejects_uploads_and_never_starts_quick_share() {
    let fx = Fixture::new();
    let mut s = fx.settings();
    s.read_only = true;
    s.device_name = Some("  Desk  ".into());
    let handle = start_ok(s).await;
    let info = handle.info().clone();
    assert!(info.read_only);
    assert_eq!(info.device_name, "Desk");
    assert!(!info.quick_ready);
    let (_, port, token) = parse_share_url(&info);

    let r = http_get(&info.cert_der, port, &format!("/s/{token}/api/info")).await;
    assert_eq!(r.status, 200);
    let j = r.json();
    assert_eq!(j["readOnly"], true);
    assert_eq!(j["quickShare"], false);
    assert_eq!(j["deviceName"], "Desk");

    let r = http_put(
        &info.cert_der,
        port,
        &format!("/s/{token}/api/upload?path=nope.txt"),
        b"x",
    )
    .await;
    assert_eq!(r.status, 403);
    assert!(r.json()["error"].as_str().unwrap().contains("read-only"));
    assert!(!fx.root.join("nope.txt").exists());

    handle.stop().await;

    // Asking for Quick Share in read-only mode is ignored, not an error and
    // not a warning; the engine must stay off.
    let mut s = fx.settings();
    s.read_only = true;
    s.quick_share = true;
    let handle = start_ok(s).await;
    let info = handle.info();
    assert!(!info.quick_ready);
    assert_eq!(info.quick_warning, None);
    assert!(handle.quick().is_none());

    let (_, port, token) = parse_share_url(info);
    let r = http_get(&info.cert_der, port, &format!("/s/{token}/api/info")).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["readOnly"], true);
    assert_eq!(r.json()["quickShare"], false);
    let r = http_get(&info.cert_der, port, &format!("/s/{token}/api/quick/state")).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["available"], false);
    handle.stop().await;
}

#[tokio::test]
async fn plaintext_requests_are_rejected_while_tls_still_serves() {
    let fx = Fixture::new();
    let handle = start_ok(fx.settings()).await;
    let info = handle.info().clone();
    let (_, port, token) = parse_share_url(&info);

    let raw = tokio::time::timeout(Duration::from_secs(2), async {
        let mut tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("connect to plaintext attempt");
        let req = format!(
            "GET /s/{token}/api/info HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        let _ = tcp.write_all(req.as_bytes()).await;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            match tcp.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(_) => break,
            }
        }
        buf
    })
    .await
    .expect("plaintext attempt should be closed promptly");
    assert!(
        !raw.windows(5).any(|w| w == b"HTTP/"),
        "plaintext client must not receive an HTTP response: {:?}",
        String::from_utf8_lossy(&raw)
    );

    // The TLS listener is unaffected.
    let r = http_get(&info.cert_der, port, &format!("/s/{token}/api/info")).await;
    assert_eq!(r.status, 200);
    handle.stop().await;
}

#[tokio::test]
async fn certificate_covers_advertised_ip_and_localhost() {
    let fx = Fixture::new();
    let handle = start_ok(fx.settings()).await;
    let info = handle.info().clone();
    let (_, port, token) = parse_share_url(&info);
    let config = tls_client_config(&info.cert_der);
    let connector = TlsConnector::from(Arc::new(config));
    let names = [
        ServerName::try_from("localhost").unwrap(),
        ServerName::IpAddress(TlsIpAddr::from(info.ip)),
    ];
    for name in names {
        // Connect on loopback, but verify the certificate against the
        // advertised name/IP it claims to cover.
        let tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        let mut stream = tokio::time::timeout(Duration::from_secs(5), connector.connect(name, tcp))
            .await
            .expect("handshake timeout")
            .expect("certificate should cover advertised IP and localhost");
        let req = format!(
            "GET /s/{token}/api/info HTTP/1.1\r\nHost: lanslice\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        let reply = parse_reply(&raw);
        assert_eq!(reply.status, 200);
    }
    handle.stop().await;
}

#[tokio::test]
async fn each_session_gets_a_fresh_certificate_and_url() {
    let fx = Fixture::new();
    let first = start_ok(fx.settings()).await;
    let a = first.info().clone();
    let second = start_ok(fx.settings()).await;
    let b = second.info().clone();
    assert_ne!(a.token, b.token);
    assert_ne!(a.cert_der, b.cert_der);
    assert_ne!(a.fingerprint, b.fingerprint);
    assert_eq!(a.fingerprint.len(), 64);
    assert_eq!(b.fingerprint.len(), 64);
    first.stop().await;
    second.stop().await;
}

#[tokio::test]
async fn stop_shuts_down_the_listening_socket() {
    let fx = Fixture::new();
    let handle = start_ok(fx.settings()).await;
    let info = handle.info().clone();
    let (_, port, token) = parse_share_url(&info);
    let r = http_get(&info.cert_der, port, &format!("/s/{token}/api/info")).await;
    assert_eq!(r.status, 200);

    handle.stop().await;

    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        match TcpStream::connect(addr).await {
            Err(_) => break,
            Ok(stream) => {
                drop(stream);
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "server still accepted connections 2s after stop()"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }
}

#[tokio::test]
async fn invalid_inputs_and_busy_port_return_errors() {
    let fx = Fixture::new();

    // Missing directory.
    let mut s = fx.settings();
    s.dir = fx.root.join("does-not-exist");
    let err = start_share(s).await.err().expect("missing dir must fail");
    assert!(err.to_string().contains("Directory not found"), "{err:#}");

    // Path that is a file, not a folder.
    let mut s = fx.settings();
    s.dir = fx.root.join("a.txt");
    let err = start_share(s).await.err().expect("file path must fail");
    assert!(err.to_string().contains("Not a folder"), "{err:#}");

    // Blank and control-character device names.
    for bad in ["   ", "Desk\nEvil", "\t"] {
        let mut s = fx.settings();
        s.device_name = Some(bad.to_string());
        let err = start_share(s)
            .await
            .err()
            .expect("bad device name must fail");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("name"),
            "unexpected device-name error for {bad:?}: {msg}"
        );
    }

    // Port already held by another listener. Bind the wildcard address too:
    // on macOS SO_REUSEADDR lets a 0.0.0.0 bind coexist with a 127.0.0.1 one.
    let blocker = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    let busy_port = blocker.local_addr().unwrap().port();
    let mut s = fx.settings();
    s.port = busy_port;
    let err = start_share(s).await.err().expect("busy port must fail");
    let msg = format!("{err:#}");
    assert!(
        msg.contains(&format!("could not listen on port {busy_port}")),
        "unexpected bind error: {msg}"
    );
    drop(blocker);

    // Sanity: the same settings now start fine once the port is free.
    let mut s = fx.settings();
    s.port = busy_port;
    let handle = start_ok(s).await;
    assert_eq!(handle.info().port, busy_port);
    handle.stop().await;
}

#[tokio::test]
async fn list_folder_orders_filters_and_surfaces_errors() {
    let fx = Fixture::new();
    std::fs::create_dir_all(fx.root.join("Alpha")).unwrap();
    std::fs::create_dir_all(fx.root.join("beta")).unwrap();
    std::fs::write(fx.root.join("B.txt"), b"1234").unwrap();
    std::fs::write(fx.root.join("c.txt"), b"").unwrap();
    std::fs::write(fx.root.join(".lanslice-upload-x.part"), b"tmp").unwrap();

    let items = list_folder(&fx.root, false).unwrap();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["Alpha", "beta", "subdir", "a.txt", "B.txt", "c.txt"]
    );
    // Re-assert the documented ordering directly: dirs first, then files,
    // case-insensitive by name.
    let dirs: Vec<&str> = items
        .iter()
        .filter(|i| i.is_dir)
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(dirs, vec!["Alpha", "beta", "subdir"]);
    let files: Vec<&str> = items
        .iter()
        .filter(|i| !i.is_dir)
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(files, vec!["a.txt", "B.txt", "c.txt"]);
    assert!(items[..3].iter().all(|i| i.is_dir && i.size == 0));
    let a = items.iter().find(|i| i.name == "a.txt").unwrap();
    assert_eq!(a.size, 5);
    assert!(a.modified_ms.is_some());
    assert!(!names.contains(&".hidden"));
    assert!(!names.contains(&".lanslice-upload-x.part"));
    #[cfg(unix)]
    assert!(!names.contains(&"link.txt"));

    let with_hidden = list_folder(&fx.root, true).unwrap();
    let names: Vec<&str> = with_hidden.iter().map(|i| i.name.as_str()).collect();
    assert!(names.contains(&".hidden"));
    assert!(!names.contains(&".lanslice-upload-x.part"));
    #[cfg(unix)]
    assert!(!names.contains(&"link.txt"));

    // Missing folder and non-folder paths are errors.
    assert!(list_folder(&fx.root.join("missing"), false).is_err());
    assert!(list_folder(&fx.root.join("a.txt"), false).is_err());
}

#[tokio::test]
async fn share_records_browser_upload_and_download_stats() {
    let fx = Fixture::new();
    let handle = start_ok(fx.settings()).await;
    let info = handle.info().clone();
    let (_, port, token) = parse_share_url(&info);

    let payload = b"stats payload bytes".to_vec();
    let r = http_put(
        &info.cert_der,
        port,
        &format!("/s/{token}/api/upload?path=stats.txt"),
        &payload,
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.text());

    let r = http_get(
        &info.cert_der,
        port,
        &format!("/s/{token}/api/download?path=stats.txt"),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body, payload);

    let snap = handle.stats().snapshot();
    assert_eq!(snap.total_files, 2);
    assert_eq!(snap.total_bytes, 2 * payload.len() as u64);
    for (kind, _) in [
        (TransferKind::BrowserUpload, ()),
        (TransferKind::BrowserDownload, ()),
    ] {
        let d = snap
            .directions
            .iter()
            .find(|d| d.kind == kind)
            .expect("direction present");
        assert_eq!(d.files, 1, "direction {kind:?}");
        assert_eq!(d.bytes, payload.len() as u64, "direction {kind:?}");
    }
    assert_eq!(snap.history.len(), 2);
    assert!(snap
        .history
        .iter()
        .any(|h| h.kind == TransferKind::BrowserUpload && h.ok && h.files == 1));
    assert!(snap
        .history
        .iter()
        .any(|h| h.kind == TransferKind::BrowserDownload && h.ok && h.files == 1));

    handle.stop().await;
}

#[tokio::test]
async fn certificate_matches_advertised_ip_and_rejects_unrelated_ip() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    let advertised = Ipv4Addr::new(192, 0, 2, 17);
    settings.host = Some(advertised);
    let handle = start_ok(settings).await;
    let info = handle.info();
    let connector = TlsConnector::from(Arc::new(tls_client_config(&info.cert_der)));
    for ip in [advertised, Ipv4Addr::new(192, 0, 2, 18)] {
        let tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, info.port))
            .await
            .unwrap();
        let result = connector
            .connect(ServerName::IpAddress(TlsIpAddr::from(ip)), tcp)
            .await;
        assert_eq!(result.is_ok(), ip == advertised);
    }
    handle.stop().await;
}
