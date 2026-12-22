//! Integration tests for the token-scoped web API, exercised through the real
//! Axum router (no network port needed).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderName, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use lanslice::stats::{Stats, TransferKind};
use lanslice::web::{router, AppState, WebConfig};
use tempfile::TempDir;
use tower::ServiceExt;

const TOKEN: &str = "test-token-0123456789";

fn hn(name: &'static str) -> HeaderName {
    HeaderName::from_static(name)
}

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    outside: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("shared");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("photos")).unwrap();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("a.txt"), b"hello world").unwrap();
        std::fs::write(root.join("notes.md"), b"# notes\n").unwrap();
        std::fs::write(root.join("photos/pic.jpg"), vec![7u8; 4096]).unwrap();
        std::fs::write(root.join("docs/empty.txt"), b"").unwrap();
        std::fs::write(root.join(".secret"), b"do not share").unwrap();
        std::fs::write(root.join("naïve report 2026.pdf"), b"%PDF-1.4 fake").unwrap();
        std::fs::write(outside.join("outside.txt"), b"outside").unwrap();
        std::fs::write(base.join("outside-file.txt"), b"outside file").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("outside-link")).unwrap();
            std::os::unix::fs::symlink(base.join("outside-file.txt"), root.join("file-link.txt"))
                .unwrap();
        }
        Self {
            _dir: dir,
            root,
            outside,
        }
    }

    fn app(&self) -> Router {
        self.app_with(|_| {})
    }

    fn app_with(&self, tweak: impl FnOnce(&mut WebConfig)) -> Router {
        let mut cfg = WebConfig {
            root: self.root.clone(),
            token: TOKEN.to_string(),
            folder_name: "shared".to_string(),
            read_only: false,
            include_hidden: false,
            max_upload: None,
            quick_share: true,
            quick: None,
            device_name: "lanslice (Test)".to_string(),
            quiet: true,
            stats: None,
        };
        tweak(&mut cfg);
        router(AppState::new(cfg))
    }
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("reply body should be JSON")
    }

    fn header(&self, name: header::HeaderName) -> &str {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    }
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    extra_headers: &[(&str, &str)],
    body: Body,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = builder.body(body).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let collected = res.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        headers,
        body: collected.to_vec(),
    }
}

async fn get(app: &Router, uri: &str) -> Reply {
    send(app, Method::GET, uri, &[], Body::empty()).await
}

async fn put(app: &Router, uri: &str, extra: &[(&str, &str)], body: impl Into<Body>) -> Reply {
    send(app, Method::PUT, uri, extra, body.into()).await
}

fn api(path: &str) -> String {
    format!("/s/{TOKEN}/api/{path}")
}

#[tokio::test]
async fn token_gates_every_route_and_security_headers_are_present() {
    let fx = Fixture::new();
    let app = fx.app();

    for uri in [
        "/s/wrong/".to_string(),
        "/s/wrong/api/info".to_string(),
        "/s/wrong/api/list".to_string(),
        "/s/wrong/api/download?path=a.txt".to_string(),
        format!("/s/{TOKEN}x/"),
        format!("/s/{TOKEN}x/api/info"),
        format!("/s/{TOKEN}x/assets/app.css"),
        "/".to_string(),
        "/s/".to_string(),
    ] {
        let r = get(&app, &uri).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "expected 404 for {uri}");
    }

    // Wrong token on API routes must not leak a JSON error shape.
    let r = get(&app, "/s/wrong/api/info").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.body.is_empty());

    // The bare share URL redirects to the directory form.
    let r = get(&app, &format!("/s/{TOKEN}")).await;
    assert!(r.status.is_redirection(), "status was {}", r.status);
    assert_eq!(r.header(header::LOCATION), format!("/s/{TOKEN}/"));

    // UI + assets, with strict security headers.
    let r = get(&app, &format!("/s/{TOKEN}/")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.header(header::CONTENT_TYPE).starts_with("text/html"));
    assert_eq!(r.header(hn("x-content-type-options")), "nosniff");
    assert_eq!(r.header(header::REFERRER_POLICY), "no-referrer");
    assert_eq!(r.header(header::CACHE_CONTROL), "no-store");
    let csp = r.header(hn("content-security-policy"));
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert!(!csp.contains("unsafe-inline"));
    assert_eq!(r.header(hn("x-frame-options")), "DENY");
    let html = r.text();
    assert!(html.contains("assets/app.css"));
    assert!(html.contains("assets/app.js"));
    assert!(!html.contains("http://"));
    assert!(!html.contains("https://"));

    for (asset, ct) in [
        ("app.css", "text/css"),
        ("app.js", "text/javascript"),
        ("favicon.svg", "image/svg+xml"),
    ] {
        let r = get(&app, &format!("/s/{TOKEN}/assets/{asset}")).await;
        assert_eq!(r.status, StatusCode::OK, "asset {asset}");
        assert!(
            r.header(header::CONTENT_TYPE).starts_with(ct),
            "asset {asset}"
        );
        assert!(!r.body.is_empty());
        assert_eq!(r.header(hn("x-content-type-options")), "nosniff");
    }
    for font in ["manrope-latin.woff2", "jetbrains-mono-latin.woff2"] {
        let r = get(&app, &format!("/s/{TOKEN}/assets/fonts/{font}")).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(r.header(header::CONTENT_TYPE), "font/woff2");
        assert!(r.body.starts_with(b"wOF2"), "font should be WOFF2");
    }
    let r = get(&app, &format!("/s/{TOKEN}/assets/nope.txt")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn info_reports_configuration() {
    let fx = Fixture::new();
    let app = fx.app_with(|c| {
        c.folder_name = "camera-roll".into();
        c.read_only = true;
        c.max_upload = Some(123_456);
        c.include_hidden = true;
        c.quick_share = false;
    });
    let r = get(&app, &api("info")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.header(header::CONTENT_TYPE), "application/json");
    let j = r.json();
    assert_eq!(j["folder"], "camera-roll");
    assert_eq!(j["readOnly"], true);
    assert_eq!(j["maxUpload"], 123_456);
    assert_eq!(j["includeHidden"], true);
    assert_eq!(j["quickShare"], false);
    assert_eq!(j["deviceName"], "lanslice (Test)");
    assert_eq!(j["version"], env!("CARGO_PKG_VERSION"));
    assert!(!j["platform"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn list_orders_filters_and_only_reports_shared_files() {
    let fx = Fixture::new();
    let app = fx.app();
    let r = get(&app, &api("list")).await;
    assert_eq!(r.status, StatusCode::OK);
    let j = r.json();
    assert_eq!(j["path"], "");
    assert_eq!(j["folder"], "shared");
    let entries = j["entries"].as_array().unwrap();
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names[0], "docs");
    assert_eq!(names[1], "photos");
    assert!(names.contains(&"a.txt"));
    assert!(names.contains(&"naïve report 2026.pdf"));
    assert!(!names.contains(&".secret"));
    assert!(!names.contains(&"outside-link"));
    assert!(!names.contains(&"file-link.txt"));
    // Directories sort before files even if a file sorts alphabetically first.
    let first_file = entries.iter().position(|e| e["kind"] == "file").unwrap();
    assert!(entries[..first_file].iter().all(|e| e["kind"] == "dir"));
    assert_eq!(entries[0]["kind"], "dir");
    assert_eq!(entries[0]["size"], 0);
    assert!(entries[0]["modified"].is_u64() || entries[0]["modified"].is_null());
    assert_eq!(j["dirCount"], 2);
    assert_eq!(j["fileCount"], 3);
    let total = entries
        .iter()
        .filter(|e| e["kind"] == "file")
        .map(|e| e["size"].as_u64().unwrap())
        .sum::<u64>();
    assert_eq!(j["totalSize"].as_u64().unwrap(), total);
    assert_eq!(j["truncated"], false);

    let r = get(&app, &api("list?path=photos")).await;
    assert_eq!(r.status, StatusCode::OK);
    let j = r.json();
    assert_eq!(j["path"], "photos");
    assert_eq!(j["fileCount"], 1);
    assert_eq!(j["entries"][0]["name"], "pic.jpg");
    assert_eq!(j["entries"][0]["size"], 4096);

    for bad in [
        "..",
        "../",
        "photos/../docs",
        "%2e%2e",
        "a.txt",
        "outside-link",
        ".secret",
    ] {
        let r = get(&app, &api(&format!("list?path={bad}"))).await;
        assert!(
            matches!(
                r.status,
                StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
            ),
            "list?path={bad} returned {}",
            r.status
        );
    }
}

#[tokio::test]
async fn download_streams_files_with_attachment_and_supports_ranges() {
    let fx = Fixture::new();
    let app = fx.app();

    let r = get(&app, &api("download?path=a.txt")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, b"hello world");
    assert_eq!(r.header(header::CONTENT_TYPE), "text/plain");
    assert_eq!(r.header(header::CONTENT_LENGTH), "11");
    assert_eq!(r.header(header::ACCEPT_RANGES), "bytes");
    let cd = r.header(header::CONTENT_DISPOSITION);
    assert!(cd.starts_with("attachment;"));
    assert!(cd.contains("filename=\"a.txt\""));
    assert_eq!(r.header(hn("x-content-type-options")), "nosniff");

    // Nested + empty files.
    let r = get(&app, &api("download?path=photos/pic.jpg")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body.len(), 4096);
    assert_eq!(r.header(header::CONTENT_TYPE), "image/jpeg");
    let r = get(&app, &api("download?path=docs/empty.txt")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.is_empty());
    assert_eq!(r.header(header::CONTENT_LENGTH), "0");

    // Unicode + spaces in Content-Disposition stay ASCII and RFC 5987 encoded.
    let r = get(&app, &api("download?path=na%C3%AFve%20report%202026.pdf")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, b"%PDF-1.4 fake");
    let cd = r.header(header::CONTENT_DISPOSITION);
    assert!(cd.is_ascii());
    assert!(
        cd.contains("filename=\"na_ve report 2026.pdf\""),
        "cd was {cd}"
    );
    assert!(
        cd.contains("filename*=UTF-8''na%C3%AFve%20report%202026.pdf"),
        "cd was {cd}"
    );
    assert_eq!(r.header(header::CONTENT_TYPE), "application/pdf");

    // Range variants.
    let cases = [
        (
            "bytes=0-4",
            StatusCode::PARTIAL_CONTENT,
            "hello",
            "bytes 0-4/11",
            "5",
        ),
        (
            "bytes=6-",
            StatusCode::PARTIAL_CONTENT,
            "world",
            "bytes 6-10/11",
            "5",
        ),
        (
            "bytes=-5",
            StatusCode::PARTIAL_CONTENT,
            "world",
            "bytes 6-10/11",
            "5",
        ),
        (
            "bytes=8-999",
            StatusCode::PARTIAL_CONTENT,
            "rld",
            "bytes 8-10/11",
            "3",
        ),
    ];
    for (range, status, body, cr, cl) in cases {
        let r = send(
            &app,
            Method::GET,
            &api("download?path=a.txt"),
            &[("range", range)],
            Body::empty(),
        )
        .await;
        assert_eq!(r.status, status, "range {range}");
        assert_eq!(r.text(), body, "range {range}");
        assert_eq!(r.header(header::CONTENT_RANGE), cr, "range {range}");
        assert_eq!(r.header(header::CONTENT_LENGTH), cl, "range {range}");
    }
    for range in ["bytes=11-", "bytes=-0", "bytes=99-120"] {
        let r = send(
            &app,
            Method::GET,
            &api("download?path=a.txt"),
            &[("range", range)],
            Body::empty(),
        )
        .await;
        assert_eq!(r.status, StatusCode::RANGE_NOT_SATISFIABLE, "range {range}");
        assert_eq!(r.header(header::CONTENT_RANGE), "bytes */11");
    }
    // Multi-range and malformed ranges fall back to the full file.
    for range in ["bytes=0-1,4-5", "bytes=nope", "items=0-2"] {
        let r = send(
            &app,
            Method::GET,
            &api("download?path=a.txt"),
            &[("range", range)],
            Body::empty(),
        )
        .await;
        assert_eq!(r.status, StatusCode::OK, "range {range}");
        assert_eq!(r.text(), "hello world");
    }

    // Things outside the shared tree.
    for (uri, status) in [
        (api("download?path=.secret"), StatusCode::FORBIDDEN),
        (
            api("download?path=outside-link/outside.txt"),
            StatusCode::NOT_FOUND,
        ),
        (api("download?path=file-link.txt"), StatusCode::NOT_FOUND),
        (
            api("download?path=../outside-file.txt"),
            StatusCode::BAD_REQUEST,
        ),
        (api("download?path=/etc/passwd"), StatusCode::BAD_REQUEST),
        (api("download?path=photos"), StatusCode::NOT_FOUND),
        (api("download?path=missing.txt"), StatusCode::NOT_FOUND),
        (api("download"), StatusCode::BAD_REQUEST),
    ] {
        let r = get(&app, &uri).await;
        assert_eq!(r.status, status, "uri {uri}");
        assert!(r
            .header(header::CONTENT_TYPE)
            .starts_with("application/json"));
        assert!(r.json()["error"].is_string());
    }
}

#[tokio::test]
async fn upload_creates_folders_and_never_overwrites() {
    let fx = Fixture::new();
    let app = fx.app();
    let path = api("upload?path=docs/new/hello.txt");

    let r = put(&app, &path, &[], "first").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let j = r.json();
    assert_eq!(j["path"], "docs/new/hello.txt");
    assert_eq!(j["name"], "hello.txt");
    assert_eq!(j["size"], 5);
    assert_eq!(j["renamed"], false);
    assert_eq!(
        std::fs::read(fx.root.join("docs/new/hello.txt")).unwrap(),
        b"first"
    );

    let r = put(&app, &path, &[], "second").await;
    assert_eq!(r.status, StatusCode::CREATED);
    let j = r.json();
    assert_eq!(j["path"], "docs/new/hello (1).txt");
    assert_eq!(j["renamed"], true);
    assert_eq!(
        std::fs::read(fx.root.join("docs/new/hello (1).txt")).unwrap(),
        b"second"
    );

    let r = put(&app, &path, &[], "third").await;
    assert_eq!(r.json()["path"], "docs/new/hello (2).txt");
    assert_eq!(
        std::fs::read(fx.root.join("docs/new/hello.txt")).unwrap(),
        b"first"
    );

    // Uploading a file whose name matches an existing directory gets renamed
    // instead of failing or clobbering the directory.
    let r = put(&app, &api("upload?path=photos"), &[], "not a dir").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["path"], "photos (1)");
    assert!(fx.root.join("photos").is_dir());

    // URL-encoded unicode + spaces.
    let r = put(&app, &api("upload?path=na%C3%AFve%20upload.txt"), &[], "ok").await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.json()["path"], "naïve upload.txt");
    assert!(fx.root.join("naïve upload.txt").is_file());

    // Rejected destination names.
    for (target, status) in [
        ("upload?path=", StatusCode::BAD_REQUEST),
        ("upload?path=docs/", StatusCode::BAD_REQUEST),
        ("upload?path=../evil.txt", StatusCode::BAD_REQUEST),
        (
            "upload?path=a%2F..%2F..%2Fevil.txt",
            StatusCode::BAD_REQUEST,
        ),
        ("upload?path=.env", StatusCode::FORBIDDEN),
        ("upload?path=docs/.hidden", StatusCode::FORBIDDEN),
        (
            "upload?path=docs/.lanslice-upload-x.part",
            StatusCode::FORBIDDEN,
        ),
        ("upload?path=a%5Cb.txt", StatusCode::BAD_REQUEST),
        ("upload?path=a%00b.txt", StatusCode::BAD_REQUEST),
    ] {
        let r = put(&app, &api(target), &[], "x").await;
        assert_eq!(r.status, status, "target {target}: {}", r.text());
        assert!(r.json()["error"].is_string());
    }
    assert!(!fx.root.parent().unwrap().join("evil.txt").exists());

    // Existing local symlinks can't be used as upload destinations.
    #[cfg(unix)]
    {
        let r = put(&app, &api("upload?path=outside-link/evil.txt"), &[], "x").await;
        assert_eq!(r.status, StatusCode::FORBIDDEN);
        assert!(!fx.outside.join("evil.txt").exists());
    }

    // No temp files left behind.
    for dir in ["", "docs", "docs/new"] {
        let p = if dir.is_empty() {
            fx.root.clone()
        } else {
            fx.root.join(dir)
        };
        for entry in std::fs::read_dir(&p).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".lanslice-"),
                "leftover temp {name} in {dir}"
            );
        }
    }

    // The listing picks up the new uploads.
    let r = get(&app, &api("list?path=docs/new")).await;
    let j = r.json();
    let names: Vec<&str> = j["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["hello (1).txt", "hello (2).txt", "hello.txt"]);
}

#[tokio::test]
async fn upload_streams_chunked_bodies_without_content_length() {
    let fx = Fixture::new();
    let app = fx.app();
    let chunks: Vec<Result<Vec<u8>, std::io::Error>> = vec![
        Ok(b"chunk one ".to_vec()),
        Ok(vec![]),
        Ok(b"chunk two".to_vec()),
    ];
    let stream = futures_util::stream::iter(chunks);
    let r = put(
        &app,
        &api("upload?path=chunked.bin"),
        &[],
        Body::from_stream(stream),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["size"], 19);
    assert_eq!(
        std::fs::read(fx.root.join("chunked.bin")).unwrap(),
        b"chunk one chunk two"
    );
}

#[tokio::test]
async fn upload_larger_than_the_write_buffer_keeps_every_byte() {
    let fx = Fixture::new();
    let app = fx.app();
    const LEN: usize = 2 * 1024 * 1024 + 37;
    let data: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
    let chunks: Vec<Result<Vec<u8>, std::io::Error>> =
        data.chunks(32 * 1024).map(|c| Ok(c.to_vec())).collect();
    let r = put(
        &app,
        &api("upload?path=large.bin"),
        &[],
        Body::from_stream(futures_util::stream::iter(chunks)),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["size"], LEN as u64);
    let saved = std::fs::read(fx.root.join("large.bin")).unwrap();
    assert_eq!(saved.len(), LEN);
    assert_eq!(saved, data);

    let r = get(&app, &api("download?path=large.bin")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, data);
}

#[tokio::test]
async fn upload_limit_and_read_only_are_enforced_without_leftovers() {
    let fx = Fixture::new();
    let limited = fx.app_with(|c| c.max_upload = Some(5));

    // Declared Content-Length over the limit is rejected before any bytes.
    let r = put(
        &limited,
        &api("upload?path=big.bin"),
        &[("content-length", "6")],
        "123456",
    )
    .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(r.json()["error"].as_str().unwrap().contains("limit"));
    assert!(!fx.root.join("big.bin").exists());

    // Streaming body over the limit (no Content-Length) is cut off and cleaned.
    let r = put(
        &limited,
        &api("upload?path=big2.bin"),
        &[],
        Body::from_stream(futures_util::stream::iter(vec![Ok::<_, std::io::Error>(
            b"123456".to_vec(),
        )])),
    )
    .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(!fx.root.join("big2.bin").exists());

    // Exactly at the limit is fine.
    let r = put(&limited, &api("upload?path=ok.bin"), &[], "12345").await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(std::fs::read(fx.root.join("ok.bin")).unwrap(), b"12345");

    for entry in std::fs::read_dir(&fx.root).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with(".lanslice-"), "leftover temp {name}");
    }

    let read_only = fx.app_with(|c| c.read_only = true);
    let r = put(&read_only, &api("upload?path=nope.txt"), &[], "x").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(r.json()["error"].as_str().unwrap().contains("read-only"));
    assert!(!fx.root.join("nope.txt").exists());
    // Downloads remain available in read-only mode.
    let r = get(&read_only, &api("download?path=a.txt")).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn include_hidden_exposes_dotfiles_but_never_reserved_temp_or_symlinks() {
    let fx = Fixture::new();
    let hidden = fx.app_with(|c| c.include_hidden = true);
    let r = get(&hidden, &api("list")).await;
    let names: Vec<String> = r.json()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&".secret".to_string()));
    #[cfg(unix)]
    {
        assert!(!names.contains(&"outside-link".to_string()));
        assert!(!names.contains(&"file-link.txt".to_string()));
    }

    let r = get(&hidden, &api("download?path=.secret")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.text(), "do not share");

    let r = put(&hidden, &api("upload?path=.env.local"), &[], "KEY=1").await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(std::fs::read(fx.root.join(".env.local")).unwrap(), b"KEY=1");

    // Reserved names stay blocked even when dotfiles are enabled.
    let r = put(
        &hidden,
        &api("upload?path=.lanslice-upload-x.part"),
        &[],
        "x",
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = get(&hidden, &api("download?path=.lanslice-upload-x.part")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn unsupported_methods_get_405_and_fallback_404s() {
    let fx = Fixture::new();
    let app = fx.app();
    let r = send(
        &app,
        Method::POST,
        &api("upload?path=x.txt"),
        &[],
        Body::from("x"),
    )
    .await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);
    let r = put(&app, &api("info"), &[], "x").await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);
    let r = get(&app, "/nope").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.header(hn("x-content-type-options")), "nosniff");
}

#[test]
fn fixture_paths_are_inside_tempdir() {
    let fx = Fixture::new();
    assert!(fx.root.starts_with(fx._dir.path().canonicalize().unwrap()));
    assert!(Path::new(&fx.root).join("a.txt").is_file());
}

#[tokio::test]
async fn browser_transfers_are_recorded_in_stats() {
    let fx = Fixture::new();
    let stats = Arc::new(Stats::new());
    let shared = stats.clone();
    let app = fx.app_with(move |c| c.stats = Some(shared));

    let r = put(
        &app,
        &api("upload?path=stats/hello.txt"),
        &[],
        "hello stats",
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["size"], 11);

    let r = get(&app, &api("download?path=a.txt")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, b"hello world");

    let r = send(
        &app,
        Method::GET,
        &api("download?path=a.txt"),
        &[("range", "bytes=0-4")],
        Body::empty(),
    )
    .await;
    assert_eq!(r.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(r.body, b"hello");

    // Zero-byte transfers still count as one successful file.
    let r = put(&app, &api("upload?path=empty-stats.bin"), &[], "").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let r = get(&app, &api("download?path=docs/empty.txt")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.is_empty());

    // Requests rejected before transfer begin record nothing.
    let r = put(&app, &api("upload?path=docs/"), &[], "x").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = get(&app, &api("download?path=missing.txt")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let snap = stats.snapshot();
    assert!(snap.active.is_empty(), "active: {:?}", snap.active);
    assert_eq!(snap.total_files, 5);
    assert_eq!(snap.total_bytes, 27);
    assert_eq!(snap.directions.len(), 4);
    assert_eq!(snap.directions[0].kind, TransferKind::BrowserUpload);
    assert_eq!(snap.directions[0].files, 2);
    assert_eq!(snap.directions[0].bytes, 11);
    assert_eq!(snap.directions[1].kind, TransferKind::BrowserDownload);
    assert_eq!(snap.directions[1].files, 3);
    assert_eq!(snap.directions[1].bytes, 16);
    assert_eq!(snap.directions[2].files, 0);
    assert_eq!(snap.directions[2].bytes, 0);
    assert_eq!(snap.directions[3].files, 0);
    assert_eq!(snap.directions[3].bytes, 0);

    assert_eq!(snap.history.len(), 5);
    assert_eq!(snap.history[0].kind, TransferKind::BrowserDownload);
    assert_eq!(snap.history[0].name, "empty.txt");
    assert_eq!(snap.history[0].files, 1);
    assert_eq!(snap.history[0].bytes, 0);
    assert!(snap.history[0].ok);
    assert_eq!(snap.history[1].kind, TransferKind::BrowserUpload);
    assert_eq!(snap.history[1].name, "empty-stats.bin");
    assert_eq!(snap.history[1].bytes, 0);
    assert!(snap.history[1].ok);
    assert_eq!(snap.history[2].kind, TransferKind::BrowserDownload);
    assert_eq!(snap.history[2].name, "a.txt");
    assert_eq!(snap.history[2].bytes, 5);
    assert_eq!(snap.history[3].kind, TransferKind::BrowserDownload);
    assert_eq!(snap.history[3].bytes, 11);
    assert_eq!(snap.history[4].kind, TransferKind::BrowserUpload);
    assert_eq!(snap.history[4].name, "hello.txt");
    assert_eq!(snap.history[4].files, 1);
    assert_eq!(snap.history[4].bytes, 11);
    assert!(snap.history.iter().all(|e| e.ok));
    let mut ids: Vec<&str> = snap.history.iter().map(|e| e.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 5, "history ids should be unique");
    assert_eq!(snap.series.len(), 60);
}

#[tokio::test]
async fn upload_with_collision_records_renamed_path_in_stats() {
    let fx = Fixture::new();
    let stats = Arc::new(Stats::new());
    let shared = stats.clone();
    let app = fx.app_with(move |c| c.stats = Some(shared));

    let r = put(&app, &api("upload?path=docs/report.txt"), &[], "one").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["renamed"], false);
    let r = put(&app, &api("upload?path=docs/report.txt"), &[], "two").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["renamed"], true);
    assert_eq!(r.json()["path"], "docs/report (1).txt");
    let r = put(&app, &api("upload?path=docs/report.txt"), &[], "three").await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["path"], "docs/report (2).txt");

    // Downloaded files keep empty paths.
    let r = get(&app, &api("download?path=a.txt")).await;
    assert_eq!(r.status, StatusCode::OK);

    let snap = stats.snapshot();
    assert_eq!(snap.history.len(), 4);
    assert_eq!(snap.history[0].kind, TransferKind::BrowserDownload);
    assert!(snap.history[0].paths.is_empty());
    assert_eq!(snap.history[1].kind, TransferKind::BrowserUpload);
    assert_eq!(
        snap.history[1].paths,
        vec![fx.root.join("docs/report (2).txt")]
    );
    assert_eq!(
        snap.history[2].paths,
        vec![fx.root.join("docs/report (1).txt")]
    );
    assert_eq!(snap.history[3].paths, vec![fx.root.join("docs/report.txt")]);
    assert!(snap
        .history
        .iter()
        .filter(|e| e.kind == TransferKind::BrowserUpload)
        .flat_map(|e| e.paths.iter())
        .all(|p| p.is_absolute()));

    let json = serde_json::to_string(&snap).unwrap();
    assert!(!json.contains("paths"), "{json}");
    assert!(!json.contains(&fx.root.display().to_string()), "{json}");
}

#[tokio::test]
async fn quick_endpoints_report_unavailable_without_engine() {
    let fx = Fixture::new();
    let app = fx.app();

    let r = get(&app, &api("quick/state")).await;
    assert_eq!(r.status, StatusCode::OK);
    let j = r.json();
    assert_eq!(j["available"], false);
    assert_eq!(j["discovering"], false);
    assert!(j["qrUrl"].is_null());
    assert!(j["devices"].as_array().unwrap().is_empty());
    assert!(j["transfer"].is_null());

    for path in ["quick/discover", "quick/qr", "quick/stop", "quick/cancel"] {
        let r = send(&app, Method::POST, &api(path), &[], Body::empty()).await;
        assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert!(r.json()["error"].is_string(), "{path}");
    }
    let r = send(
        &app,
        Method::POST,
        &api("quick/send"),
        &[("content-type", "application/json")],
        Body::from(r#"{"deviceId":"x","paths":["a.txt"]}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(r.json()["error"].is_string());

    let r = get(&app, &api("quick/qr.svg")).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);

    // Every quick route is still gated by the share token.
    let r = get(&app, "/s/wrong/api/quick/state").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = send(
        &app,
        Method::POST,
        "/s/wrong/api/quick/discover",
        &[],
        Body::empty(),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = send(
        &app,
        Method::POST,
        "/s/wrong/api/quick/send",
        &[("content-type", "application/json")],
        Body::from(r#"{"deviceId":"x","paths":["a.txt"]}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = get(&app, "/s/wrong/api/quick/qr.svg").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}
