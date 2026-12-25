//! OS integration: launch at login, login-launch detection, App Nap, keep awake.

use std::cell::Cell;
#[cfg(target_os = "macos")]
use std::ffi::{c_char, c_void, CString};
#[cfg(target_os = "macos")]
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::ptr;
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rune::login_item::{self, LoginItemError, LoginItemOptions, LoginItemStatus};

#[cfg(target_os = "macos")]
use block2::{DynBlock, RcBlock};
#[cfg(target_os = "macos")]
use core::ptr::NonNull;
#[cfg(target_os = "macos")]
use objc2::msg_send;
#[cfg(target_os = "macos")]
use objc2::rc::Retained;
#[cfg(target_os = "macos")]
use objc2::runtime::{AnyClass, AnyObject, Bool};
#[cfg(target_os = "macos")]
use objc2_foundation::{
    NSActivityOptions, NSAppleEventDescriptor, NSAppleEventManager, NSNotification,
    NSNotificationCenter, NSProcessInfo, NSString,
};
#[cfg(target_os = "macos")]
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "macos")]
use std::sync::Once;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

/// Argument that starts the app without a window.
pub const BACKGROUND_ARG: &str = "--background";

fn login_options() -> LoginItemOptions {
    let options = LoginItemOptions::new()
        .app_id("dev.lanslice.gui")
        .display_name("Lanslice");
    #[cfg(not(target_os = "macos"))]
    let options = options.arg(BACKGROUND_ARG);
    options
}

fn short_login_error(error: LoginItemError) -> String {
    match error {
        LoginItemError::Invalid(why) => format!("Invalid login item settings: {why}"),
        LoginItemError::Unsupported(_) => {
            "Start at login is not supported on this system".to_string()
        }
        LoginItemError::Denied(why) => format!("Login item was denied: {why}"),
        LoginItemError::Failed(why) => format!("Could not update start at login: {why}"),
    }
}

/// Current launch-at-login state. Blocks; call off the UI thread.
pub fn login_status() -> LoginItemStatus {
    login_item::status_with(&login_options())
}

/// Register or unregister launch at login. Blocks; call off the UI thread.
pub fn set_login(enabled: bool) -> Result<LoginItemStatus, String> {
    login_item::set_enabled_with(enabled, &login_options()).map_err(short_login_error)
}

fn should_start_background(
    args: impl IntoIterator<Item = impl AsRef<str>>,
    launched_as_login_item: bool,
) -> bool {
    launched_as_login_item || args.into_iter().any(|arg| arg.as_ref() == BACKGROUND_ARG)
}

thread_local! {
    static ON_LAUNCH_CALLED: Cell<bool> = const { Cell::new(false) };
    static ON_LAUNCH_DELIVERED: Cell<bool> = const { Cell::new(false) };
}

fn deliver_launch(f: &impl Fn(bool), background: bool) {
    if !ON_LAUNCH_DELIVERED.with(|called| called.replace(true)) {
        f(background);
    }
}

#[cfg(target_os = "macos")]
fn current_launch_is_login_item() -> bool {
    const EVENT_OAPP: u32 = u32::from_be_bytes(*b"oapp");
    const KEYWORD_PRDT: u32 = u32::from_be_bytes(*b"prdt");
    const PROP_DATA_LOGIN: u32 = u32::from_be_bytes(*b"lgit");

    let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    // SAFETY: `event` is a live NSAppleEventDescriptor; the selectors return
    // scalar FourCC values or a retained descriptor typed as such.
    unsafe {
        let event_id: u32 = msg_send![&*event, eventID];
        if event_id != EVENT_OAPP {
            return false;
        }
        let param: Option<Retained<NSAppleEventDescriptor>> =
            msg_send![&*event, paramDescriptorForKeyword: KEYWORD_PRDT];
        param.is_some_and(|param| {
            let code: u32 = msg_send![&*param, enumCodeValue];
            code == PROP_DATA_LOGIN
        })
    }
}

/// Calls `f(started_in_background)` exactly once when launch finishes. Call on
/// the main thread before `App::run`. `background_hint` runs at launch finish
/// and adds another reason to start without a window.
pub fn on_launch(f: impl Fn(bool) + 'static, background_hint: impl FnOnce() -> bool + 'static) {
    if ON_LAUNCH_CALLED.with(|called| called.replace(true)) {
        return;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let hint = background_hint();
        let background = should_start_background(std::env::args(), false) || hint;
        deliver_launch(&f, background);
    }

    #[cfg(target_os = "macos")]
    {
        let hint =
            std::sync::Mutex::new(Some(Box::new(background_hint) as Box<dyn FnOnce() -> bool>));
        let name = NSString::from_str("NSApplicationDidFinishLaunchingNotification");
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            let login_item = current_launch_is_login_item();
            let extra = hint
                .lock()
                .ok()
                .and_then(|mut slot| slot.take())
                .is_some_and(|f| f());
            let background = should_start_background(std::env::args(), login_item) || extra;
            deliver_launch(&f, background);
        });
        let block_ref: &DynBlock<dyn Fn(NonNull<NSNotification>)> = &block;
        // SAFETY: Observing on the main thread with a nil queue; the returned
        // observer token is leaked so the center keeps the block alive.
        let token = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(&name),
                None,
                None,
                block_ref,
            )
        };
        std::mem::forget(token);
    }
}

/// Opt out of App Nap for the life of the process.
pub fn prevent_app_nap() {
    #[cfg(target_os = "macos")]
    {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let info = NSProcessInfo::processInfo();
            let reason = NSString::from_str("Lanslice shares files on the local network");
            let token = info.beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                &reason,
            );
            std::mem::forget(token);
        });
    }
}

/// Prevents idle system sleep on AC power while held on.
#[derive(Debug, Default)]
pub struct KeepAwake {
    #[cfg(target_os = "macos")]
    child: Option<Child>,
    #[cfg(target_os = "macos")]
    last_spawn: Option<Instant>,
}

impl KeepAwake {
    /// Idempotent. A failure to start is retried on the next call.
    pub fn set(&mut self, on: bool) {
        #[cfg(target_os = "macos")]
        {
            const RESPAWN_INTERVAL: Duration = Duration::from_secs(30);

            if !on {
                self.kill_child();
                self.last_spawn = None;
                return;
            }
            if self.child.is_some() {
                let alive = self
                    .child
                    .as_mut()
                    .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
                if alive {
                    return;
                }
                self.kill_child();
            }
            if self
                .last_spawn
                .is_some_and(|at| at.elapsed() < RESPAWN_INTERVAL)
            {
                return;
            }

            let pid = std::process::id().to_string();
            let spawned = Command::new("/usr/bin/caffeinate")
                .args(["-s", "-w", pid.as_str()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(child) = spawned {
                self.child = Some(child);
                self.last_spawn = Some(Instant::now());
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = on;
        }
    }

    #[cfg(target_os = "macos")]
    fn kill_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        self.kill_child();
    }
}

/// Whether macOS shows Lanslice in the Share menu or offers its tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareMenu {
    On,
    Off,
    /// Not macOS, an unsupported macOS version, or not running from a bundle
    /// that contains the extension.
    Unavailable,
}

/// The two app extensions the GUI toggles through `pluginkit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extension {
    /// `LansliceShare.appex`, shown in the Share menu.
    Share,
    /// `LansliceControl.appex`, the Control Center tile (macOS 26+).
    Control,
}

impl Extension {
    fn appex(self) -> &'static str {
        match self {
            Self::Share => "LansliceShare.appex",
            Self::Control => "LansliceControl.appex",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Share => "share",
            Self::Control => "control",
        }
    }
}

/// Read `pluginkit -m` output: `+` marks an extension the user switched on, `-`
/// one switched off and a blank one left at the system default. Share defaults
/// off; the Control Center tile defaults on, so only `-` means off for it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_extension_state(output: &str, id: &str, extension: Extension) -> ShareMenu {
    output
        .lines()
        .find(|line| {
            line.trim_start_matches(['+', '-', '!', '=', '?', ' ', '\t'])
                .strip_prefix(id)
                .is_some_and(|rest| rest.starts_with('('))
        })
        .map_or(ShareMenu::Unavailable, |line| {
            let mark = line.trim_start().chars().next().unwrap_or(' ');
            match extension {
                Extension::Share if mark == '+' => ShareMenu::On,
                Extension::Share => ShareMenu::Off,
                Extension::Control if mark == '-' => ShareMenu::Off,
                Extension::Control => ShareMenu::On,
            }
        })
}

#[cfg(test)]
fn parse_share_menu(output: &str, id: &str) -> ShareMenu {
    parse_extension_state(output, id, Extension::Share)
}

/// Paths of the listed copies, from `pluginkit -m -v` output: the
/// state mark, `id(version)`, UUID, date and path, separated by tabs.
#[cfg(any(target_os = "macos", test))]
fn extension_paths(output: &str, id: &str) -> Vec<PathBuf> {
    output
        .lines()
        .filter(|line| {
            line.trim_start_matches(['+', '-', '!', '=', '?', ' ', '\t'])
                .strip_prefix(id)
                .is_some_and(|rest| rest.starts_with('('))
        })
        .filter_map(|line| line.rsplit('\t').next())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.extension().is_some_and(|e| e == "appex"))
        .collect()
}

/// This process's main bundle identifier.
#[cfg(target_os = "macos")]
pub(crate) fn main_bundle_id() -> Option<String> {
    // SAFETY: NSBundle is a system class; both results may be nil and are
    // typed as optional.
    objc2::rc::autoreleasepool(|_| unsafe {
        let bundle: Option<Retained<AnyObject>> =
            msg_send![AnyClass::get(c"NSBundle")?, mainBundle];
        let id: Option<Retained<NSString>> = msg_send![&*bundle?, bundleIdentifier];
        id.map(|id| id.to_string())
    })
}

/// The Control Center tile requires macOS 26 or later.
#[cfg(target_os = "macos")]
fn control_tile_supported() -> bool {
    NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion
        >= 26
}

/// The bundled extension, when this process has one.
#[cfg(target_os = "macos")]
fn extension_path(extension: Extension) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe
        .parent()?
        .parent()?
        .join("PlugIns")
        .join(extension.appex());
    path.is_dir().then_some(path)
}

/// The bundled extension's identifier, when this process has one.
#[cfg(target_os = "macos")]
fn extension_id(extension: Extension) -> Option<String> {
    if extension == Extension::Control && !control_tile_supported() {
        return None;
    }
    extension_path(extension)?;
    let id = main_bundle_id()?;
    Some(format!("{id}.{}", extension.suffix()))
}

/// Current state of an extension. Blocks; call off the UI thread.
pub fn extension_status(extension: Extension) -> ShareMenu {
    #[cfg(target_os = "macos")]
    if let Some(id) = extension_id(extension) {
        return Command::new("/usr/bin/pluginkit")
            .args(["-m", "-i", &id])
            .output()
            .map_or(ShareMenu::Unavailable, |out| {
                parse_extension_state(&String::from_utf8_lossy(&out.stdout), &id, extension)
            });
    }
    let _ = extension;
    ShareMenu::Unavailable
}

/// Enable or disable an extension, then report the state macOS has. Only call
/// for an explicit user choice. Blocks; call off the UI thread.
pub fn set_extension(extension: Extension, on: bool) -> ShareMenu {
    #[cfg(target_os = "macos")]
    if let Some(id) = extension_id(extension) {
        let choice = if on { "use" } else { "ignore" };
        let _ = Command::new("/usr/bin/pluginkit")
            .args(["-e", choice, "-i", &id])
            .status();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = on;
    extension_status(extension)
}

/// Current Share menu state. Blocks; call off the UI thread.
pub fn share_menu_status() -> ShareMenu {
    extension_status(Extension::Share)
}

/// Show or hide Lanslice in the Share menu, then report the state macOS has.
/// Only call for an explicit user choice. Blocks; call off the UI thread.
pub fn set_share_menu(on: bool) -> ShareMenu {
    set_extension(Extension::Share, on)
}

/// Current Control Center tile state. A bundled tile that macOS does not list is
/// off. Blocks; call off the UI thread.
pub fn control_tile_status() -> ShareMenu {
    #[cfg(target_os = "macos")]
    if extension_id(Extension::Control).is_some() {
        return match extension_status(Extension::Control) {
            ShareMenu::On => ShareMenu::On,
            _ => ShareMenu::Off,
        };
    }
    ShareMenu::Unavailable
}

/// List or unlist the Control Center tile, then report the state macOS has.
/// Control Center ignores the enabled mark for tiles, so switching off removes
/// the registration. macOS can register the app again by itself (after an update
/// or restart); the mark is set too, and callers repeat this for a saved choice.
/// Blocks; call off the UI thread.
pub fn sync_control_tile(on: bool) -> ShareMenu {
    let status = control_tile_status();
    let wanted = if on { ShareMenu::On } else { ShareMenu::Off };
    if status == ShareMenu::Unavailable || status == wanted && on {
        return status;
    }
    #[cfg(target_os = "macos")]
    if let (Some(id), Some(appex)) = (
        extension_id(Extension::Control),
        extension_path(Extension::Control),
    ) {
        let run = |args: &[&std::ffi::OsStr]| {
            let _ = Command::new("/usr/bin/pluginkit")
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        };
        let mark =
            |choice: &str| run(&["-e".as_ref(), choice.as_ref(), "-i".as_ref(), id.as_ref()]);
        if on {
            run(&["-a".as_ref(), appex.as_os_str()]);
            mark("use");
        } else {
            mark("ignore");
            // `pluginkit` lists one copy at a time: once ours is gone, another
            // one, such as on a mounted disk image, takes its place. Right after
            // a change it briefly lists nothing, so look twice before believing it.
            let mut empty = 0;
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(400));
                let listed = Command::new("/usr/bin/pluginkit")
                    .args(["-m", "-v", "-i", &id])
                    .output()
                    .map(|out| extension_paths(&String::from_utf8_lossy(&out.stdout), &id))
                    .unwrap_or_default();
                empty = if listed.is_empty() { empty + 1 } else { 0 };
                if empty == 2 {
                    break;
                }
                for path in &listed {
                    run(&["-r".as_ref(), path.as_os_str()]);
                }
            }
        }
    }
    control_tile_status()
}

const MAX_REVEAL_FILES: usize = 500;

fn existing_paths(paths: &[PathBuf], limit: usize) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| path.is_absolute() && std::fs::symlink_metadata(path).is_ok())
        .take(limit)
        .cloned()
        .collect()
}

/// Select `paths` in the file manager. Returns false when none exist so the
/// caller can open the folder instead. Call on the main thread.
pub fn reveal_files(paths: &[PathBuf]) -> bool {
    let claimed: Vec<PathBuf> = existing_paths(paths, MAX_REVEAL_FILES);
    if claimed.is_empty() {
        return false;
    }
    if cfg!(test) || rune::is_headless() {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        reveal_macos(&claimed)
    }
    #[cfg(not(target_os = "macos"))]
    {
        rune::reveal_path(&claimed[0]).is_ok()
    }
}

#[cfg(target_os = "macos")]
fn reveal_macos(paths: &[PathBuf]) -> bool {
    let dirs: Vec<bool> = paths
        .iter()
        .map(|path| std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()))
        .collect();
    // SAFETY: NSURL, NSArray and NSWorkspace are system classes used inside an
    // autorelease pool; pointers are checked before messaging.
    objc2::rc::autoreleasepool(|_| unsafe {
        let Some(url_cls) = AnyClass::get(c"NSURL") else {
            return false;
        };
        let Some(array_cls) = AnyClass::get(c"NSArray") else {
            return false;
        };
        let Some(ws_cls) = AnyClass::get(c"NSWorkspace") else {
            return false;
        };
        let mut urls: Vec<*mut AnyObject> = Vec::with_capacity(paths.len());
        for (path, is_dir) in paths.iter().zip(dirs) {
            let text = NSString::from_str(&path.to_string_lossy());
            let url: *mut AnyObject = msg_send![
                url_cls,
                fileURLWithPath: &*text,
                isDirectory: Bool::new(is_dir)
            ];
            if url.is_null() {
                return false;
            }
            urls.push(url);
        }
        let array: *mut AnyObject =
            msg_send![array_cls, arrayWithObjects: urls.as_ptr(), count: urls.len()];
        if array.is_null() {
            return false;
        }
        let workspace: *mut AnyObject = msg_send![ws_cls, sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        let _: () = msg_send![workspace, activateFileViewerSelectingURLs: array];
        true
    })
}

/// Play a short system chime once without blocking. Call on the main thread.
pub fn chime() {
    if cfg!(test) || rune::is_headless() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: NSSound is a system class; the autoreleased sound outlives play.
        objc2::rc::autoreleasepool(|_| unsafe {
            let Some(cls) = AnyClass::get(c"NSSound") else {
                return;
            };
            let name = NSString::from_str("Glass");
            let sound: *mut AnyObject = msg_send![cls, soundNamed: &*name];
            if !sound.is_null() {
                let _: Bool = msg_send![sound, play];
            }
        });
    }
}

/// Trailing-edge debounce check: a scheduled delivery fires only if no newer
/// network change arrived while it was waiting.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn should_deliver(scheduled_generation: u64, current_generation: u64) -> bool {
    scheduled_generation == current_generation
}

/// Call `changed` after network IPv4 configuration changes settle. The closure
/// may run on a background serial queue. Returns false on failure or on a
/// second call, so the caller keeps its slow fallback check.
pub fn watch_network(changed: impl Fn() + Send + Sync + 'static) -> bool {
    #[cfg(target_os = "macos")]
    {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::SeqCst) {
            return false;
        }
        mac_network::start(Box::new(changed))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = changed;
        false
    }
}

/// Ask the allocator to return free memory to the OS. Can take milliseconds;
/// call off the UI thread.
pub fn relieve_memory() {
    #[cfg(target_os = "macos")]
    mac_network::relieve_memory();
}

#[cfg(target_os = "macos")]
mod mac_network {
    use super::*;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFIndex = isize;
    type SCDynamicStoreRef = *mut c_void;
    type DispatchQueue = *mut c_void;
    type DispatchFunction = extern "C" fn(*mut c_void);

    const DEBOUNCE_NANOS: i64 = 300_000_000;
    const UTF8_ENCODING: u32 = 0x0800_0100;

    #[repr(C)]
    struct CFArrayCallBacks {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct SCDynamicStoreContext {
        version: CFIndex,
        info: *mut c_void,
        retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
        release: Option<extern "C" fn(*const c_void)>,
        copy_description: Option<extern "C" fn(*const c_void) -> *const c_void>,
    }

    type SCDynamicStoreCallBack =
        extern "C" fn(store: SCDynamicStoreRef, changed_keys: CFArrayRef, info: *mut c_void);

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFArrayCreate(
            alloc: *const c_void,
            values: *const CFTypeRef,
            num_values: CFIndex,
            callbacks: *const CFArrayCallBacks,
        ) -> CFArrayRef;
        fn CFRelease(value: CFTypeRef);
        static kCFTypeArrayCallBacks: CFArrayCallBacks;
    }

    #[link(name = "SystemConfiguration", kind = "framework")]
    extern "C" {
        fn SCDynamicStoreCreate(
            alloc: *const c_void,
            name: CFStringRef,
            callout: SCDynamicStoreCallBack,
            context: *const SCDynamicStoreContext,
        ) -> SCDynamicStoreRef;
        fn SCDynamicStoreSetNotificationKeys(
            store: SCDynamicStoreRef,
            keys: CFArrayRef,
            patterns: CFArrayRef,
        ) -> u8;
        fn SCDynamicStoreSetDispatchQueue(store: SCDynamicStoreRef, queue: DispatchQueue) -> u8;
    }

    extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> DispatchQueue;
        fn dispatch_time(when: u64, delta: i64) -> u64;
        fn dispatch_after_f(
            when: u64,
            queue: DispatchQueue,
            context: *mut c_void,
            work: DispatchFunction,
        );
        fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    }

    fn cf_release(value: CFTypeRef) {
        if !value.is_null() {
            // SAFETY: `value` is a live CF object created by a create/copy rule.
            unsafe { CFRelease(value) };
        }
    }

    fn cf_string(text: &str) -> Option<CFStringRef> {
        let text = CString::new(text).ok()?;
        // SAFETY: valid NUL-terminated UTF-8 bytes; a created object is returned.
        let string =
            unsafe { CFStringCreateWithCString(ptr::null(), text.as_ptr(), UTF8_ENCODING) };
        (!string.is_null()).then_some(string)
    }

    fn cf_array(items: &[&str]) -> Option<CFArrayRef> {
        let mut strings = Vec::with_capacity(items.len());
        for item in items {
            let Some(string) = cf_string(item) else {
                for string in strings {
                    cf_release(string);
                }
                return None;
            };
            strings.push(string);
        }
        let values: Vec<CFTypeRef> = strings.to_vec();
        // SAFETY: `values` points to `len` live CF strings; the callbacks retain
        // them for the array, and the static callbacks struct is valid.
        let array = unsafe {
            CFArrayCreate(
                ptr::null(),
                values.as_ptr(),
                values.len() as CFIndex,
                &kCFTypeArrayCallBacks,
            )
        };
        for string in strings {
            cf_release(string);
        }
        (!array.is_null()).then_some(array)
    }

    struct Watcher {
        changed: Box<dyn Fn() + Send + Sync + 'static>,
        queue: DispatchQueue,
        generation: AtomicU64,
    }

    // SAFETY: the closure is Send + Sync and the dispatch queue is thread-safe;
    // the raw queue pointer is only passed back to libdispatch.
    unsafe impl Send for Watcher {}
    // SAFETY: same as above; shared access only reads the Send + Sync closure
    // and atomics and passes the thread-safe queue handle to libdispatch.
    unsafe impl Sync for Watcher {}

    struct Scheduled {
        watcher: *const Watcher,
        generation: u64,
    }

    extern "C" fn store_changed(
        _store: SCDynamicStoreRef,
        _changed_keys: CFArrayRef,
        info: *mut c_void,
    ) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if info.is_null() {
                return;
            }
            // SAFETY: `info` is the leaked Box<Watcher> from `start`, alive for
            // the life of the process.
            let watcher = unsafe { &*(info as *const Watcher) };
            let generation = watcher.generation.fetch_add(1, Ordering::SeqCst) + 1;
            let scheduled = Box::into_raw(Box::new(Scheduled {
                watcher: info as *const Watcher,
                generation,
            }));
            // SAFETY: valid serial queue and owned context; `deliver` reclaims
            // the Box exactly once and reads the leaked watcher.
            unsafe {
                let when = dispatch_time(0, DEBOUNCE_NANOS);
                dispatch_after_f(when, watcher.queue, scheduled.cast(), deliver);
            }
        }));
    }

    extern "C" fn deliver(context: *mut c_void) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if context.is_null() {
                return;
            }
            // SAFETY: `context` is the Box<Scheduled> passed by `store_changed`,
            // delivered once by libdispatch.
            let scheduled = unsafe { Box::from_raw(context.cast::<Scheduled>()) };
            if scheduled.watcher.is_null() {
                return;
            }
            // SAFETY: the watcher is leaked for the life of the process.
            let watcher = unsafe { &*scheduled.watcher };
            if should_deliver(
                scheduled.generation,
                watcher.generation.load(Ordering::SeqCst),
            ) {
                (watcher.changed)();
            }
        }));
    }

    pub(super) fn start(changed: Box<dyn Fn() + Send + Sync + 'static>) -> bool {
        let Some(keys) = cf_array(&["State:/Network/Global/IPv4"]) else {
            return false;
        };
        let Some(patterns) = cf_array(&["State:/Network/Interface/[^/]+/IPv4"]) else {
            cf_release(keys);
            return false;
        };
        let Some(name) = cf_string("dev.lanslice.gui.network-watch") else {
            cf_release(patterns);
            cf_release(keys);
            return false;
        };
        // SAFETY: label is NUL-terminated and attributes may be null for a
        // default private serial queue.
        let queue = unsafe {
            dispatch_queue_create(c"dev.lanslice.gui.network-watch".as_ptr(), ptr::null())
        };
        if queue.is_null() {
            cf_release(name);
            cf_release(patterns);
            cf_release(keys);
            return false;
        }

        let watcher = Box::into_raw(Box::new(Watcher {
            changed,
            queue,
            generation: AtomicU64::new(0),
        }));
        let context = SCDynamicStoreContext {
            version: 0,
            info: watcher.cast(),
            retain: None,
            release: None,
            copy_description: None,
        };
        // SAFETY: name is a live CF string, `store_changed` matches the callback
        // ABI, and `context` is valid for the call.
        let store = unsafe { SCDynamicStoreCreate(ptr::null(), name, store_changed, &context) };
        cf_release(name);
        if store.is_null() {
            // SAFETY: the store never started, so the watcher was never shared.
            unsafe { drop(Box::from_raw(watcher)) };
            cf_release(patterns);
            cf_release(keys);
            return false;
        }
        // SAFETY: store is live and keys/patterns are live CF arrays of strings.
        let keys_set = unsafe { SCDynamicStoreSetNotificationKeys(store, keys, patterns) } != 0;
        cf_release(patterns);
        cf_release(keys);
        if !keys_set {
            cf_release(store);
            // SAFETY: no dispatch queue is attached yet, so no callback can run.
            unsafe { drop(Box::from_raw(watcher)) };
            return false;
        }
        // SAFETY: store is live and queue is a valid libdispatch queue.
        let queue_set = unsafe { SCDynamicStoreSetDispatchQueue(store, queue) } != 0;
        if !queue_set {
            cf_release(store);
            // SAFETY: attaching the queue failed, so no callback was scheduled.
            unsafe { drop(Box::from_raw(watcher)) };
            return false;
        }
        // Store, queue and watcher intentionally live for the process lifetime.
        true
    }

    pub(super) fn relieve_memory() {
        // SAFETY: NULL selects all malloc zones; goal 0 asks for maximum relief.
        unsafe {
            malloc_zone_pressure_relief(ptr::null_mut(), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_decision_checks_login_event_and_args() {
        assert!(!should_start_background(
            ["/Applications/Lanslice.app"],
            false
        ));
        assert!(should_start_background(
            ["/Applications/Lanslice.app", BACKGROUND_ARG],
            false
        ));
        assert!(should_start_background(
            ["/Applications/Lanslice.app"],
            true
        ));
        assert!(should_start_background([BACKGROUND_ARG.to_string()], false));
    }

    #[test]
    fn share_menu_state_follows_pluginkit_marks() {
        let id = "dev.lanslice.gui.share";
        let read = |out: &str| parse_share_menu(out, id);
        assert_eq!(read("+    dev.lanslice.gui.share(0.2.0)\n"), ShareMenu::On);
        assert_eq!(read("-    dev.lanslice.gui.share(0.2.0)\n"), ShareMenu::Off);
        assert_eq!(read("     dev.lanslice.gui.share(0.2.0)\n"), ShareMenu::Off);
        assert_eq!(
            read("+    dev.lanslice.gui.share.other(1)\n     dev.lanslice.gui.share(0.2.0)\n"),
            ShareMenu::Off
        );
        assert_eq!(read(""), ShareMenu::Unavailable);
        assert_eq!(share_menu_status(), ShareMenu::Unavailable);
    }

    #[test]
    fn extension_paths_lists_every_copy_of_the_same_extension() {
        let out = "+    a.control(0.2.0)\tUUID-1\t2026-12-26 00:00:00 +0000\t/Volumes/My Disk/A.app/Contents/PlugIns/C.appex\n\
                        a.control(0.2.0)\tUUID-2\t2026-12-26 00:00:00 +0000\t/Applications/A.app/Contents/PlugIns/C.appex\n\
                        a.control.other(1)\tUUID-3\tdate\t/Applications/B.app/Contents/PlugIns/C.appex\n (2 plug-ins)\n";
        assert_eq!(
            extension_paths(out, "a.control"),
            [
                PathBuf::from("/Volumes/My Disk/A.app/Contents/PlugIns/C.appex"),
                PathBuf::from("/Applications/A.app/Contents/PlugIns/C.appex"),
            ]
        );
    }

    #[test]
    fn control_tile_state_follows_pluginkit_marks_with_blank_on() {
        let id = "dev.lanslice.gui.control";
        let read = |out: &str| parse_extension_state(out, id, Extension::Control);
        assert_eq!(
            read("+    dev.lanslice.gui.control(0.2.0)\n"),
            ShareMenu::On
        );
        assert_eq!(
            read("-    dev.lanslice.gui.control(0.2.0)\n"),
            ShareMenu::Off
        );
        assert_eq!(
            read("     dev.lanslice.gui.control(0.2.0)\n"),
            ShareMenu::On
        );
        assert_eq!(read("dev.lanslice.gui.control(0.2.0)\n"), ShareMenu::On);
        assert_eq!(
            read("+    dev.lanslice.gui.control.other(1)\n     dev.lanslice.gui.control(0.2.0)\n"),
            ShareMenu::On
        );
        assert_eq!(read(""), ShareMenu::Unavailable);
        assert_eq!(control_tile_status(), ShareMenu::Unavailable);
        // Share keeps its blank = Off rule.
        assert_eq!(
            parse_extension_state(
                "     dev.lanslice.gui.share(0.2.0)\n",
                "dev.lanslice.gui.share",
                Extension::Share
            ),
            ShareMenu::Off
        );
    }

    #[test]
    fn login_round_trip_uses_memory_backend() {
        std::env::set_var(login_item::MEMORY_ENV, "memory");
        assert_eq!(set_login(false), Ok(LoginItemStatus::Disabled));
        assert_eq!(login_status(), LoginItemStatus::Disabled);

        assert_eq!(set_login(true), Ok(LoginItemStatus::Enabled));
        assert_eq!(login_status(), LoginItemStatus::Enabled);

        assert_eq!(set_login(false), Ok(LoginItemStatus::Disabled));
        assert_eq!(login_status(), LoginItemStatus::Disabled);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keep_awake_starts_idempotently_and_stops() {
        let mut awake = KeepAwake::default();
        awake.set(true);
        let pid = awake.child.as_ref().expect("caffeinate should start").id();
        assert!(awake
            .child
            .as_mut()
            .expect("child present")
            .try_wait()
            .expect("try_wait")
            .is_none());

        awake.set(true);
        assert_eq!(awake.child.as_ref().expect("child present").id(), pid);

        awake.set(false);
        assert!(awake.child.is_none());
        // SAFETY: `pid` is a positive process id and signal 0 only probes existence.
        let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
        assert_eq!(result, -1, "caffeinate should be gone");
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
    #[test]
    fn existing_paths_filters_relative_and_missing_and_caps() {
        let dir =
            std::env::temp_dir().join(format!("lanslice-platform-reveal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        let c = dir.join("c.txt");
        for path in [&a, &b, &c] {
            std::fs::write(path, b"x").expect("write");
        }
        let missing = dir.join("missing.txt");
        let relative = PathBuf::from("relative.txt");

        assert!(existing_paths(std::slice::from_ref(&relative), 10).is_empty());
        assert!(existing_paths(std::slice::from_ref(&missing), 10).is_empty());
        let kept = existing_paths(&[relative, missing, a.clone(), b.clone(), c.clone()], 2);
        assert_eq!(kept, vec![a.clone(), b.clone()]);
        assert!(a.is_file());
        assert!(!reveal_files(&[dir.join("gone")]));
        assert!(reveal_files(&[a, b.clone()]));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn debounce_delivers_only_latest_generation() {
        assert!(should_deliver(3, 3));
        assert!(!should_deliver(2, 3));
        assert!(!should_deliver(1, 3));
    }

    #[test]
    fn relieve_memory_returns() {
        relieve_memory();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn network_watch_starts_once() {
        assert!(watch_network(|| {}));
        assert!(!watch_network(|| {}));
    }
}
