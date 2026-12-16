//! Path validation, safe filesystem resolution and directory listing.
//!
//! Everything the browser can reach is addressed by a validated relative path
//! made of `/`-separated names. No absolute paths, no `..`, no backslashes, no
//! symlinks, no special files, and (by default) no dotfiles. Reserved
//! `.lanslice-*` names are always hidden because they are upload temp files.

use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use axum::http::StatusCode;
use serde::Serialize;

use crate::util::random_hex;

pub const MAX_LIST_ENTRIES: usize = 5000;
const MAX_SEGMENT_BYTES: usize = 255;
const RESERVED_PREFIX: &str = ".lanslice-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    BadRequest(String),
    Forbidden(String),
    NotFound(String),
    Internal(String),
}

impl FsError {
    pub fn status(&self) -> StatusCode {
        match self {
            FsError::BadRequest(_) => StatusCode::BAD_REQUEST,
            FsError::Forbidden(_) => StatusCode::FORBIDDEN,
            FsError::NotFound(_) => StatusCode::NOT_FOUND,
            FsError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            FsError::BadRequest(m)
            | FsError::Forbidden(m)
            | FsError::NotFound(m)
            | FsError::Internal(m) => m,
        }
    }
}

fn bad(msg: impl Into<String>) -> FsError {
    FsError::BadRequest(msg.into())
}

fn forbidden(msg: impl Into<String>) -> FsError {
    FsError::Forbidden(msg.into())
}

fn not_found(msg: impl Into<String>) -> FsError {
    FsError::NotFound(msg.into())
}

fn internal(msg: impl Into<String>) -> FsError {
    FsError::Internal(msg.into())
}

/// Validate one path segment (a single file or folder name).
pub fn validate_segment(seg: &str, include_hidden: bool) -> Result<(), FsError> {
    if seg.is_empty() {
        return Err(bad("Path contains an empty name"));
    }
    if seg.len() > MAX_SEGMENT_BYTES {
        return Err(bad("A name in the path is too long"));
    }
    if seg == "." || seg == ".." {
        return Err(bad("Path traversal is not allowed"));
    }
    if seg
        .chars()
        .any(|c| c.is_control() || c == '/' || c == '\\' || c == '\0')
    {
        return Err(bad("Names cannot contain slashes or control characters"));
    }
    let lower = seg.to_ascii_lowercase();
    if lower.starts_with(RESERVED_PREFIX) {
        return Err(forbidden("That name is reserved for lanslice"));
    }
    if !include_hidden && seg.starts_with('.') {
        return Err(forbidden("Hidden files and folders are not shared"));
    }

    #[cfg(windows)]
    {
        if seg
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
            || seg.ends_with('.')
            || seg.ends_with(' ')
        {
            return Err(bad("That name is not valid on Windows"));
        }
        let stem = seg
            .split('.')
            .next()
            .unwrap_or(seg)
            .trim_end()
            .to_ascii_uppercase();
        let reserved_device = matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        );
        if reserved_device {
            return Err(bad("That name is reserved on Windows"));
        }
    }

    Ok(())
}

/// Parse a `/`-separated relative path from the browser. `""` is the root.
pub fn parse_rel(raw: &str, include_hidden: bool) -> Result<Vec<String>, FsError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    if raw.starts_with('/') {
        return Err(bad("Path must be relative"));
    }
    if raw.ends_with('/') {
        return Err(bad("Path contains an empty name"));
    }
    let mut segs = Vec::new();
    for seg in raw.split('/') {
        validate_segment(seg, include_hidden)?;
        segs.push(seg.to_owned());
    }
    Ok(segs)
}

/// Join validated segments for JSON / logs.
pub fn rel_string(segs: &[String]) -> String {
    segs.join("/")
}

fn map_access_io(e: io::Error, what: &str) -> FsError {
    match e.kind() {
        io::ErrorKind::NotFound => not_found(format!("{what} not found")),
        io::ErrorKind::PermissionDenied => {
            forbidden(format!("Permission denied while reading {what}"))
        }
        _ => internal(format!("Could not read {what}")),
    }
}

fn map_write_io(e: io::Error) -> FsError {
    // ENAMETOOLONG on Unix, ERROR_FILENAME_EXCED_RANGE on Windows. Checked by
    // raw code because `ErrorKind::InvalidFilename` is not stable everywhere.
    #[cfg(unix)]
    let name_too_long = e.raw_os_error() == Some(36);
    #[cfg(windows)]
    let name_too_long = e.raw_os_error() == Some(206);
    #[cfg(not(any(unix, windows)))]
    let name_too_long = false;

    match e.kind() {
        io::ErrorKind::PermissionDenied => forbidden("The shared folder is not writable"),
        io::ErrorKind::InvalidInput => bad("That name is not valid on this system"),
        _ if name_too_long => bad("That name is too long for this filesystem"),
        _ => internal("Could not write to the shared folder"),
    }
}

async fn walk_dirs(root: &Path, dirs: &[String]) -> Result<PathBuf, FsError> {
    let mut cur = root.to_path_buf();
    for seg in dirs {
        cur.push(seg);
        let md = tokio::fs::symlink_metadata(&cur)
            .await
            .map_err(|e| map_access_io(e, "Folder"))?;
        // Never follow symlinks and never serve anything that is not a dir.
        if md.file_type().is_symlink() || !md.is_dir() {
            return Err(not_found("Folder not found"));
        }
    }
    Ok(cur)
}

/// Resolve a validated relative folder path under the canonical root.
pub async fn resolve_dir(root: &Path, segs: &[String]) -> Result<PathBuf, FsError> {
    walk_dirs(root, segs).await
}

/// Resolve a validated relative file path under the canonical root.
pub async fn resolve_file(root: &Path, segs: &[String]) -> Result<PathBuf, FsError> {
    let Some((name, dirs)) = segs.split_last() else {
        return Err(bad("A file path is required"));
    };
    let dir = walk_dirs(root, dirs).await?;
    let path = dir.join(name);
    let md = tokio::fs::symlink_metadata(&path)
        .await
        .map_err(|e| map_access_io(e, "File"))?;
    if md.file_type().is_symlink() || !md.is_file() {
        return Err(not_found("File not found"));
    }
    Ok(path)
}

/// Resolve (and create, if needed) the parent folder for an upload. Every
/// existing component must be a real directory, never a symlink.
pub async fn ensure_upload_dir(root: &Path, dirs: &[String]) -> Result<PathBuf, FsError> {
    let mut cur = root.to_path_buf();
    for seg in dirs {
        cur.push(seg);
        match tokio::fs::symlink_metadata(&cur).await {
            Ok(md) => {
                if md.file_type().is_symlink() {
                    return Err(forbidden("Cannot upload through a symbolic link"));
                }
                if !md.is_dir() {
                    return Err(bad(format!("'{seg}' exists and is not a folder")));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                match tokio::fs::create_dir(&cur).await {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        let md = tokio::fs::symlink_metadata(&cur)
                            .await
                            .map_err(|e| map_access_io(e, "Folder"))?;
                        if md.file_type().is_symlink() {
                            return Err(forbidden("Cannot upload through a symbolic link"));
                        }
                        if !md.is_dir() {
                            return Err(bad(format!("'{seg}' exists and is not a folder")));
                        }
                    }
                    Err(e) => return Err(map_write_io(e)),
                }
            }
            Err(e) => return Err(map_access_io(e, "Folder")),
        }
    }
    Ok(cur)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// `"dir"` or `"file"`.
    pub kind: &'static str,
    pub size: u64,
    pub modified: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub file_count: u64,
    pub dir_count: u64,
    pub total_size: u64,
    pub truncated: bool,
}

fn modified_ms(md: &std::fs::Metadata) -> Option<u64> {
    md.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

/// Read one directory. Entries that cannot be addressed safely (non-UTF-8
/// names, hidden, reserved, symlinks, special files) are omitted.
pub async fn list_dir(dir: &Path, include_hidden: bool) -> Result<Listing, FsError> {
    let mut rd = tokio::fs::read_dir(dir)
        .await
        .map_err(|e| map_access_io(e, "Folder"))?;
    let mut entries: Vec<Entry> = Vec::new();
    let mut truncated = false;

    loop {
        let next = match rd.next_entry().await {
            Ok(v) => v,
            Err(e) => return Err(map_access_io(e, "Folder")),
        };
        let Some(dirent) = next else { break };
        let name_os = dirent.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if validate_segment(name, include_hidden).is_err() {
            continue;
        }
        let md = match tokio::fs::symlink_metadata(dirent.path()).await {
            Ok(md) => md,
            Err(_) => continue,
        };
        if md.file_type().is_symlink() {
            continue;
        }
        let kind = if md.is_dir() {
            "dir"
        } else if md.is_file() {
            "file"
        } else {
            continue;
        };
        if entries.len() >= MAX_LIST_ENTRIES {
            truncated = true;
            break;
        }
        entries.push(Entry {
            name: name.to_owned(),
            kind,
            size: if kind == "file" { md.len() } else { 0 },
            modified: modified_ms(&md),
        });
    }

    entries.sort_by(|a, b| {
        (b.kind == "dir")
            .cmp(&(a.kind == "dir"))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    let file_count = entries.iter().filter(|e| e.kind == "file").count() as u64;
    let dir_count = entries.iter().filter(|e| e.kind == "dir").count() as u64;
    let total_size = entries
        .iter()
        .filter(|e| e.kind == "file")
        .map(|e| e.size)
        .sum();

    Ok(Listing {
        entries,
        file_count,
        dir_count,
        total_size,
        truncated,
    })
}

/// Build the `n`-th collision-free variant of a filename:
/// `n == 0` → `name`, `n == 1` → `name (1).ext`, … Keeps extensions (the part
/// after the last dot) and respects the 255-byte component limit.
pub fn unique_name(name: &str, n: u64) -> String {
    if n == 0 {
        return name.to_string();
    }
    let suffix = format!(" ({n})");
    let (stem, ext) = match name.rfind('.') {
        Some(idx) if idx > 0 && name.len() - idx <= 24 => (&name[..idx], &name[idx..]),
        _ => (name, ""),
    };
    let budget = MAX_SEGMENT_BYTES.saturating_sub(suffix.len() + ext.len());
    let mut end = budget.min(stem.len());
    while end > 0 && !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}{}", &stem[..end], suffix, ext)
}

/// Create a new, empty temp file in `dir` for an in-progress upload. The
/// returned guard removes the file on drop unless disarmed.
pub async fn create_temp_upload(dir: &Path) -> Result<(PathBuf, TempUploadGuard), FsError> {
    for _ in 0..8 {
        let nonce =
            random_hex(8).map_err(|_| internal("Could not generate a temporary file name"))?;
        let path = dir.join(format!("{RESERVED_PREFIX}upload-{nonce}.part"));
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await
        {
            Ok(file) => {
                drop(file);
                return Ok((path.clone(), TempUploadGuard { path, armed: true }));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(map_write_io(e)),
        }
    }
    Err(internal("Could not allocate a temporary upload file"))
}

/// Deletes an in-progress upload when dropped. Armed until the upload has been
/// committed to its final name. `std::fs::remove_file` is intentional: it is
/// safe in `Drop`, and the temp file is in the same directory we were writing.
pub struct TempUploadGuard {
    path: PathBuf,
    armed: bool,
}

impl TempUploadGuard {
    pub fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempUploadGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        for bad_path in [
            "../etc/passwd",
            "/etc/passwd",
            "a/../b",
            "a//b",
            "a/",
            "a\\b",
        ] {
            let res = parse_rel(bad_path, false);
            assert!(res.is_err(), "should reject {bad_path:?}: {res:?}");
        }
        assert!(parse_rel("", false).unwrap().is_empty());
        assert_eq!(parse_rel("photos/2026/a.jpg", false).unwrap().len(), 3);
    }

    #[test]
    fn hidden_and_reserved_segments_are_blocked() {
        assert!(parse_rel(".env", false).is_err());
        assert!(parse_rel("dir/.git/config", false).is_err());
        assert!(parse_rel(".env", true).is_ok());
        assert!(parse_rel(".lanslice-upload-abc.part", true).is_err());
        assert!(parse_rel("dir/.lanslice-upload-abc.part", true).is_err());
        assert!(parse_rel("ok/.lanslice-tmp", false).is_err());
    }

    #[test]
    fn weird_names_are_rejected() {
        assert!(parse_rel("a\0b", false).is_err());
        assert!(parse_rel("a\nb", false).is_err());
        assert!(parse_rel("a".repeat(256).as_str(), false).is_err());
        assert!(validate_segment("name with spaces.txt", false).is_ok());
        assert!(validate_segment("naïve-日本語.pdf", false).is_ok());
        assert!(validate_segment("..hidden", false).is_err());
        assert!(validate_segment("..hidden", true).is_ok());
    }

    #[test]
    fn unique_names_keep_extension_and_fit_limit() {
        assert_eq!(unique_name("photo.jpg", 0), "photo.jpg");
        assert_eq!(unique_name("photo.jpg", 1), "photo (1).jpg");
        assert_eq!(unique_name("archive.tar.gz", 2), "archive.tar (2).gz");
        assert_eq!(unique_name("README", 1), "README (1)");
        assert_eq!(unique_name(".env", 1), ".env (1)");
        let long = format!("{}.txt", "a".repeat(251));
        let renamed = unique_name(&long, 12);
        assert!(renamed.len() <= 255, "len {}", renamed.len());
        assert!(renamed.ends_with(" (12).txt"));
    }

    #[tokio::test]
    async fn walk_rejects_symlinks_and_non_dirs() {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().canonicalize().unwrap();
        std::fs::write(root.join("file.txt"), b"hi").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", root.join("link")).unwrap();
            std::os::unix::fs::symlink(root.join("file.txt"), root.join("filelink.txt")).unwrap();
        }
        let segs = parse_rel("link/passwd", false).unwrap();
        assert!(matches!(
            resolve_file(&root, &segs).await,
            Err(FsError::NotFound(_))
        ));
        let segs = parse_rel("file.txt", false).unwrap();
        assert!(matches!(
            resolve_dir(&root, &segs).await,
            Err(FsError::NotFound(_))
        ));
        #[cfg(unix)]
        {
            let segs = parse_rel("filelink.txt", false).unwrap();
            assert!(matches!(
                resolve_file(&root, &segs).await,
                Err(FsError::NotFound(_))
            ));
        }
        let segs = parse_rel("file.txt", false).unwrap();
        assert!(resolve_file(&root, &segs).await.is_ok());
    }
}
