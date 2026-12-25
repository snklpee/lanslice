//! Install or update Lanslice when it is launched from a mounted disk image.
//!
//! macOS only: when the running `.app` is on a read-only disk image (or was
//! translocated), offer to put a verified copy in Applications, quitting any
//! older running copy first. Nothing here uses the network.

/// What the rest of `main` should do after the updater ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Start the app normally (we are not running from a disk image).
    Continue,
    /// The updater handled the launch; exit without starting this copy.
    Exit,
}

#[cfg(not(target_os = "macos"))]
pub fn run() -> Outcome {
    Outcome::Continue
}

#[cfg(target_os = "macos")]
pub fn run() -> Outcome {
    mac::run()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cmp::Ordering;
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::fs;
    use std::io;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSString;

    use super::Outcome;

    const QUIT_WAIT: Duration = Duration::from_secs(15);
    const EJECT_SCRIPT: &str = r#"i=0
while kill -0 "$1" 2>/dev/null && [ "$i" -lt 300 ]; do
  sleep 0.1
  i=$((i + 1))
done
/usr/bin/hdiutil detach -quiet "$2" >/dev/null 2>&1
exit 0
"#;

    pub(super) fn run() -> Outcome {
        let Ok(exe) = std::env::current_exe() else {
            return Outcome::Continue;
        };
        let Some(source) = bundle_from_exe(&exe) else {
            return Outcome::Continue;
        };
        let read_only = is_read_only_fs(&source);
        if !should_offer_update(&source, read_only) {
            return Outcome::Continue;
        }
        match offer_update(&source) {
            Ok(()) => Outcome::Exit,
            Err(message) => {
                show_alert("Lanslice could not be updated", &message, &["OK"]);
                Outcome::Exit
            }
        }
    }

    // -----------------------------------------------------------------------
    // Pure decisions and version order
    // -----------------------------------------------------------------------

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Version {
        major: u64,
        minor: u64,
        patch: u64,
        pre: Vec<String>,
    }

    fn parse_version(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.split('+').next()?;
        let (core, pre_text) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let mut parts = core.split('.');
        let major = parse_number(parts.next()?)?;
        let minor = parse_number(parts.next()?)?;
        let patch = parse_number(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        let mut pre = Vec::new();
        if let Some(pre_text) = pre_text {
            if pre_text.is_empty() {
                return None;
            }
            for id in pre_text.split('.') {
                if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    return None;
                }
                if id.bytes().all(|b| b.is_ascii_digit()) {
                    parse_number(id)?;
                }
                pre.push(id.to_string());
            }
        }
        Some(Version {
            major,
            minor,
            patch,
            pre,
        })
    }

    fn parse_number(text: &str) -> Option<u64> {
        if text.is_empty()
            || !text.bytes().all(|b| b.is_ascii_digit())
            || (text.len() > 1 && text.starts_with('0'))
        {
            return None;
        }
        text.parse().ok()
    }

    fn cmp_pre_id(a: &str, b: &str) -> Ordering {
        let a_num = a.bytes().all(|c| c.is_ascii_digit());
        let b_num = b.bytes().all(|c| c.is_ascii_digit());
        match (a_num, b_num) {
            (true, true) => {
                let a = a.parse::<u64>().unwrap_or(u64::MAX);
                let b = b.parse::<u64>().unwrap_or(u64::MAX);
                a.cmp(&b)
            }
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a.cmp(b),
        }
    }

    fn cmp_version(a: &Version, b: &Version) -> Ordering {
        (a.major, a.minor, a.patch)
            .cmp(&(b.major, b.minor, b.patch))
            .then_with(|| match (a.pre.is_empty(), b.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (x, y) in a.pre.iter().zip(b.pre.iter()) {
                        let order = cmp_pre_id(x, y);
                        if order != Ordering::Equal {
                            return order;
                        }
                    }
                    a.pre.len().cmp(&b.pre.len())
                }
            })
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Offer {
        Install,
        Update,
        Same,
        Newer,
    }

    fn choose_offer(installed: Option<&Version>, source: &Version) -> Offer {
        match installed {
            None => Offer::Install,
            Some(installed) => match cmp_version(source, installed) {
                Ordering::Greater => Offer::Update,
                Ordering::Equal => Offer::Same,
                Ordering::Less => Offer::Newer,
            },
        }
    }

    fn under_volumes(path: &Path) -> bool {
        path.starts_with("/Volumes")
    }

    fn is_translocated(path: &Path) -> bool {
        path.as_os_str()
            .as_bytes()
            .windows(b"/AppTranslocation/".len())
            .any(|w| w == b"/AppTranslocation/")
    }

    fn should_offer_update(path: &Path, read_only: bool) -> bool {
        if is_translocated(path) {
            return true;
        }
        under_volumes(path) && read_only
    }

    fn bundle_from_exe(exe: &Path) -> Option<PathBuf> {
        let macos = exe.parent()?;
        if macos.file_name()? != "MacOS" {
            return None;
        }
        let contents = macos.parent()?;
        if contents.file_name()? != "Contents" {
            return None;
        }
        let bundle = contents.parent()?;
        if bundle.extension()? != "app" {
            return None;
        }
        Some(bundle.to_path_buf())
    }

    fn exists_entry(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    fn choose_target(app_name: &OsStr, applications: &Path, user_applications: &Path) -> PathBuf {
        let global = applications.join(app_name);
        if exists_entry(&global) {
            return global;
        }
        let user = user_applications.join(app_name);
        if exists_entry(&user) {
            return user;
        }
        global
    }

    #[derive(Debug, Clone)]
    struct BundleInfo {
        id: String,
        version_text: String,
        version: Version,
    }

    fn plist_value(plist: &Path, key: &str) -> Result<String, String> {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(plist)
            .stdin(Stdio::null())
            .output()
            .map_err(|_| "Could not read the app's Info.plist.".to_string())?;
        if !out.status.success() {
            return Err(format!("The app's Info.plist has no {key}."));
        }
        let text = String::from_utf8(out.stdout)
            .map_err(|_| "The app's Info.plist is not text.".to_string())?;
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err(format!("The app's Info.plist has an empty {key}."));
        }
        Ok(text)
    }

    fn read_bundle_info(bundle: &Path) -> Result<BundleInfo, String> {
        let plist = bundle.join("Contents").join("Info.plist");
        if !plist.is_file() {
            return Err("The app has no Info.plist.".to_string());
        }
        let id = plist_value(&plist, "CFBundleIdentifier")?;
        let version_text = plist_value(&plist, "LansliceVersion")?;
        let version = parse_version(&version_text)
            .ok_or_else(|| "The app has no valid version.".to_string())?;
        Ok(BundleInfo {
            id,
            version_text,
            version,
        })
    }

    fn inspect_target(target: &Path, source_id: &str) -> Result<Option<BundleInfo>, String> {
        match fs::symlink_metadata(target) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("The installed Lanslice could not be read.".to_string()),
            Ok(md) => {
                let ft = md.file_type();
                if ft.is_symlink() || !ft.is_dir() {
                    return Err("The installed Lanslice is not a normal app folder.".to_string());
                }
            }
        }
        let info = read_bundle_info(target)
            .map_err(|_| "The installed Lanslice is not a valid app.".to_string())?;
        if info.id != source_id {
            return Err("The installed Lanslice has a different bundle identifier.".to_string());
        }
        Ok(Some(info))
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Prompt {
        message: String,
        informative: String,
        buttons: Vec<&'static str>,
    }

    fn prompt_for(offer: Offer, installed: Option<&str>, source: &str) -> Prompt {
        match offer {
            Offer::Install => Prompt {
                message: "Install Lanslice?".to_string(),
                informative: format!("Version {source} will be added to Applications."),
                buttons: vec!["Install", "Cancel"],
            },
            Offer::Update => Prompt {
                message: "Update Lanslice?".to_string(),
                informative: format!(
                    "Version {} will be replaced by {}. Your settings stay as they are. Any transfer in progress will stop.",
                    installed.unwrap_or(""),
                    source
                ),
                buttons: vec!["Update", "Cancel"],
            },
            Offer::Same => Prompt {
                message: format!("Lanslice {source} is already installed"),
                informative: "Open the installed copy, or reinstall this version.".to_string(),
                buttons: vec!["Open", "Reinstall", "Cancel"],
            },
            Offer::Newer => Prompt {
                message: "A newer version is installed".to_string(),
                informative: format!(
                    "Version {} is installed; this disk image has version {source}.",
                    installed.unwrap_or("")
                ),
                buttons: vec!["Open Installed", "Replace Anyway", "Cancel"],
            },
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum PromptChoice {
        Proceed,
        OpenInstalled,
        Cancel,
    }

    fn choice_for(offer: Offer, button: Option<usize>) -> PromptChoice {
        match (offer, button) {
            (Offer::Install | Offer::Update, Some(0)) => PromptChoice::Proceed,
            (Offer::Same, Some(0)) | (Offer::Newer, Some(0)) => PromptChoice::OpenInstalled,
            (Offer::Same, Some(1)) | (Offer::Newer, Some(1)) => PromptChoice::Proceed,
            _ => PromptChoice::Cancel,
        }
    }

    fn mount_point_for(path: &Path) -> Option<PathBuf> {
        let dev = fs::metadata(path).ok()?.dev();
        let mut mount = path;
        for ancestor in path.ancestors().skip(1) {
            match fs::metadata(ancestor) {
                Ok(md) if md.dev() == dev => mount = ancestor,
                _ => break,
            }
        }
        if mount == Path::new("/") {
            None
        } else {
            Some(mount.to_path_buf())
        }
    }

    fn is_read_only_fs(path: &Path) -> bool {
        let Ok(path_c) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let mut buf: libc::statfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statfs(path_c.as_ptr(), &mut buf) };
        rc == 0 && (buf.f_flags & libc::MNT_RDONLY as u32) != 0
    }

    // -----------------------------------------------------------------------
    // Staging, swap and rollback
    // -----------------------------------------------------------------------

    /// A hidden, private directory beside the target, removed on drop unless
    /// disarmed (after a successful swap, or when a backup must be kept).
    struct Staging {
        path: PathBuf,
        keep: bool,
    }

    impl Drop for Staging {
        fn drop(&mut self) {
            if !self.keep {
                let _ = fs::remove_dir_all(&self.path);
            }
        }
    }

    fn create_staging(parent: &Path) -> Result<Staging, String> {
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for attempt in 0..100u32 {
            let name = OsString::from(format!(".lanslice-staging-{pid}-{nanos}-{attempt}"));
            let path = parent.join(name);
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Staging { path, keep: false });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    return Err(permission_message());
                }
                Err(_) => {
                    return Err(
                        "Could not create a temporary folder beside Applications.".to_string()
                    )
                }
            }
        }
        Err("Could not create a temporary folder beside Applications.".to_string())
    }

    fn permission_message() -> String {
        "The Applications folder is not writable; drag Lanslice from the disk image into Applications instead.".to_string()
    }

    fn copy_verified(
        source: &Path,
        source_info: &BundleInfo,
        staging: &Path,
        app_name: &OsStr,
    ) -> Result<PathBuf, String> {
        let dest = staging.join(app_name);
        let status = Command::new("/usr/bin/ditto")
            .arg(source)
            .arg(&dest)
            .status()
            .map_err(|_| "Could not copy Lanslice into place.".to_string())?;
        if !status.success() {
            return Err("Could not copy Lanslice into place.".to_string());
        }
        let status = Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&dest)
            .status()
            .map_err(|_| "The copied app could not be checked.".to_string())?;
        if !status.success() {
            return Err("The copied app did not pass verification.".to_string());
        }
        let copied = read_bundle_info(&dest)
            .map_err(|_| "The copied app could not be checked.".to_string())?;
        if copied.id != source_info.id || copied.version_text != source_info.version_text {
            return Err("The copied app does not match the one on the disk image.".to_string());
        }
        Ok(dest)
    }

    #[derive(Debug)]
    struct SwapFailure {
        message: String,
        backup_kept: bool,
    }

    /// Move the old target into the staging directory, then the staged app into
    /// place. If the second rename fails the old app is moved back.
    fn swap_into_place<R>(
        target: &Path,
        staged_app: &Path,
        backup: &Path,
        rename: R,
    ) -> Result<(), SwapFailure>
    where
        R: Fn(&Path, &Path) -> io::Result<()>,
    {
        let had_old = fs::symlink_metadata(target).is_ok();
        if had_old {
            rename(target, backup).map_err(|_| SwapFailure {
                message: "macOS did not let Lanslice replace the installed copy, which is unchanged. Allow Lanslice in System Settings, Privacy & Security, App Management, then try again."
                    .to_string(),
                backup_kept: false,
            })?;
        }
        if let Err(e) = rename(staged_app, target) {
            if had_old && rename(backup, target).is_err() {
                return Err(SwapFailure {
                    message: "Could not replace Lanslice; the old copy is kept in a hidden folder beside Applications.".to_string(),
                    backup_kept: true,
                });
            }
            let _ = e;
            return Err(SwapFailure {
                message: "Could not put the new Lanslice in place; the installed copy was left unchanged.".to_string(),
                backup_kept: false,
            });
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Native UI and running apps
    // -----------------------------------------------------------------------

    fn show_alert(message: &str, informative: &str, buttons: &[&str]) -> Option<usize> {
        objc2::rc::autoreleasepool(|_| unsafe {
            let alert_cls = AnyClass::get(c"NSAlert")?;
            let alert: *mut AnyObject = msg_send![alert_cls, alloc];
            if alert.is_null() {
                return None;
            }
            let alert: *mut AnyObject = msg_send![alert, init];
            if alert.is_null() {
                return None;
            }
            if let Some(app_cls) = AnyClass::get(c"NSApplication") {
                let app: *mut AnyObject = msg_send![app_cls, sharedApplication];
                if !app.is_null() {
                    let _: Bool = msg_send![app, activateIgnoringOtherApps: Bool::YES];
                }
            }
            let msg = NSString::from_str(message);
            let _: () = msg_send![alert, setMessageText: &*msg];
            let info = NSString::from_str(informative);
            let _: () = msg_send![alert, setInformativeText: &*info];
            for title in buttons {
                let text = NSString::from_str(title);
                let button: *mut AnyObject = msg_send![alert, addButtonWithTitle: &*text];
                if *title == "Cancel" && !button.is_null() {
                    let esc = NSString::from_str("\u{1b}");
                    let _: () = msg_send![button, setKeyEquivalent: &*esc];
                    let _: () = msg_send![button, setKeyEquivalentModifierMask: 0usize];
                }
            }
            let response: isize = msg_send![alert, runModal];
            let _: () = msg_send![alert, release];
            if response >= 1000 && response < 1000 + buttons.len() as isize {
                Some((response - 1000) as usize)
            } else {
                None
            }
        })
    }

    fn same_path(a: &Path, b: &Path) -> bool {
        match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == b,
        }
    }

    /// Ask running copies at `target` (never this process) to quit. Returns
    /// whether any copy was asked to quit and did.
    fn quit_running_copies(target: &Path, bundle_id: &str) -> Result<bool, String> {
        let error = || "The installed Lanslice did not quit.".to_string();
        objc2::rc::autoreleasepool(|_| unsafe {
            let Some(rs_cls) = AnyClass::get(c"NSRunningApplication") else {
                return Ok(false);
            };
            let bundle_id = NSString::from_str(bundle_id);
            let apps: *mut AnyObject = msg_send![
                rs_cls,
                runningApplicationsWithBundleIdentifier: &*bundle_id
            ];
            if apps.is_null() {
                return Ok(false);
            }
            let count: usize = msg_send![apps, count];
            let self_pid = std::process::id() as i32;
            let mut copies: Vec<(*mut AnyObject, i32)> = Vec::new();
            for index in 0..count {
                let app: *mut AnyObject = msg_send![apps, objectAtIndex: index];
                if app.is_null() {
                    continue;
                }
                let pid: i32 = msg_send![app, processIdentifier];
                if pid == self_pid {
                    continue;
                }
                let url: *mut AnyObject = msg_send![app, bundleURL];
                if url.is_null() {
                    continue;
                }
                let path: *mut NSString = msg_send![url, path];
                if path.is_null() {
                    continue;
                }
                if same_path(Path::new(&(*path).to_string()), target) {
                    copies.push((app, pid));
                }
            }
            if copies.is_empty() {
                return Ok(false);
            }
            for (app, _) in &copies {
                let _: Bool = msg_send![*app, terminate];
            }
            let deadline = Instant::now() + QUIT_WAIT;
            let Some(date_cls) = AnyClass::get(c"NSDate") else {
                return Err(error());
            };
            let Some(runloop_cls) = AnyClass::get(c"NSRunLoop") else {
                return Err(error());
            };
            loop {
                let all_gone = copies.iter().all(|(app, pid)| {
                    let terminated: Bool = msg_send![*app, isTerminated];
                    if terminated.as_bool() {
                        return true;
                    }
                    // SAFETY: signal 0 only checks whether the pid exists.
                    let rc = libc::kill(*pid, 0);
                    rc != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                });
                if all_gone {
                    return Ok(true);
                }
                if Instant::now() >= deadline {
                    return Err(error());
                }
                let date: *mut AnyObject =
                    msg_send![date_cls, dateWithTimeIntervalSinceNow: 0.05f64];
                let runloop: *mut AnyObject = msg_send![runloop_cls, currentRunLoop];
                if !date.is_null() && !runloop.is_null() {
                    let _: () = msg_send![runloop, runUntilDate: date];
                } else {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        })
    }

    fn current_home() -> Option<OsString> {
        std::env::var_os("HOME").filter(|h| !h.is_empty())
    }

    fn passwd_home() -> Option<OsString> {
        let mut buf = vec![0u8; 16 * 1024];
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let rc = unsafe {
            libc::getpwuid_r(
                libc::geteuid(),
                &mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut result,
            )
        };
        if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        let bytes = unsafe { CStr::from_ptr(pwd.pw_dir) }.to_bytes();
        if bytes.is_empty() {
            None
        } else {
            Some(OsString::from_vec(bytes.to_vec()))
        }
    }

    fn open_app(target: &Path) -> Result<(), String> {
        let mut cmd = Command::new("/usr/bin/open");
        if let Some(home) = current_home() {
            if passwd_home().is_some_and(|passwd| passwd != home) {
                let mut value = OsString::from("HOME=");
                value.push(&home);
                cmd.arg("--env").arg(value);
            }
        }
        cmd.arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = cmd
            .status()
            .map_err(|_| "Could not open Lanslice.".to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("Could not open Lanslice.".to_string())
        }
    }

    fn schedule_eject(mount_point: &Path) {
        let pid = std::process::id().to_string();
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(EJECT_SCRIPT)
            .arg("lanslice-updater")
            .arg(pid)
            .arg(mount_point)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: `pre_exec` runs between fork and exec in the child only; setsid
        // has no memory requirements and detaches the helper from our session.
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let _ = cmd.spawn();
    }

    // -----------------------------------------------------------------------
    // Main flow
    // -----------------------------------------------------------------------

    fn offer_update(source: &Path) -> Result<(), String> {
        let app_name = source
            .file_name()
            .ok_or_else(|| "This copy of Lanslice has no app name.".to_string())?;
        let source_info = read_bundle_info(source)
            .map_err(|_| "This copy of Lanslice has no valid version.".to_string())?;

        let applications = PathBuf::from("/Applications");
        let home = current_home().ok_or_else(|| "Could not find your home folder.".to_string())?;
        let user_applications = PathBuf::from(home).join("Applications");
        let target = choose_target(app_name, &applications, &user_applications);
        let installed = inspect_target(&target, &source_info.id)?;
        let offer = choose_offer(
            installed.as_ref().map(|info| &info.version),
            &source_info.version,
        );
        let installed_text = installed.as_ref().map(|info| info.version_text.as_str());
        let prompt = prompt_for(offer, installed_text, &source_info.version_text);
        let button_titles: Vec<&str> = prompt.buttons.clone();
        let answer = show_alert(&prompt.message, &prompt.informative, &button_titles);
        match choice_for(offer, answer) {
            PromptChoice::Cancel => Ok(()),
            PromptChoice::OpenInstalled => open_app(&target),
            PromptChoice::Proceed => {
                install(source, &source_info, app_name, &target, installed.is_some())
            }
        }
    }

    fn install(
        source: &Path,
        source_info: &BundleInfo,
        app_name: &OsStr,
        target: &Path,
        target_existed: bool,
    ) -> Result<(), String> {
        let parent = target
            .parent()
            .ok_or_else(|| "Could not find the Applications folder.".to_string())?;
        let staging = create_staging(parent)?;
        let staged_app = copy_verified(source, source_info, &staging.path, app_name)?;

        let mut asked_to_quit = false;
        if target_existed {
            asked_to_quit = quit_running_copies(target, &source_info.id)?;
        }

        let backup = staging.path.join("old.app");
        let swap = swap_into_place(target, &staged_app, &backup, |from, to| {
            fs::rename(from, to)
        });
        if let Err(failure) = swap {
            if failure.backup_kept {
                let mut staging = staging;
                staging.keep = true;
            }
            if asked_to_quit {
                let _ = open_app(target);
            }
            return Err(failure.message);
        }

        // Success: dropping `staging` deletes the old backup and staging folder.
        drop(staging);

        let open_result = open_app(target);
        if let Some(mount_point) = mount_point_for(source) {
            if under_volumes(source) {
                schedule_eject(&mount_point);
            }
        }
        open_result
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const BUNDLE_ID: &str = "dev.lanslice.gui";
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

        fn temp_dir(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!(
                "lanslice-updater-{}-{}-{}",
                name,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            fs::create_dir_all(&dir).expect("temp dir");
            dir
        }

        fn write_bundle(dir: &Path, name: &str, id: &str, version: &str) -> PathBuf {
            let bundle = dir.join(name);
            let contents = bundle.join("Contents");
            fs::create_dir_all(&contents).expect("contents");
            fs::write(
                contents.join("Info.plist"),
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>{id}</string>
  <key>LansliceVersion</key>
  <string>{version}</string>
</dict>
</plist>
"#
                ),
            )
            .expect("plist");
            bundle
        }

        #[test]
        fn version_order_includes_prereleases() {
            let cmp = |a: &str, b: &str| {
                cmp_version(
                    &parse_version(a).expect("valid version"),
                    &parse_version(b).expect("valid version"),
                )
            };
            assert_eq!(cmp("0.2.0-alpha.10", "0.2.0-alpha.9"), Ordering::Greater);
            assert_eq!(cmp("0.2.0", "0.2.0-rc.1"), Ordering::Greater);
            assert_eq!(cmp("0.2.0-rc.1", "0.2.0-beta.2"), Ordering::Greater);
            assert_eq!(cmp("0.2.0-beta.2", "0.2.0-alpha.9"), Ordering::Greater);
            assert_eq!(cmp("0.2.0-alpha.1", "0.2.0-alpha.beta"), Ordering::Less);
            assert_eq!(cmp("1.0.0+build.5", "1.0.0"), Ordering::Equal);
            assert_eq!(cmp("0.10.0", "0.9.9"), Ordering::Greater);
            assert!(parse_version("0.2").is_none());
            assert!(parse_version("0.2.0-").is_none());
            assert!(parse_version("0.2.0-alpha.01").is_none());
            assert!(parse_version("0.2.0-01").is_none());
        }

        #[test]
        fn offer_follows_installed_version() {
            let v = |s: &str| parse_version(s).expect("valid");
            let source = v("0.2.0-alpha.6");
            assert_eq!(choose_offer(None, &source), Offer::Install);
            assert_eq!(
                choose_offer(Some(&v("0.2.0-alpha.5")), &source),
                Offer::Update
            );
            assert_eq!(
                choose_offer(Some(&v("0.2.0-alpha.6")), &source),
                Offer::Same
            );
            assert_eq!(
                choose_offer(Some(&v("0.2.0-alpha.7")), &source),
                Offer::Newer
            );
            assert_eq!(choose_offer(Some(&v("0.2.0")), &source), Offer::Newer);
        }

        #[test]
        fn prompt_text_and_choices() {
            let older = prompt_for(Offer::Update, Some("0.2.0-alpha.5"), "0.2.0-alpha.6");
            assert_eq!(older.message, "Update Lanslice?");
            assert_eq!(
                older.informative,
                "Version 0.2.0-alpha.5 will be replaced by 0.2.0-alpha.6. Your settings stay as they are. Any transfer in progress will stop."
            );
            assert_eq!(older.buttons, vec!["Update", "Cancel"]);
            let none = prompt_for(Offer::Install, None, "0.2.0-alpha.6");
            assert_eq!(none.message, "Install Lanslice?");
            assert_eq!(
                none.informative,
                "Version 0.2.0-alpha.6 will be added to Applications."
            );
            assert_eq!(none.buttons, vec!["Install", "Cancel"]);
            let same = prompt_for(Offer::Same, Some("0.2.0"), "0.2.0");
            assert_eq!(same.message, "Lanslice 0.2.0 is already installed");
            assert_eq!(same.buttons, vec!["Open", "Reinstall", "Cancel"]);
            let newer = prompt_for(Offer::Newer, Some("0.3.0"), "0.2.0");
            assert_eq!(newer.message, "A newer version is installed");
            assert_eq!(
                newer.buttons,
                vec!["Open Installed", "Replace Anyway", "Cancel"]
            );
            assert_eq!(choice_for(Offer::Update, Some(0)), PromptChoice::Proceed);
            assert_eq!(choice_for(Offer::Update, Some(1)), PromptChoice::Cancel);
            assert_eq!(choice_for(Offer::Update, Some(2)), PromptChoice::Cancel);
            assert_eq!(choice_for(Offer::Update, None), PromptChoice::Cancel);
            assert_eq!(
                choice_for(Offer::Same, Some(0)),
                PromptChoice::OpenInstalled
            );
            assert_eq!(choice_for(Offer::Same, Some(1)), PromptChoice::Proceed);
            assert_eq!(choice_for(Offer::Same, Some(2)), PromptChoice::Cancel);
            assert_eq!(
                choice_for(Offer::Newer, Some(0)),
                PromptChoice::OpenInstalled
            );
            assert_eq!(choice_for(Offer::Newer, Some(1)), PromptChoice::Proceed);
            assert_eq!(choice_for(Offer::Newer, Some(2)), PromptChoice::Cancel);
        }

        #[test]
        fn disk_image_detection_and_bundle_path() {
            assert!(should_offer_update(
                Path::new("/Volumes/Lanslice/Lanslice.app"),
                true
            ));
            assert!(!should_offer_update(
                Path::new("/Volumes/Lanslice/Lanslice.app"),
                false
            ));
            assert!(should_offer_update(
                Path::new("/private/var/folders/x/AppTranslocation/ABC/d/Lanslice.app"),
                false
            ));
            assert!(!should_offer_update(
                Path::new("/Applications/Lanslice.app"),
                true
            ));
            assert!(!should_offer_update(
                Path::new("/Users/me/Applications/Lanslice.app"),
                false
            ));
            assert_eq!(
                bundle_from_exe(Path::new(
                    "/Volumes/Lanslice/Lanslice.app/Contents/MacOS/Lanslice"
                )),
                Some(PathBuf::from("/Volumes/Lanslice/Lanslice.app"))
            );
            assert_eq!(
                bundle_from_exe(Path::new("/Users/me/Lanslice.app/Contents/MacOS/Lanslice")),
                Some(PathBuf::from("/Users/me/Lanslice.app"))
            );
            assert_eq!(
                bundle_from_exe(Path::new("/Users/me/target/debug/lanslice-gui")),
                None
            );
        }

        #[test]
        fn choose_target_prefers_applications_then_user_then_global() {
            let root = temp_dir("target");
            let global = root.join("Applications");
            let user = root.join("home").join("Applications");
            fs::create_dir_all(&global).expect("global");
            fs::create_dir_all(&user).expect("user");
            let name = OsStr::new("Lanslice.app");

            assert_eq!(
                choose_target(name, &global, &user),
                global.join("Lanslice.app")
            );
            fs::create_dir_all(user.join("Lanslice.app")).expect("user app");
            assert_eq!(
                choose_target(name, &global, &user),
                user.join("Lanslice.app")
            );
            fs::create_dir_all(global.join("Lanslice.app")).expect("global app");
            assert_eq!(
                choose_target(name, &global, &user),
                global.join("Lanslice.app")
            );
            fs::remove_dir_all(&root).expect("cleanup");
        }

        #[test]
        fn wrong_bundle_id_and_symlink_target_are_rejected() {
            let root = temp_dir("inspect");
            let source = write_bundle(&root, "Lanslice.app", BUNDLE_ID, "0.2.0-alpha.6");
            let source_info = read_bundle_info(&source).expect("source info");
            assert_eq!(source_info.id, BUNDLE_ID);
            assert_eq!(source_info.version_text, "0.2.0-alpha.6");

            let apps = root.join("Applications");
            fs::create_dir_all(&apps).expect("apps");
            let installed = write_bundle(&apps, "Lanslice.app", BUNDLE_ID, "0.2.0-alpha.5");
            let info = inspect_target(&installed, BUNDLE_ID)
                .expect("valid target")
                .expect("installed");
            assert_eq!(info.version_text, "0.2.0-alpha.5");

            let wrong = write_bundle(&apps, "Wrong.app", "com.example.other", "0.2.0");
            assert!(inspect_target(&wrong, BUNDLE_ID).is_err());

            let real = write_bundle(&apps, "Real.app", BUNDLE_ID, "0.2.0");
            let link = apps.join("Link.app");
            std::os::unix::fs::symlink(&real, &link).expect("symlink");
            let err = inspect_target(&link, BUNDLE_ID).expect_err("symlink rejected");
            assert!(err.contains("normal app folder"));

            let absent = inspect_target(&apps.join("Missing.app"), BUNDLE_ID).expect("absent");
            assert!(absent.is_none());
            fs::remove_dir_all(&root).expect("cleanup");
        }

        #[test]
        fn staging_folder_is_private_and_removed() {
            let root = temp_dir("staging");
            let path;
            {
                let staging = create_staging(&root).expect("staging");
                path = staging.path.clone();
                let name = path.file_name().expect("name").to_string_lossy();
                assert!(name.starts_with(".lanslice-staging-"));
                let mode = fs::metadata(&path).expect("meta").mode() & 0o777;
                assert_eq!(mode, 0o700, "staging folder must be private");
                fs::write(path.join("file"), b"x").expect("file");
            }
            assert!(!path.exists(), "staging folder removed on drop");
            fs::remove_dir_all(&root).expect("cleanup");
        }

        #[test]
        fn swap_success_and_cleanup_remove_backup() {
            let root = temp_dir("swap-ok");
            let apps = root.join("Applications");
            let target = apps.join("Lanslice.app");
            fs::create_dir_all(&target).expect("old target");
            fs::write(target.join("old"), b"old").expect("old file");
            let staging = create_staging(&apps).expect("staging");
            let staged = staging.path.join("Lanslice.app");
            fs::create_dir_all(&staged).expect("staged");
            fs::write(staged.join("new"), b"new").expect("new file");
            let backup = staging.path.join("old.app");

            swap_into_place(&target, &staged, &backup, |from, to| fs::rename(from, to))
                .expect("swap");
            assert!(target.join("new").is_file());
            assert!(!target.join("old").exists());
            assert!(backup.join("old").is_file());
            assert!(!staged.exists());

            drop(staging);
            assert!(!staging_path_guess(&apps).exists());
            assert!(!backup.exists());
            fs::remove_dir_all(&root).expect("cleanup");
        }

        fn staging_path_guess(apps: &Path) -> PathBuf {
            let found = fs::read_dir(apps)
                .expect("read apps")
                .filter_map(|e| e.ok())
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(".lanslice-staging-")
                });
            match found {
                Some(entry) => entry.path(),
                None => apps.join("missing-staging"),
            }
        }

        #[test]
        fn swap_rolls_back_when_second_rename_fails() {
            let root = temp_dir("swap-rollback");
            let apps = root.join("Applications");
            let target = apps.join("Lanslice.app");
            fs::create_dir_all(&target).expect("old target");
            fs::write(target.join("old"), b"old").expect("old file");
            let staging = create_staging(&apps).expect("staging");
            let staging_path = staging.path.clone();
            let staged = staging.path.join("Lanslice.app");
            fs::create_dir_all(&staged).expect("staged");
            fs::write(staged.join("new"), b"new").expect("new file");
            let backup = staging.path.join("old.app");

            let calls = AtomicUsize::new(0);
            let result = swap_into_place(&target, &staged, &backup, |from, to| {
                let call = calls.fetch_add(1, AtomicOrdering::SeqCst);
                if call == 1 {
                    return Err(io::Error::other("simulated failure"));
                }
                fs::rename(from, to)
            });
            let failure = result.expect_err("second rename fails");
            assert!(!failure.backup_kept);
            assert_eq!(calls.load(AtomicOrdering::SeqCst), 3);
            assert!(target.join("old").is_file(), "old app restored in place");
            assert!(!target.join("new").exists());
            assert!(!backup.exists());
            assert!(staged.join("new").is_file());

            drop(staging);
            assert!(!staging_path.exists(), "staging folder cleaned up");
            fs::remove_dir_all(&root).expect("cleanup");
        }

        #[test]
        fn swap_into_empty_target_and_cleanup_on_failure() {
            let root = temp_dir("swap-new");
            let apps = root.join("Applications");
            fs::create_dir_all(&apps).expect("apps");
            let target = apps.join("Lanslice.app");
            let staging = create_staging(&apps).expect("staging");
            let staging_path = staging.path.clone();
            let staged = staging.path.join("Lanslice.app");
            fs::create_dir_all(&staged).expect("staged");
            fs::write(staged.join("new"), b"new").expect("new file");
            let backup = staging.path.join("old.app");

            let failure = swap_into_place(&target, &staged, &backup, |_, _| {
                Err(io::Error::other("simulated failure"))
            })
            .expect_err("rename fails");
            assert!(!failure.backup_kept);
            assert!(!target.exists());
            drop(staging);
            assert!(!staging_path.exists(), "staging folder cleaned up");
            fs::remove_dir_all(&root).expect("cleanup");
        }

        #[test]
        fn read_only_flag_accepts_real_mounts() {
            // / is read-only? Usually not; just make sure the check does not panic.
            let _ = is_read_only_fs(Path::new("/"));
            let _ = mount_point_for(Path::new("/"));
        }
    }
}
