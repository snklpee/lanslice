//! Embedded web app and HTTP API.
//!
//! Every route lives under `/s/{token}/` so a device that did not scan the QR
//! code cannot discover the share. Only the canonical shared directory is
//! reachable; symlinks, dotfiles (unless enabled) and reserved temp names are
//! never served. Large transfers stream in both directions.

mod path;

use std::collections::HashSet;
use std::io::{self, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, Request, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    RANGE, REFERRER_POLICY,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::stream::BoxStream;
use futures_util::StreamExt;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

pub use path::{validate_segment, Entry, FsError, Listing, MAX_LIST_ENTRIES};

use crate::quick::{QuickErr, QuickService, QuickStateView, SendFileSpec};
use crate::stats::{Stats, TransferGuard, TransferKind};
use crate::util::human_size;
use path::{
    create_temp_upload, ensure_upload_dir, list_dir, parse_rel, rel_string, resolve_dir,
    resolve_file, unique_name,
};

const INDEX_HTML: &str = include_str!("../../web/index.html");
const APP_CSS: &str = include_str!("../../web/assets/app.css");
const APP_JS: &str = include_str!("../../web/assets/app.js");
const FAVICON_SVG: &str = include_str!("../../web/assets/favicon.svg");
const FONT_MANROPE: &[u8] = include_bytes!("../../web/assets/fonts/manrope-latin.woff2");
const FONT_MONO: &[u8] = include_bytes!("../../web/assets/fonts/jetbrains-mono-latin.woff2");

const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
const STREAM_CHUNK: usize = 256 * 1024;
const UPLOAD_BUFFER: usize = 1024 * 1024;
const VERSION: &str = env!("CARGO_PKG_VERSION");

static NEXT_TRANSFER_ID: AtomicU64 = AtomicU64::new(1);

fn next_transfer_id(prefix: &str) -> String {
    format!(
        "{prefix}-{}",
        NEXT_TRANSFER_ID.fetch_add(1, Ordering::Relaxed)
    )
}
/// RFC 5987 `attr-char`: keep unreserved punctuation readable, percent-encode
/// everything else (including UTF-8 bytes) in `filename*=UTF-8''…`.
const RFC5987_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'.')
    .remove(b'-')
    .remove(b'_')
    .remove(b'~');

/// Configuration for one web share.
#[derive(Clone)]
pub struct WebConfig {
    pub root: PathBuf,
    pub token: String,
    pub folder_name: String,
    pub read_only: bool,
    pub include_hidden: bool,
    pub max_upload: Option<u64>,
    pub quick_share: bool,
    /// Quick Share engine shared with the receive loop; enables the web send API.
    pub quick: Option<Arc<QuickService>>,
    pub device_name: String,
    /// Suppress transfer log lines (used by `--url-only`).
    pub quiet: bool,
    /// Session metrics collector; `None` disables instrumentation.
    pub stats: Option<Arc<Stats>>,
}

struct Inner {
    root: PathBuf,
    token: String,
    folder_name: String,
    read_only: bool,
    include_hidden: bool,
    max_upload: Option<u64>,
    quick_share: bool,
    quick: Option<Arc<QuickService>>,
    device_name: String,
    quiet: bool,
    stats: Option<Arc<Stats>>,
}

/// Shared handler state. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

impl AppState {
    pub fn new(cfg: WebConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: cfg.root,
                token: cfg.token,
                folder_name: cfg.folder_name,
                read_only: cfg.read_only,
                include_hidden: cfg.include_hidden,
                max_upload: cfg.max_upload,
                quick_share: cfg.quick_share,
                quick: cfg.quick,
                device_name: cfg.device_name,
                quiet: cfg.quiet,
                stats: cfg.stats,
            }),
        }
    }

    pub fn token(&self) -> &str {
        &self.inner.token
    }

    pub fn root(&self) -> &Path {
        &self.inner.root
    }
}

/// Build the complete web router (API + embedded UI + security headers).
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/s/{token}", get(redirect_slash))
        .route("/s/{token}/", get(index))
        .route("/s/{token}/assets/{asset}", get(asset))
        .route("/s/{token}/assets/fonts/{font}", get(font))
        .route("/s/{token}/api/info", get(api_info))
        .route("/s/{token}/api/list", get(api_list))
        .route(
            "/s/{token}/api/upload",
            put(api_upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/s/{token}/api/download", get(api_download))
        .route("/s/{token}/api/quick/state", get(api_quick_state))
        .route("/s/{token}/api/quick/discover", post(api_quick_discover))
        .route("/s/{token}/api/quick/qr", post(api_quick_qr))
        .route("/s/{token}/api/quick/qr.svg", get(api_quick_qr_svg))
        .route("/s/{token}/api/quick/stop", post(api_quick_stop))
        .route("/s/{token}/api/quick/send", post(api_quick_send))
        .route("/s/{token}/api/quick/cancel", post(api_quick_cancel))
        .fallback(fallback_not_found)
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    h.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(CSP),
    );
    h.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    h.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn token_ok(provided: &str, expected: &str) -> bool {
    let a = provided.as_bytes();
    let b = expected.as_bytes();
    if expected.is_empty() || a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

async fn fallback_not_found(State(_): State<AppState>) -> Response {
    not_found()
}

fn json_error(status: StatusCode, message: impl AsRef<str>) -> Response {
    let msg = message.as_ref().to_owned();
    (status, Json(serde_json::json!({ "error": msg }))).into_response()
}

fn fs_error(err: FsError) -> Response {
    json_error(err.status(), err.message())
}

fn static_response(content_type: &'static str, body: impl Into<Body>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .body(body.into())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ---------------------------------------------------------------------------
// UI + static assets
// ---------------------------------------------------------------------------

async fn redirect_slash(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    Redirect::to(&format!("/s/{}/", st.inner.token)).into_response()
}

async fn index(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    static_response("text/html; charset=utf-8", INDEX_HTML)
}

async fn asset(
    UrlPath((token, asset)): UrlPath<(String, String)>,
    State(st): State<AppState>,
) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    match asset.as_str() {
        "app.css" => static_response("text/css; charset=utf-8", APP_CSS),
        "app.js" => static_response("text/javascript; charset=utf-8", APP_JS),
        "favicon.svg" => static_response("image/svg+xml", FAVICON_SVG),
        _ => not_found(),
    }
}

async fn font(
    UrlPath((token, font)): UrlPath<(String, String)>,
    State(st): State<AppState>,
) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    match font.as_str() {
        "manrope-latin.woff2" => static_response("font/woff2", FONT_MANROPE),
        "jetbrains-mono-latin.woff2" => static_response("font/woff2", FONT_MONO),
        _ => not_found(),
    }
}

// ---------------------------------------------------------------------------
// API: info + list
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InfoResponse {
    version: &'static str,
    folder: String,
    read_only: bool,
    max_upload: Option<u64>,
    include_hidden: bool,
    quick_share: bool,
    device_name: String,
    platform: &'static str,
}

async fn api_info(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    Json(InfoResponse {
        version: VERSION,
        folder: st.inner.folder_name.clone(),
        read_only: st.inner.read_only,
        max_upload: st.inner.max_upload,
        include_hidden: st.inner.include_hidden,
        quick_share: st.inner.quick_share,
        device_name: st.inner.device_name.clone(),
        platform: std::env::consts::OS,
    })
    .into_response()
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    #[serde(default)]
    path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListResponse {
    path: String,
    folder: String,
    entries: Vec<Entry>,
    file_count: u64,
    dir_count: u64,
    total_size: u64,
    truncated: bool,
}

async fn api_list(
    UrlPath(token): UrlPath<String>,
    State(st): State<AppState>,
    Query(q): Query<ListQuery>,
) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let segs = match parse_rel(&q.path, st.inner.include_hidden) {
        Ok(s) => s,
        Err(e) => return fs_error(e),
    };
    let dir = match resolve_dir(&st.inner.root, &segs).await {
        Ok(d) => d,
        Err(e) => return fs_error(e),
    };
    let listing: Listing = match list_dir(&dir, st.inner.include_hidden).await {
        Ok(l) => l,
        Err(e) => return fs_error(e),
    };
    Json(ListResponse {
        path: rel_string(&segs),
        folder: st.inner.folder_name.clone(),
        entries: listing.entries,
        file_count: listing.file_count,
        dir_count: listing.dir_count,
        total_size: listing.total_size,
        truncated: listing.truncated,
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// API: upload
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct UploadQuery {
    #[serde(default)]
    path: String,
}

#[derive(Debug, Serialize)]
struct UploadResponse {
    path: String,
    name: String,
    size: u64,
    renamed: bool,
}

async fn api_upload(
    UrlPath(token): UrlPath<String>,
    State(st): State<AppState>,
    Query(q): Query<UploadQuery>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    if st.inner.read_only {
        return json_error(StatusCode::FORBIDDEN, "This share is read-only");
    }

    let segs = match parse_rel(&q.path, st.inner.include_hidden) {
        Ok(s) => s,
        Err(e) => return fs_error(e),
    };
    let Some((name, dirs)) = segs.split_last() else {
        return json_error(StatusCode::BAD_REQUEST, "A file name is required");
    };

    let limit_message =
        |max: u64| format!("File is larger than the {} upload limit", human_size(max));

    // XHR/curl normally send Content-Length, which lets us reject oversized
    // files before reading or writing any bytes.
    let declared_len = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    if let Some(max) = st.inner.max_upload {
        if declared_len.is_some_and(|n| n > max) {
            return json_error(StatusCode::PAYLOAD_TOO_LARGE, limit_message(max));
        }
    }

    let parent = match ensure_upload_dir(&st.inner.root, dirs).await {
        Ok(p) => p,
        Err(e) => return fs_error(e),
    };
    let (temp_path, mut guard) = match create_temp_upload(&parent).await {
        Ok(v) => v,
        Err(e) => return fs_error(e),
    };
    let file = match tokio::fs::OpenOptions::new()
        .write(true)
        .open(&temp_path)
        .await
    {
        Ok(f) => f,
        Err(e) => return json_error(write_error_status(&e), write_error_message(&e)),
    };
    // Coalesce small HTTP body chunks into full-block writes so uploads are
    // not limited by one blocking-pool round trip per network chunk.
    let mut file = tokio::io::BufWriter::with_capacity(UPLOAD_BUFFER, file);
    let mut stats_guard = TransferGuard::begin(
        st.inner.stats.clone(),
        next_transfer_id("up"),
        TransferKind::BrowserUpload,
        name.clone(),
        1,
        declared_len,
    );

    let mut stream = body.into_data_stream();
    let mut written: u64 = 0;
    loop {
        let next: Option<Result<Bytes, axum::Error>> = stream.next().await;
        let Some(chunk) = next else { break };
        let chunk = match chunk {
            Ok(c) => c,
            Err(_) => {
                // Client went away or the body was malformed. Dropping the
                // stream closes the connection; the guard removes the temp.
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "Upload was interrupted before it finished",
                );
            }
        };
        if chunk.is_empty() {
            continue;
        }
        let new_total = written.saturating_add(chunk.len() as u64);
        if let Some(max) = st.inner.max_upload {
            if new_total > max {
                drop(file);
                return json_error(StatusCode::PAYLOAD_TOO_LARGE, limit_message(max));
            }
        }
        written = new_total;
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            return json_error(write_error_status(&e), write_error_message(&e));
        }
        stats_guard.add_bytes(chunk.len() as u64);
    }
    if let Err(e) = file.flush().await {
        drop(file);
        return json_error(write_error_status(&e), write_error_message(&e));
    }
    drop(file);

    let (saved_name, renamed) = match commit_upload(&parent, name, &temp_path).await {
        Ok(v) => v,
        Err(e) => return fs_error(e),
    };
    guard.disarm();
    // Record the final on-disk path (after any collision rename) as an
    // absolute path. `parent` comes from the shared root, which is already
    // canonical, but absolutize defensively for library callers.
    let saved_abs = std::path::absolute(&parent)
        .unwrap_or_else(|_| {
            std::env::current_dir()
                .map(|cwd| cwd.join(&parent))
                .unwrap_or_else(|_| parent.clone())
        })
        .join(&saved_name);
    stats_guard.finish_saved(vec![saved_abs]);

    let saved_path = if dirs.is_empty() {
        saved_name.clone()
    } else {
        format!("{}/{}", rel_string(dirs), saved_name)
    };
    let size = written;
    if !st.inner.quiet {
        println!(
            "  ↑ {}  ({}, from the browser{})",
            saved_path,
            human_size(size),
            if renamed {
                ", renamed to avoid overwriting"
            } else {
                ""
            }
        );
    }
    (
        StatusCode::CREATED,
        Json(UploadResponse {
            path: saved_path,
            name: saved_name,
            size,
            renamed,
        }),
    )
        .into_response()
}

fn write_error_status(e: &io::Error) -> StatusCode {
    if e.kind() == io::ErrorKind::PermissionDenied {
        StatusCode::FORBIDDEN
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

fn write_error_message(e: &io::Error) -> &'static str {
    if e.kind() == io::ErrorKind::PermissionDenied {
        "The shared folder is not writable"
    } else {
        "Could not save the uploaded file"
    }
}

/// Publish the temp file under the first collision-free name. Hard-linking is
/// atomic and never overwrites; if the filesystem does not support hard links,
/// fall back to an exclusive-create copy. On success the temp file is removed
/// and the caller disarms its guard; on failure the guard cleans up.
async fn commit_upload(dir: &Path, name: &str, temp: &Path) -> Result<(String, bool), FsError> {
    for n in 0..10_000u64 {
        let candidate_name = unique_name(name, n);
        validate_segment(&candidate_name, true)?;
        let candidate = dir.join(&candidate_name);

        // Pre-check so an existing directory/symlink with this name counts as
        // a collision and we move on to the next suffix.
        match tokio::fs::symlink_metadata(&candidate).await {
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(write_fs_error(e)),
        }

        match tokio::fs::hard_link(temp, &candidate).await {
            Ok(()) => {
                let _ = tokio::fs::remove_file(temp).await;
                return Ok((candidate_name, n > 0));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                // Could be a real permission problem or a filesystem without
                // hard-link support; the exclusive-create fallback decides.
                if let Err(copy_err) = copy_exclusive(temp, &candidate).await {
                    return match copy_err {
                        CopyError::Exists => continue,
                        CopyError::Io(io_err) => Err(write_fs_error(io_err)),
                    };
                }
                let _ = tokio::fs::remove_file(temp).await;
                return Ok((candidate_name, n > 0));
            }
            Err(_) => match copy_exclusive(temp, &candidate).await {
                Ok(()) => {
                    let _ = tokio::fs::remove_file(temp).await;
                    return Ok((candidate_name, n > 0));
                }
                Err(CopyError::Exists) => continue,
                Err(CopyError::Io(io_err)) => return Err(write_fs_error(io_err)),
            },
        }
    }
    Err(FsError::Internal(
        "Could not find an available filename for the upload".to_owned(),
    ))
}

#[derive(Debug)]
enum CopyError {
    Exists,
    Io(io::Error),
}

async fn copy_exclusive(temp: &Path, candidate: &Path) -> Result<(), CopyError> {
    let temp = temp.to_owned();
    let candidate = candidate.to_owned();
    // Keep open/copy/flush/cleanup in one blocking task. Dropping the awaiting
    // future during shutdown then detaches this task instead of cancelling
    // mid-copy, so a failure is cleaned up and a success is a complete file.
    run_copy(move || {
        let src = std::fs::File::open(&temp).map_err(CopyError::Io)?;
        copy_exclusive_stream(src, &candidate)
    })
    .await
}

async fn run_copy(
    copy: impl FnOnce() -> Result<(), CopyError> + Send + 'static,
) -> Result<(), CopyError> {
    match tokio::task::spawn_blocking(copy).await {
        Ok(result) => result,
        Err(e) => Err(CopyError::Io(io::Error::other(format!(
            "upload fallback copy task failed: {e}"
        )))),
    }
}

fn copy_exclusive_stream<R: io::Read>(mut src: R, candidate: &Path) -> Result<(), CopyError> {
    let mut out = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(candidate)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(CopyError::Exists),
        Err(e) => return Err(CopyError::Io(e)),
    };
    let res = (|| -> io::Result<()> {
        io::copy(&mut src, &mut out)?;
        out.flush()?;
        Ok(())
    })();
    drop(out);
    match res {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(candidate);
            Err(CopyError::Io(e))
        }
    }
}

fn write_fs_error(e: io::Error) -> FsError {
    match e.kind() {
        io::ErrorKind::PermissionDenied => {
            FsError::Forbidden("The shared folder is not writable".to_owned())
        }
        io::ErrorKind::NotFound => FsError::NotFound("Folder not found".to_owned()),
        _ => FsError::Internal("Could not write to the shared folder".to_owned()),
    }
}

// ---------------------------------------------------------------------------
// API: Quick Share discovery + send (web UI)
// ---------------------------------------------------------------------------

const MAX_QUICK_SEND_FILES: usize = 200;

fn quick_unavailable() -> Response {
    json_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Quick Share is not available in this share",
    )
}

async fn api_quick_state(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    match st.inner.quick.as_ref() {
        Some(quick) => Json(quick.snapshot()).into_response(),
        None => Json(QuickStateView::unavailable()).into_response(),
    }
}

async fn api_quick_discover(
    UrlPath(token): UrlPath<String>,
    State(st): State<AppState>,
) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let Some(quick) = st.inner.quick.as_ref() else {
        return quick_unavailable();
    };
    match quick.start_discovery(false).await {
        Ok(state) => Json(state).into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_quick_qr(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let Some(quick) = st.inner.quick.as_ref() else {
        return quick_unavailable();
    };
    match quick.start_discovery(true).await {
        Ok(state) => Json(state).into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_quick_stop(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let Some(quick) = st.inner.quick.as_ref() else {
        return quick_unavailable();
    };
    Json(quick.stop_discovery().await).into_response()
}

async fn api_quick_cancel(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let Some(quick) = st.inner.quick.as_ref() else {
        return quick_unavailable();
    };
    Json(quick.cancel()).into_response()
}

async fn api_quick_qr_svg(UrlPath(token): UrlPath<String>, State(st): State<AppState>) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let Some(quick) = st.inner.quick.as_ref() else {
        return quick_unavailable();
    };
    match quick.qr_svg() {
        None => json_error(StatusCode::NOT_FOUND, "No Quick Share QR code is active"),
        Some(Ok(svg)) => static_response("image/svg+xml; charset=utf-8", Body::from(svg)),
        Some(Err(e)) => json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuickSendRequest {
    device_id: String,
    paths: Vec<String>,
}

async fn api_quick_send(
    UrlPath(token): UrlPath<String>,
    State(st): State<AppState>,
    Json(req): Json<QuickSendRequest>,
) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let Some(quick) = st.inner.quick.as_ref() else {
        return quick_unavailable();
    };
    if req.paths.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "Choose at least one file to send");
    }
    if req.paths.len() > MAX_QUICK_SEND_FILES {
        return json_error(
            StatusCode::BAD_REQUEST,
            format!("Too many files for one Quick Share transfer (maximum {MAX_QUICK_SEND_FILES})"),
        );
    }
    if req.device_id.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "Choose a nearby device first");
    }

    let mut specs: Vec<SendFileSpec> = Vec::with_capacity(req.paths.len());
    let mut seen_names: HashSet<String> = HashSet::new();
    for raw in &req.paths {
        let segs = match parse_rel(raw, st.inner.include_hidden) {
            Ok(s) => s,
            Err(e) => return fs_error(e),
        };
        let Some(name) = segs.last().cloned() else {
            return json_error(StatusCode::BAD_REQUEST, "A file path is required");
        };
        let path = match resolve_file(&st.inner.root, &segs).await {
            Ok(p) => p,
            Err(e) => return fs_error(e),
        };
        let size = match tokio::fs::metadata(&path).await {
            Ok(md) if md.is_file() => md.len(),
            Ok(_) => return json_error(StatusCode::NOT_FOUND, "File not found"),
            Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not read file"),
        };
        if !seen_names.insert(name.to_lowercase()) {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!(
                    "Two selected files are both named '{name}'. Rename one or send them separately."
                ),
            );
        }
        specs.push(SendFileSpec {
            rel_path: rel_string(&segs),
            name,
            size,
            abs_path: path,
        });
    }

    match quick.send(&req.device_id, specs).await {
        Ok(state) => Json(state).into_response(),
        Err(QuickErr::BadRequest(m)) => json_error(StatusCode::BAD_REQUEST, m),
        Err(QuickErr::NotFound(m)) => json_error(StatusCode::NOT_FOUND, m),
        Err(QuickErr::Conflict(m)) => json_error(StatusCode::CONFLICT, m),
        Err(QuickErr::Internal(m)) => json_error(StatusCode::INTERNAL_SERVER_ERROR, m),
    }
}

// ---------------------------------------------------------------------------
// API: download + byte ranges
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct DownloadQuery {
    #[serde(default)]
    path: String,
}

#[derive(Debug, PartialEq, Eq)]
enum ByteRange {
    /// No usable Range header: serve the whole file with 200.
    None,
    /// Inclusive byte range `start..=end`.
    Satisfiable { start: u64, end: u64 },
    /// Valid range syntax but nothing to serve: 416.
    Unsatisfiable,
}

fn parse_range(value: Option<&str>, len: u64) -> ByteRange {
    let Some(raw) = value else {
        return ByteRange::None;
    };
    let Some(spec) = raw.strip_prefix("bytes=") else {
        return ByteRange::None;
    };
    if spec.contains(',') {
        // Multi-range responses are not implemented; serving the full file
        // is a valid response and simpler for download managers to handle.
        return ByteRange::None;
    }
    let spec = spec.trim();
    let Some((first, last)) = spec.split_once('-') else {
        return ByteRange::None;
    };
    let first = first.trim();
    let last = last.trim();
    if first.is_empty() {
        // Suffix range: last N bytes.
        let Ok(suffix) = last.parse::<u64>() else {
            return ByteRange::None;
        };
        if suffix == 0 || len == 0 {
            return ByteRange::Unsatisfiable;
        }
        let start = len.saturating_sub(suffix);
        return ByteRange::Satisfiable {
            start,
            end: len - 1,
        };
    }
    let Ok(start) = first.parse::<u64>() else {
        return ByteRange::None;
    };
    let end = if last.is_empty() {
        if len == 0 {
            return ByteRange::Unsatisfiable;
        }
        len - 1
    } else {
        match last.parse::<u64>() {
            Ok(v) => v,
            Err(_) => return ByteRange::None,
        }
    };
    if start >= len {
        return ByteRange::Unsatisfiable;
    }
    if end < start {
        return ByteRange::None;
    }
    ByteRange::Satisfiable {
        start,
        end: end.min(len - 1),
    }
}

fn content_disposition_attachment(name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '(' | ')' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let fallback = fallback.trim();
    let fallback = if fallback.is_empty() {
        "download"
    } else {
        fallback
    };
    let encoded = utf8_percent_encode(name, RFC5987_ENCODE);
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

async fn api_download(
    UrlPath(token): UrlPath<String>,
    State(st): State<AppState>,
    Query(q): Query<DownloadQuery>,
    headers: HeaderMap,
) -> Response {
    if !token_ok(&token, &st.inner.token) {
        return not_found();
    }
    let segs = match parse_rel(&q.path, st.inner.include_hidden) {
        Ok(s) => s,
        Err(e) => return fs_error(e),
    };
    let Some(name) = segs.last().cloned() else {
        return json_error(StatusCode::BAD_REQUEST, "A file path is required");
    };
    let path = match resolve_file(&st.inner.root, &segs).await {
        Ok(p) => p,
        Err(e) => return fs_error(e),
    };
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => {
            return match e.kind() {
                io::ErrorKind::NotFound => json_error(StatusCode::NOT_FOUND, "File not found"),
                io::ErrorKind::PermissionDenied => json_error(
                    StatusCode::FORBIDDEN,
                    "Permission denied while reading File",
                ),
                _ => json_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not read File"),
            }
        }
    };
    let len = match file.metadata().await {
        Ok(md) if md.is_file() => md.len(),
        Ok(_) => return json_error(StatusCode::NOT_FOUND, "File not found"),
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not read File"),
    };

    let range_header = headers.get(RANGE).and_then(|v| v.to_str().ok());
    let byte_range = parse_range(range_header, len);
    let (status, start, end, content_range) = match byte_range {
        ByteRange::None => (StatusCode::OK, 0, len.saturating_sub(1), None),
        ByteRange::Satisfiable { start, end } => (
            StatusCode::PARTIAL_CONTENT,
            start,
            end,
            Some(format!("bytes {start}-{end}/{len}")),
        ),
        ByteRange::Unsatisfiable => {
            let mut res = json_error(
                StatusCode::RANGE_NOT_SATISFIABLE,
                "Requested range not satisfiable",
            );
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{len}")) {
                res.headers_mut().insert(CONTENT_RANGE, v);
            }
            return res;
        }
    };

    let body_len = if len == 0 { 0 } else { end - start + 1 };
    let mut stats_guard = TransferGuard::begin(
        st.inner.stats.clone(),
        next_transfer_id("dl"),
        TransferKind::BrowserDownload,
        name.clone(),
        1,
        Some(body_len),
    );
    let body = if body_len == 0 {
        stats_guard.finish(true);
        Body::empty()
    } else {
        let inner: BoxStream<'static, io::Result<Bytes>> = if byte_range_is_partial(status) {
            if let Err(e) = file.seek(SeekFrom::Start(start)).await {
                let _ = e;
                return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not read File");
            }
            let limited = file.take(body_len);
            Box::pin(ReaderStream::with_capacity(limited, STREAM_CHUNK))
        } else {
            Box::pin(ReaderStream::with_capacity(file, STREAM_CHUNK))
        };
        let stream = futures_util::stream::unfold(
            (inner, stats_guard, 0u64),
            move |(mut inner, mut guard, sent)| async move {
                match inner.next().await {
                    Some(Ok(chunk)) => {
                        let n = chunk.len() as u64;
                        guard.add_bytes(n);
                        let sent = sent + n;
                        if sent >= body_len {
                            guard.finish(true);
                        }
                        Some((Ok(chunk), (inner, guard, sent)))
                    }
                    Some(Err(e)) => {
                        guard.finish(false);
                        Some((Err(e), (inner, guard, sent)))
                    }
                    None => {
                        if sent >= body_len {
                            guard.finish(true);
                        }
                        None
                    }
                }
            },
        );
        Body::from_stream(stream)
    };

    let content_type = mime_guess::from_path(&path)
        .first_or_octet_stream()
        .essence_str()
        .to_owned();
    let mut builder = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, content_type)
        .header(CONTENT_LENGTH, body_len.to_string())
        .header(ACCEPT_RANGES, "bytes")
        .header(CONTENT_DISPOSITION, content_disposition_attachment(&name));
    if let Some(cr) = content_range {
        builder = builder.header(CONTENT_RANGE, cr);
    }
    builder.body(body).unwrap_or_else(|_| {
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not build response",
        )
    })
}

fn byte_range_is_partial(status: StatusCode) -> bool {
    status == StatusCode::PARTIAL_CONTENT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_parsing_covers_common_cases() {
        assert_eq!(parse_range(None, 100), ByteRange::None);
        assert_eq!(parse_range(Some("items=0-1"), 100), ByteRange::None);
        assert_eq!(
            parse_range(Some("bytes=0-9"), 100),
            ByteRange::Satisfiable { start: 0, end: 9 }
        );
        assert_eq!(
            parse_range(Some("bytes=90-"), 100),
            ByteRange::Satisfiable { start: 90, end: 99 }
        );
        assert_eq!(
            parse_range(Some("bytes=90-999"), 100),
            ByteRange::Satisfiable { start: 90, end: 99 }
        );
        assert_eq!(
            parse_range(Some("bytes=-10"), 100),
            ByteRange::Satisfiable { start: 90, end: 99 }
        );
        assert_eq!(
            parse_range(Some("bytes=-500"), 100),
            ByteRange::Satisfiable { start: 0, end: 99 }
        );
        assert_eq!(
            parse_range(Some("bytes=100-"), 100),
            ByteRange::Unsatisfiable
        );
        assert_eq!(parse_range(Some("bytes=-0"), 100), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=0-0"), 0), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=0-1,5-6"), 100), ByteRange::None);
        assert_eq!(parse_range(Some("bytes=9-2"), 100), ByteRange::None);
        assert_eq!(parse_range(Some("bytes=nope"), 100), ByteRange::None);
    }

    #[test]
    fn content_disposition_is_ascii_and_encodes_unicode() {
        let v = content_disposition_attachment("naïve \"report\" 2026.pdf");
        assert!(v.starts_with("attachment; filename=\""));
        assert!(v.contains("filename*=UTF-8''"));
        assert!(v.is_ascii());
        assert!(!v.contains('\n'));
        assert!(
            v.contains("filename*=UTF-8''na%C3%AFve%20%22report%22%202026.pdf"),
            "v was {v}"
        );
    }

    #[test]
    fn token_comparison_requires_exact_match() {
        assert!(token_ok("abc", "abc"));
        assert!(!token_ok("abc", "abd"));
        assert!(!token_ok("ab", "abc"));
        assert!(!token_ok("", ""));
    }

    #[tokio::test]
    async fn copy_exclusive_fallback_copies_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path().join(".lanslice-upload-test.part");
        let candidate = dir.path().join("saved.txt");
        std::fs::write(&temp, b"uploaded bytes").unwrap();

        copy_exclusive(&temp, &candidate).await.unwrap();
        assert_eq!(std::fs::read(&candidate).unwrap(), b"uploaded bytes");
        assert!(temp.is_file(), "caller removes the temp file after commit");

        // An existing destination is never overwritten.
        std::fs::write(&candidate, b"keep me").unwrap();
        std::fs::write(&temp, b"new bytes").unwrap();
        assert!(matches!(
            copy_exclusive(&temp, &candidate).await,
            Err(CopyError::Exists)
        ));
        assert_eq!(std::fs::read(&candidate).unwrap(), b"keep me");

        // Existing symlinks are collisions too.
        #[cfg(unix)]
        {
            let target = dir.path().join("outside.txt");
            let link = dir.path().join("saved-link.txt");
            std::fs::write(&target, b"outside").unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(matches!(
                copy_exclusive(&temp, &link).await,
                Err(CopyError::Exists)
            ));
            assert_eq!(std::fs::read(&target).unwrap(), b"outside");
        }

        // The source is opened before the destination is created, so a
        // missing temp never leaves an empty final file behind.
        let missing = dir.path().join("missing.part");
        let untouched = dir.path().join("never-created.txt");
        let err = copy_exclusive(&missing, &untouched).await.unwrap_err();
        match err {
            CopyError::Io(e) => assert_eq!(e.kind(), io::ErrorKind::NotFound),
            CopyError::Exists => panic!("missing source should not report Exists"),
        }
        assert!(!untouched.exists());
    }

    struct PartialThenFail {
        wrote_partial: bool,
    }

    impl io::Read for PartialThenFail {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.wrote_partial {
                self.wrote_partial = true;
                buf[..7].copy_from_slice(b"partial");
                return Ok(7);
            }
            Err(io::Error::other("simulated copy failure"))
        }
    }

    #[test]
    fn copy_exclusive_stream_removes_destination_on_copy_error() {
        let dir = tempfile::tempdir().unwrap();
        let candidate = dir.path().join("partial.txt");
        // A reader that fails on its second read exercises cleanup after some
        // bytes have already reached the new file.
        let mut reader = PartialThenFail {
            wrote_partial: false,
        };
        let res = copy_exclusive_stream(&mut reader, &candidate);
        assert!(matches!(res, Err(CopyError::Io(_))));
        assert!(!candidate.exists(), "partial destination should be removed");
    }

    #[tokio::test]
    async fn aborted_copy_exclusive_never_leaves_a_truncated_final_file() {
        let dir = tempfile::tempdir().unwrap();
        use std::io::Read;
        use tokio::sync::oneshot;

        struct PausedReader {
            started: Option<oneshot::Sender<()>>,
            resume: std::sync::mpsc::Receiver<()>,
        }
        impl Read for PausedReader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                if let Some(started) = self.started.take() {
                    started.send(()).unwrap();
                    self.resume
                        .recv_timeout(std::time::Duration::from_secs(5))
                        .unwrap();
                }
                Ok(0)
            }
        }

        let candidate = dir.path().join("final.bin");
        let target = candidate.clone();
        let (started, ready) = oneshot::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let (finished, done) = oneshot::channel();
        let task = tokio::spawn(run_copy(move || {
            let pause = PausedReader {
                started: Some(started),
                resume: wait,
            };
            let reader = Read::chain(b"first".as_slice(), pause).chain(b"last".as_slice());
            copy_exclusive_stream(reader, &target)?;
            finished.send(()).unwrap();
            Ok(())
        }));
        ready.await.unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        resume.send(()).unwrap();
        done.await.unwrap();
        assert_eq!(std::fs::read(candidate).unwrap(), b"firstlast");
    }
}
