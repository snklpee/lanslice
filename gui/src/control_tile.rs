//! Bridge to the sandboxed Control Center tile extension (macOS 26+).
//!
//! The extension may only touch `<config dir>/control`:
//!   state    written here:  `on`, `off` or `locked`
//!   request  written there: `on` or `off`, taken and deleted here
//!
//! Everything is inert in tests, headless runs, on other platforms and when
//! the app bundle does not contain the extension.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// Requests older than this are ignored.
pub const REQUEST_MAX_AGE: Duration = Duration::from_secs(15);
/// A request must be strictly shorter than this many bytes.
const REQUEST_MAX_BYTES: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileState {
    On,
    Off,
    Locked,
}

impl TileState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Locked => "locked",
        }
    }
}

fn control_folder() -> Option<PathBuf> {
    crate::settings::config_path()?
        .parent()
        .map(|dir| dir.join("control"))
}

#[cfg(target_os = "macos")]
fn bundle_has_control_extension() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(contents) = exe.parent().and_then(Path::parent) else {
        return false;
    };
    contents.join("PlugIns/LansliceControl.appex").is_dir()
}

#[cfg(not(target_os = "macos"))]
fn bundle_has_control_extension() -> bool {
    false
}

fn active() -> bool {
    !cfg!(test) && !rune::is_headless() && bundle_has_control_extension()
}

static LAST_PUBLISHED: Mutex<Vec<(PathBuf, TileState)>> = Mutex::new(Vec::new());

/// Publish the tile state, writing only when it differs from the last state
/// published by this process. Asks the system to redraw the tile afterwards.
pub fn publish(state: TileState) {
    if !active() {
        return;
    }
    let Some(folder) = control_folder() else {
        return;
    };
    publish_in(&folder, state, true);
}

/// Publish a state that changed because of a tile request. The tile already
/// reads its state again, so no redraw helper is needed.
pub fn publish_from_request(state: TileState) {
    if !active() {
        return;
    }
    let Some(folder) = control_folder() else {
        return;
    };
    publish_in(&folder, state, false);
}

fn publish_in(folder: &Path, state: TileState, reload: bool) -> bool {
    {
        let last = lock_last();
        if last
            .iter()
            .any(|(dir, value)| dir == folder && *value == state)
        {
            return false;
        }
    }
    if write_state(folder, state).is_err() {
        return false;
    }
    {
        let mut last = lock_last();
        if let Some(entry) = last.iter_mut().find(|(dir, _)| dir == folder) {
            entry.1 = state;
        } else {
            last.push((folder.to_path_buf(), state));
        }
    }
    if reload {
        request_reload();
    }
    true
}

/// Write `off` synchronously when the app quits, and redraw the tile. The helper
/// outlives this process, so it is not waited for.
pub fn clear() {
    if !active() {
        return;
    }
    let Some(folder) = control_folder() else {
        return;
    };
    if write_state(&folder, TileState::Off).is_err() {
        return;
    }
    let mut last = lock_last();
    if let Some(entry) = last.iter_mut().find(|(dir, _)| dir == &folder) {
        entry.1 = TileState::Off;
    } else {
        last.push((folder, TileState::Off));
    }
    drop(last);
    if let Some(helper) = reload_helper() {
        let _ = Command::new(helper)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

fn lock_last() -> std::sync::MutexGuard<'static, Vec<(PathBuf, TileState)>> {
    LAST_PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_state(folder: &Path, state: TileState) -> std::io::Result<()> {
    ensure_folder(folder)?;
    let tmp = folder.join("state.tmp");
    let target = folder.join("state");
    std::fs::write(&tmp, state.as_str())?;
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn ensure_folder(folder: &Path) -> std::io::Result<()> {
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(folder) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
                    return Err(e);
                }
                let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700));
            }
            Err(e) => return Err(e),
        }
    }
    #[cfg(not(unix))]
    {
        match std::fs::create_dir(folder) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
                    return Err(e);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Read and consume a pending tile request. A present request file is always
/// deleted, valid or not.
pub fn take_request() -> Option<bool> {
    if !active() {
        return None;
    }
    let folder = control_folder()?;
    take_request_from(&folder, REQUEST_MAX_AGE, SystemTime::now())
}

fn take_request_from(folder: &Path, max_age: Duration, now: SystemTime) -> Option<bool> {
    let path = folder.join("request");
    let meta = std::fs::symlink_metadata(&path).ok()?;
    let result = parse_request(&path, &meta, max_age, now);
    if meta.file_type().is_dir() {
        let _ = std::fs::remove_dir_all(&path);
    } else {
        let _ = std::fs::remove_file(&path);
    }
    result
}

fn parse_request(
    path: &Path,
    meta: &std::fs::Metadata,
    max_age: Duration,
    now: SystemTime,
) -> Option<bool> {
    if !meta.file_type().is_file() {
        return None;
    }
    if meta.len() >= REQUEST_MAX_BYTES {
        return None;
    }
    let modified = meta.modified().ok()?;
    let age = now.duration_since(modified).ok()?;
    if age >= max_age {
        return None;
    }
    let bytes = read_request_bytes(path).ok()?;
    if bytes.len() as u64 >= REQUEST_MAX_BYTES {
        return None;
    }
    match std::str::from_utf8(&bytes).ok()?.trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn read_request_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        let mut bytes = Vec::new();
        file.take(REQUEST_MAX_BYTES + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    #[cfg(not(unix))]
    {
        let mut file = std::fs::File::open(path)?;
        let mut bytes = Vec::new();
        file.take(REQUEST_MAX_BYTES + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

/// Listen for the extension's notification. The notification carries no data;
/// it only says to call [`take_request`]. Keep alive for the process lifetime.
pub fn observe(f: impl Fn() + 'static) {
    if !active() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        use block2::RcBlock;
        use core::ptr::NonNull;
        use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSString};

        let Some(bundle_id) = crate::platform::main_bundle_id() else {
            return;
        };
        let name = NSString::from_str(&format!("{bundle_id}.control-request"));
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| f());
        let block_ref: &block2::DynBlock<dyn Fn(NonNull<NSNotification>)> = &block;
        let center = NSDistributedNotificationCenter::defaultCenter();
        // SAFETY: observing on the main thread with a nil queue, matching
        // `platform::on_launch`; the returned token is leaked so the center
        // keeps the observer and block alive.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(&name), None, None, block_ref)
        };
        std::mem::forget(token);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = f;
    }
}

struct ReloadQueue {
    pending: bool,
    running: bool,
    helper: Option<PathBuf>,
}

static RELOAD: Mutex<ReloadQueue> = Mutex::new(ReloadQueue {
    pending: false,
    running: false,
    helper: None,
});

fn reload_helper() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().ok()?;
        let helper = exe.parent()?.join("lanslice-tile-reload");
        helper.is_file().then_some(helper)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn lock_reload() -> std::sync::MutexGuard<'static, ReloadQueue> {
    RELOAD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Run the redraw helper off the UI thread, coalescing quick changes while one
/// run is in flight. The last queued state always gets a run.
fn request_reload() {
    if cfg!(test) {
        return;
    }
    let Some(helper) = reload_helper() else {
        return;
    };
    {
        let mut queue = lock_reload();
        queue.pending = true;
        queue.helper = Some(helper);
        if queue.running {
            return;
        }
        queue.running = true;
    }
    let spawned = std::thread::Builder::new()
        .name("lanslice-tile-reload".to_string())
        .spawn(|| loop {
            let helper = {
                let mut queue = lock_reload();
                if !queue.pending {
                    queue.running = false;
                    break;
                }
                queue.pending = false;
                queue.helper.clone()
            };
            if let Some(helper) = helper {
                let _ = Command::new(helper)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        });
    if spawned.is_err() {
        let mut queue = lock_reload();
        queue.running = false;
        queue.pending = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh_time() -> SystemTime {
        SystemTime::now() + Duration::from_millis(50)
    }

    fn write_request(folder: &Path, bytes: &[u8]) -> PathBuf {
        let path = folder.join("request");
        std::fs::write(&path, bytes).expect("write request");
        path
    }

    #[test]
    fn request_accepts_exact_trimmed_on_and_off_and_always_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_request(dir.path(), b"  on\n");
        assert_eq!(
            take_request_from(dir.path(), REQUEST_MAX_AGE, fresh_time()),
            Some(true)
        );
        assert!(!path.exists(), "valid request is deleted");

        write_request(dir.path(), b"off");
        assert_eq!(
            take_request_from(dir.path(), REQUEST_MAX_AGE, fresh_time()),
            Some(false)
        );
        assert!(!path.exists());

        // Second read finds nothing.
        assert_eq!(
            take_request_from(dir.path(), REQUEST_MAX_AGE, fresh_time()),
            None
        );
    }

    #[test]
    fn request_rejects_stale_junk_oversized_and_symlink_and_deletes_them() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();

        // Stale: 16 s old at read time.
        write_request(folder, b"on");
        let later = SystemTime::now() + Duration::from_secs(16);
        assert_eq!(take_request_from(folder, REQUEST_MAX_AGE, later), None);
        assert!(!folder.join("request").exists());

        // Junk and wrong case.
        for junk in [b"maybe".as_slice(), b"ON", b"on off", b""] {
            write_request(folder, junk);
            assert_eq!(
                take_request_from(folder, REQUEST_MAX_AGE, fresh_time()),
                None
            );
            assert!(!folder.join("request").exists());
        }

        // Oversized: 16 bytes even though the trimmed text is "on".
        write_request(folder, b"on              ");
        assert_eq!(folder.join("request").metadata().unwrap().len(), 16);
        assert_eq!(
            take_request_from(folder, REQUEST_MAX_AGE, fresh_time()),
            None
        );
        assert!(!folder.join("request").exists());

        // Symlink to a valid file is refused and removed, target survives.
        #[cfg(unix)]
        {
            let target = folder.join("target");
            std::fs::write(&target, b"on").unwrap();
            let link = folder.join("request");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(
                take_request_from(folder, REQUEST_MAX_AGE, fresh_time()),
                None
            );
            assert!(std::fs::symlink_metadata(&link).is_err());
            assert!(target.exists());
        }
    }

    #[test]
    fn publish_writes_only_on_change_and_exact_state() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("control");
        assert!(publish_in(&folder, TileState::On, false));
        assert_eq!(std::fs::read_to_string(folder.join("state")).unwrap(), "on");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        // Same state again does not overwrite the file.
        std::fs::write(folder.join("state"), b"marker").unwrap();
        assert!(!publish_in(&folder, TileState::On, false));
        assert_eq!(
            std::fs::read_to_string(folder.join("state")).unwrap(),
            "marker"
        );

        // A change writes the exact new value.
        assert!(publish_in(&folder, TileState::Locked, false));
        assert_eq!(
            std::fs::read_to_string(folder.join("state")).unwrap(),
            "locked"
        );
        assert!(publish_in(&folder, TileState::Off, false));
        assert_eq!(
            std::fs::read_to_string(folder.join("state")).unwrap(),
            "off"
        );
        // No temp file left behind.
        assert!(!folder.join("state.tmp").exists());
    }

    #[test]
    fn public_api_is_inert_in_tests() {
        publish(TileState::On);
        publish_from_request(TileState::Off);
        assert_eq!(take_request(), None);
        observe(|| {});
        clear();
    }
}
