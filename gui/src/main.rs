//! lanslice desktop control panel, built with Rune.
//!
//! The window is a thin, native front end over the same share session the CLI
//! uses: choose a folder, tune the share options, start/stop, scan the QR, and
//! send files to nearby Android devices with Quick Share.

mod backend;
mod settings;
mod ui;

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lanslice::qr::render_svg;
use lanslice::quick::{QuickService, QuickStateView};
use lanslice::session::{list_folder, FolderItem, ShareInfo};
use rune::{AppSpec, Image, ImageCache, TextEdit, Tx, WakeKey, Waker};

use backend::{Backend, Command, Event};
use settings::{display_path, GuiSettings};

const WAKE_POLL: WakeKey = WakeKey::new(1);

#[derive(Debug, Clone)]
pub struct Banner {
    pub text: String,
    pub is_error: bool,
}

impl Banner {
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
        }
    }
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Idle,
    Starting,
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickPending {
    Discover,
    Qr,
    Stop,
    Send,
    Cancel,
}

struct FolderScan {
    root: PathBuf,
    include_hidden: bool,
    result: std::io::Result<Vec<FolderItem>>,
}

pub struct State {
    // Settings being edited
    pub folder: String,
    pub device_input: TextEdit,
    pub port_input: TextEdit,
    pub limit_input: TextEdit,
    pub read_only: bool,
    pub include_hidden: bool,
    pub quick_share: bool,
    pub dirty: bool,

    // Live share
    pub sharing: Option<ShareInfo>,
    pub quick: Option<Arc<QuickService>>,
    pub quick_state: QuickStateView,
    pub quick_fp: u64,
    pub backend: Option<Backend>,
    pub cache: Option<ImageCache>,
    pub qr_image: Option<Image>,
    pub qr_settled: bool,
    pub quick_qr_url: Option<String>,
    pub quick_qr_image: Option<Image>,
    pub quick_qr_settled: bool,

    // Folder listing
    pub items: Vec<FolderItem>,
    pub items_error: Option<String>,
    pub items_fp: u64,
    /// Scene snapshots use a demo folder that does not exist on disk; keep the
    /// demo listing instead of refreshing it from the filesystem.
    pub frozen_listing: bool,
    waker: Option<Waker>,
    folder_tx: Option<Sender<FolderScan>>,
    folder_rx: Option<Receiver<FolderScan>>,
    folder_scan_inflight: bool,
    last_folder_scan: Option<Instant>,

    // Quick Share send staging
    pub send_files: Vec<PathBuf>,
    pub send_sizes: HashMap<PathBuf, u64>,
    pub send_selected: Option<String>,
    quick_submitted: Vec<PathBuf>,
    pub quick_pending: Option<QuickPending>,
    pub send_error: Option<String>,

    // Chrome / notices
    pub busy: Busy,
    pub banner: Option<Banner>,
    pub copy_status: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        let (settings, settings_warning) = GuiSettings::load_with_warning();
        let mut state = Self {
            folder: settings.folder,
            device_input: TextEdit::new(settings.device_name),
            port_input: TextEdit::new(settings.port),
            limit_input: TextEdit::new(settings.max_upload),
            read_only: settings.read_only,
            include_hidden: settings.include_hidden,
            quick_share: settings.quick_share,
            dirty: false,
            sharing: None,
            quick: None,
            quick_state: QuickStateView::unavailable(),
            quick_fp: 0,
            backend: None,
            cache: None,
            qr_image: None,
            qr_settled: false,
            quick_qr_url: None,
            quick_qr_image: None,
            quick_qr_settled: false,
            items: Vec::new(),
            items_error: None,
            items_fp: 0,
            frozen_listing: false,
            waker: None,
            folder_tx: None,
            folder_rx: None,
            folder_scan_inflight: false,
            last_folder_scan: None,
            send_files: Vec::new(),
            send_sizes: HashMap::new(),
            send_selected: None,
            quick_submitted: Vec::new(),
            quick_pending: None,
            send_error: None,
            busy: Busy::Idle,
            banner: settings_warning.map(Banner::error),
            copy_status: None,
        };
        state.refresh_folder();
        state
    }
}

impl State {
    pub fn current_settings(&self) -> GuiSettings {
        GuiSettings {
            folder: self.folder.clone(),
            device_name: self.device_input.text.clone(),
            read_only: self.read_only,
            include_hidden: self.include_hidden,
            max_upload: self.limit_input.text.clone(),
            port: self.port_input.text.clone(),
            quick_share: self.quick_share,
        }
    }

    pub fn active_root(&self) -> PathBuf {
        match &self.sharing {
            Some(info) => info.root.clone(),
            None if self.folder.trim().is_empty() => PathBuf::new(),
            None => PathBuf::from(&self.folder),
        }
    }

    pub fn active_folder_name(&self) -> String {
        let root = self.active_root();
        root.file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if self.folder.trim().is_empty() {
                    "No folder selected".to_string()
                } else {
                    "Shared folder".to_string()
                }
            })
    }

    pub fn active_path_label(&self) -> String {
        let root = self.active_root();
        if root.as_os_str().is_empty() {
            "Choose a folder in Settings".to_string()
        } else {
            display_path(&root)
        }
    }

    pub fn active_include_hidden(&self) -> bool {
        self.sharing
            .as_ref()
            .map(|i| i.include_hidden)
            .unwrap_or(self.include_hidden)
    }

    pub fn counts(&self) -> (u64, u64, u64) {
        let files = self.items.iter().filter(|i| !i.is_dir).count() as u64;
        let dirs = self.items.iter().filter(|i| i.is_dir).count() as u64;
        let size = self
            .items
            .iter()
            .filter(|i| !i.is_dir)
            .map(|i| i.size)
            .sum::<u64>();
        (files, dirs, size)
    }

    /// Re-read the immediate folder listing; returns true when it changed.
    pub fn refresh_folder(&mut self) -> bool {
        if self.folder.trim().is_empty() {
            let changed = !self.items.is_empty() || self.items_error.is_some();
            self.items.clear();
            self.items_error = Some("Choose a folder to share".to_string());
            self.items_fp = 0;
            return changed;
        }
        let root = self.active_root();
        let include_hidden = self.active_include_hidden();
        match list_folder(&root, include_hidden) {
            Ok(items) => {
                let fp = items_fingerprint(&items);
                let changed = fp != self.items_fp || self.items_error.is_some();
                self.items = items;
                self.items_error = None;
                self.items_fp = fp;
                changed
            }
            Err(e) => {
                let msg = format!("Cannot read this folder: {e}");
                let changed =
                    self.items_error.as_deref() != Some(msg.as_str()) || !self.items.is_empty();
                self.items.clear();
                self.items_error = Some(msg);
                self.items_fp = 0;
                changed
            }
        }
    }

    pub fn send_count(&self) -> usize {
        self.send_files.len()
    }

    pub fn send_total_bytes(&self) -> u64 {
        self.send_files
            .iter()
            .filter_map(|p| self.send_sizes.get(p))
            .copied()
            .sum()
    }

    pub fn selected_device_name(&self) -> Option<String> {
        let id = self.send_selected.as_ref()?;
        self.quick_state
            .devices
            .iter()
            .find(|d| &d.id == id)
            .map(|d| d.name.clone())
    }
}

fn items_fingerprint(items: &[FolderItem]) -> u64 {
    let mut h = DefaultHasher::new();
    for item in items {
        item.name.hash(&mut h);
        item.is_dir.hash(&mut h);
        item.size.hash(&mut h);
        item.modified_ms.hash(&mut h);
    }
    h.finish()
}

fn quick_fingerprint(q: &QuickStateView) -> u64 {
    let mut h = DefaultHasher::new();
    q.available.hash(&mut h);
    q.discovering.hash(&mut h);
    q.qr_url.hash(&mut h);
    for d in &q.devices {
        d.id.hash(&mut h);
        d.name.hash(&mut h);
        d.label.hash(&mut h);
        d.kind.hash(&mut h);
    }
    if let Some(t) = &q.transfer {
        t.id.hash(&mut h);
        t.device_name.hash(&mut h);
        t.label.hash(&mut h);
        t.state.hash(&mut h);
        t.done.hash(&mut h);
        t.ok.hash(&mut h);
        t.pin.hash(&mut h);
        t.total_bytes.hash(&mut h);
        t.sent_bytes.hash(&mut h);
        t.error.hash(&mut h);
        for f in &t.files {
            f.path.hash(&mut h);
            f.name.hash(&mut h);
            f.size.hash(&mut h);
        }
    }
    h.finish()
}

// ---------------------------------------------------------------------------
// Actions called from view handlers
// ---------------------------------------------------------------------------

pub fn start_share(s: &mut State, _tx: &mut Tx) {
    if s.busy != Busy::Idle || s.sharing.is_some() {
        return;
    }
    let settings = s.current_settings();
    settings.save();
    let share = match settings.to_share_settings() {
        Ok(share) => share,
        Err(e) => {
            s.banner = Some(Banner::error(e));
            return;
        }
    };
    let Some(backend) = &s.backend else {
        s.banner = Some(Banner::error(
            "The background service is still starting. Try again in a moment.",
        ));
        return;
    };
    s.banner = None;
    s.copy_status = None;
    s.send_error = None;
    s.busy = Busy::Starting;
    backend.send(Command::Start(share));
}

pub fn stop_share(s: &mut State, _tx: &mut Tx) {
    if s.busy != Busy::Idle || s.sharing.is_none() {
        return;
    }
    let Some(backend) = &s.backend else { return };
    s.busy = Busy::Stopping;
    backend.send(Command::Stop);
}

pub fn refresh_listing(s: &mut State) {
    if s.refresh_folder() {
        s.copy_status = None;
    }
}

pub fn choose_folder(_s: &mut State, tx: &mut Tx) {
    let options = rune::FileDialogOptions {
        title: "Choose a folder to share".into(),
        ..Default::default()
    };
    tx.open_folder(options, |s: &mut State, result, _tx| match result {
        Ok(Some(path)) => {
            s.folder = path.to_string_lossy().into_owned();
            s.dirty = true;
            s.banner = None;
            s.refresh_folder();
        }
        Ok(None) => {}
        Err(e) => s.banner = Some(Banner::error(format!("Folder picker failed: {e}"))),
    });
}

pub fn quick_discover(s: &mut State, with_qr: bool) {
    if s.sharing.is_none() || s.quick.is_none() {
        return;
    }
    let Some(backend) = &s.backend else { return };
    s.send_error = None;
    s.quick_pending = Some(if with_qr {
        QuickPending::Qr
    } else {
        QuickPending::Discover
    });
    backend.send(Command::QuickDiscover { with_qr });
}

pub fn quick_stop(s: &mut State) {
    if s.quick.is_none() {
        return;
    }
    let Some(backend) = &s.backend else { return };
    s.quick_pending = Some(QuickPending::Stop);
    backend.send(Command::QuickStop);
}

pub fn quick_cancel(s: &mut State) {
    if s.quick.is_none() {
        return;
    }
    let Some(backend) = &s.backend else { return };
    s.quick_pending = Some(QuickPending::Cancel);
    backend.send(Command::QuickCancel);
}

pub fn quick_send(s: &mut State) {
    if s.quick_pending.is_some() {
        return;
    }
    let Some(device_id) = s.send_selected.clone() else {
        s.send_error = Some("Choose a nearby device first.".to_string());
        return;
    };
    if s.send_files.is_empty() {
        s.send_error = Some("Choose at least one file to send.".to_string());
        return;
    }
    let Some(backend) = &s.backend else { return };
    s.send_error = None;
    s.quick_submitted = s.send_files.clone();
    s.quick_pending = Some(QuickPending::Send);
    backend.send(Command::QuickSend {
        device_id,
        paths: s.send_files.clone(),
    });
}

pub fn quick_choose_files(_s: &mut State, tx: &mut Tx) {
    let options = rune::FileDialogOptions {
        title: "Choose files to send with Quick Share".into(),
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _tx| match result {
        Ok(Some(files)) => {
            for path in files {
                if !s.send_files.contains(&path) {
                    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    s.send_sizes.insert(path.clone(), size);
                    s.send_files.push(path);
                }
            }
            s.send_error = None;
        }
        Ok(None) => {}
        Err(e) => s.send_error = Some(format!("File picker failed: {e}")),
    });
}

// ---------------------------------------------------------------------------
// Backend events + polling
// ---------------------------------------------------------------------------

fn handle_event(s: &mut State, ev: Event) {
    match ev {
        Event::Started { info, quick } => {
            s.busy = Busy::Idle;
            s.quick_state = quick
                .as_ref()
                .map(|q| q.snapshot())
                .unwrap_or_else(QuickStateView::unavailable);
            s.quick_fp = quick_fingerprint(&s.quick_state);
            s.sharing = Some(*info);
            s.quick = quick;
            s.qr_image = None;
            s.qr_settled = false;
            s.quick_qr_url = None;
            s.quick_qr_image = None;
            s.quick_qr_settled = false;
            s.quick_pending = None;
            s.send_files.clear();
            s.send_sizes.clear();
            s.send_selected = None;
            s.quick_submitted.clear();
            s.send_error = None;
            s.copy_status = None;
            s.banner = None;
            s.items_fp = 0;
            s.frozen_listing = false;
            s.folder_scan_inflight = false;
            s.refresh_folder();
        }
        Event::StartFailed(msg) => {
            s.busy = Busy::Idle;
            s.banner = Some(Banner::error(msg));
        }
        Event::Stopped => {
            s.busy = Busy::Idle;
            s.sharing = None;
            s.quick = None;
            s.quick_state = QuickStateView::unavailable();
            s.quick_fp = 0;
            s.qr_image = None;
            s.qr_settled = false;
            s.quick_qr_url = None;
            s.quick_qr_image = None;
            s.quick_qr_settled = false;
            s.quick_pending = None;
            s.send_files.clear();
            s.send_sizes.clear();
            s.send_selected = None;
            s.quick_submitted.clear();
            s.send_error = None;
            s.copy_status = None;
            s.banner = None;
            s.items_fp = 0;
            s.folder_scan_inflight = false;
            s.refresh_folder();
        }
        Event::QuickResult(result) => {
            let pending = s.quick_pending.take();
            match result {
                Ok(()) => {
                    s.send_error = None;
                    if pending == Some(QuickPending::Send) {
                        // Only remove the files that were actually submitted;
                        // anything added while the start was in flight stays.
                        let submitted = std::mem::take(&mut s.quick_submitted);
                        s.send_files.retain(|p| !submitted.contains(p));
                        for p in &submitted {
                            s.send_sizes.remove(p);
                        }
                        s.send_selected = None;
                    }
                }
                Err(e) => {
                    s.quick_submitted.clear();
                    s.send_error = Some(e);
                }
            }
        }
    }
}

pub fn setup(s: &mut State, waker: Waker) {
    if s.backend.is_none() {
        s.backend = Some(backend::spawn(waker.clone()));
    }
    if s.cache.is_none() {
        s.cache = Some(ImageCache::new(waker.clone()));
    }
    if s.waker.is_none() {
        s.waker = Some(waker);
    }
    if s.folder_tx.is_none() {
        let (tx, rx) = std::sync::mpsc::channel();
        s.folder_tx = Some(tx);
        s.folder_rx = Some(rx);
    }
}

pub fn poll(s: &mut State, _t: f64, tx: &mut Tx) -> bool {
    let mut changed = false;

    let mut backend_dead = false;
    let events: Vec<Event> = match &s.backend {
        Some(backend) => {
            let mut out = Vec::new();
            loop {
                match backend.events.try_recv() {
                    Ok(ev) => out.push(ev),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        backend_dead = true;
                        break;
                    }
                }
            }
            out
        }
        None => Vec::new(),
    };
    for ev in events {
        handle_event(s, ev);
        changed = true;
    }
    if backend_dead {
        s.backend = None;
        s.busy = Busy::Idle;
        s.quick_pending = None;
        s.quick_submitted.clear();
        if !matches!(&s.banner, Some(b) if b.is_error) {
            s.banner = Some(Banner::error(
                "The background service stopped unexpectedly. Restart lanslice-gui.",
            ));
        }
        changed = true;
    }

    // Apply completed off-thread folder scans.
    let scans: Vec<FolderScan> = match &s.folder_rx {
        Some(rx) => rx.try_iter().collect(),
        None => Vec::new(),
    };
    for scan in scans {
        s.folder_scan_inflight = false;
        if scan.root != s.active_root() || scan.include_hidden != s.active_include_hidden() {
            continue;
        }
        match scan.result {
            Ok(items) => {
                let fp = items_fingerprint(&items);
                if fp != s.items_fp || s.items_error.is_some() {
                    s.items = items;
                    s.items_error = None;
                    s.items_fp = fp;
                    changed = true;
                }
            }
            Err(e) => {
                let msg = format!("Cannot read this folder: {e}");
                if s.items_error.as_deref() != Some(msg.as_str()) || !s.items.is_empty() {
                    s.items.clear();
                    s.items_error = Some(msg);
                    s.items_fp = 0;
                    changed = true;
                }
            }
        }
    }

    if s.dirty {
        s.dirty = false;
        s.current_settings().save();
    }

    if let Some(info) = s.sharing.clone() {
        // Decode the browser-share QR from the SVG the session produced.
        if s.qr_image.is_none() {
            if let Some(cache) = &s.cache {
                s.qr_image = Some(cache.load(info.qr_svg.clone().into_bytes()));
                s.qr_settled = false;
                changed = true;
            }
        }
        if !s.qr_settled {
            if let Some(img) = &s.qr_image {
                if img.size().is_some() || img.error().is_some() {
                    s.qr_settled = true;
                    changed = true;
                }
            }
        }

        if let Some(quick) = &s.quick {
            let snap = quick.snapshot();
            let fp = quick_fingerprint(&snap);
            if fp != s.quick_fp {
                s.quick_fp = fp;
                s.quick_state = snap;
                changed = true;
            }
            if let Some(sel) = &s.send_selected {
                if !s.quick_state.devices.iter().any(|d| &d.id == sel) {
                    s.send_selected = None;
                    changed = true;
                }
            }

            match s.quick_state.qr_url.clone() {
                Some(url) => {
                    if s.quick_qr_url.as_deref() != Some(url.as_str()) {
                        s.quick_qr_url = Some(url.clone());
                        s.quick_qr_image = None;
                        s.quick_qr_settled = false;
                        if let (Some(cache), Ok(svg)) = (&s.cache, render_svg(&url)) {
                            s.quick_qr_image = Some(cache.load(svg.into_bytes()));
                        }
                        changed = true;
                    }
                    if !s.quick_qr_settled {
                        if let Some(img) = &s.quick_qr_image {
                            if img.size().is_some() || img.error().is_some() {
                                s.quick_qr_settled = true;
                                changed = true;
                            }
                        }
                    }
                }
                None => {
                    if s.quick_qr_url.is_some() {
                        s.quick_qr_url = None;
                        s.quick_qr_image = None;
                        s.quick_qr_settled = false;
                        changed = true;
                    }
                }
            }
        }

        if !s.frozen_listing && !s.folder_scan_inflight {
            let due = s
                .last_folder_scan
                .is_none_or(|at| at.elapsed() >= Duration::from_millis(800));
            if due {
                if let (Some(tx), Some(waker)) = (s.folder_tx.clone(), s.waker.clone()) {
                    let root = s.active_root();
                    let include_hidden = s.active_include_hidden();
                    s.folder_scan_inflight = true;
                    s.last_folder_scan = Some(Instant::now());
                    let send_tx = tx.clone();
                    let spawned = rune::task::spawn("lanslice-gui list folder", move || {
                        let result = list_folder(&root, include_hidden);
                        let _ = send_tx.send(FolderScan {
                            root,
                            include_hidden,
                            result,
                        });
                        waker();
                    });
                    if spawned.is_err() {
                        // Could not get a worker thread: fall back to a direct
                        // scan rather than never refreshing the list.
                        let root = s.active_root();
                        let include_hidden = s.active_include_hidden();
                        let _ = tx.send(FolderScan {
                            root: root.clone(),
                            include_hidden,
                            result: list_folder(&root, include_hidden),
                        });
                    }
                } else if s.refresh_folder() {
                    changed = true;
                }
            }
        }

        let hot = s.quick_state.discovering
            || s.quick_state.transfer.as_ref().is_some_and(|t| !t.done)
            || s.quick_qr_url.is_some()
            || !s.qr_settled;
        let interval = if hot { 250 } else { 900 };
        tx.wake_after_key(WAKE_POLL, Duration::from_millis(interval));
    } else {
        tx.cancel_wake(WAKE_POLL);
    }

    changed
}

// ---------------------------------------------------------------------------
// Scenes for headless snapshots
// ---------------------------------------------------------------------------

const DEMO_URL: &str = "http://192.168.1.24:45120/s/7Hk2mQ9vR4xLpN8sT1wYzA/";

fn demo_items() -> Vec<FolderItem> {
    vec![
        FolderItem {
            name: "Trip to Kyoto".into(),
            is_dir: true,
            size: 0,
            modified_ms: Some(1_797_436_800_000),
        },
        FolderItem {
            name: "Screenshots".into(),
            is_dir: true,
            size: 0,
            modified_ms: Some(1_797_430_000_000),
        },
        FolderItem {
            name: "invoice-2026-12.pdf".into(),
            is_dir: false,
            size: 254_812,
            modified_ms: Some(1_797_421_000_000),
        },
        FolderItem {
            name: "IMG_2041.HEIC".into(),
            is_dir: false,
            size: 3_284_512,
            modified_ms: Some(1_797_410_000_000),
        },
        FolderItem {
            name: "notes.md".into(),
            is_dir: false,
            size: 1_420,
            modified_ms: Some(1_797_400_000_000),
        },
        FolderItem {
            name: "archive.zip".into(),
            is_dir: false,
            size: 18_642_944,
            modified_ms: Some(1_797_390_000_000),
        },
    ]
}

fn demo_share(quick_ready: bool) -> ShareInfo {
    ShareInfo {
        root: PathBuf::from("/Users/you/Downloads"),
        folder_name: "Downloads".into(),
        token: "7Hk2mQ9vR4xLpN8sT1wYzA".into(),
        url: DEMO_URL.into(),
        port: 45120,
        ip: "192.168.1.24".parse().unwrap(),
        iface: Some("en0".into()),
        fallback_loopback: false,
        device_name: "lanslice (Sams-MacBook-Pro)".into(),
        quick_ready,
        quick_warning: None,
        qr_svg: render_svg(DEMO_URL).unwrap_or_default(),
        read_only: false,
        include_hidden: false,
        max_upload: None,
    }
}

fn scene_idle(s: &mut State) {
    s.folder = "/Users/you/Downloads".into();
    s.device_input = TextEdit::new("");
    s.port_input = TextEdit::new("");
    s.limit_input = TextEdit::new("");
    s.read_only = false;
    s.include_hidden = false;
    s.quick_share = true;
    s.dirty = false;
    s.sharing = None;
    s.quick = None;
    s.quick_state = QuickStateView::unavailable();
    s.items = demo_items();
    s.items_error = None;
    s.items_fp = 1;
    s.frozen_listing = true;
    s.send_files.clear();
    s.send_sizes.clear();
    s.send_selected = None;
    s.quick_submitted.clear();
    s.quick_pending = None;
    s.send_error = None;
    s.busy = Busy::Idle;
    s.banner = None;
    s.copy_status = None;
}

fn scene_sharing(s: &mut State) {
    scene_idle(s);
    s.sharing = Some(demo_share(true));
    s.quick_state = QuickStateView {
        available: true,
        discovering: true,
        qr_url: None,
        devices: vec![
            lanslice::quick::DeviceView {
                id: "pixel-9".into(),
                name: "Pixel 9".into(),
                label: "Pixel 9".into(),
                kind: "lan",
            },
            lanslice::quick::DeviceView {
                id: "pixel-7a".into(),
                name: "Pixel 7a".into(),
                label: "Pixel 7a [QR]".into(),
                kind: "qr",
            },
        ],
        transfer: None,
    };
    s.quick_fp = 1;
}

fn scene_send(s: &mut State) {
    scene_sharing(s);
    s.send_files = vec![
        PathBuf::from("/Users/you/Downloads/invoice-2026-12.pdf"),
        PathBuf::from("/Users/you/Downloads/archive.zip"),
    ];
    s.send_sizes.insert(
        PathBuf::from("/Users/you/Downloads/invoice-2026-12.pdf"),
        254_812,
    );
    s.send_sizes.insert(
        PathBuf::from("/Users/you/Downloads/archive.zip"),
        18_642_944,
    );
    s.send_selected = Some("pixel-9".into());
    s.quick_state.discovering = false;
    s.quick_state.devices.clear();
    s.quick_state.transfer = Some(lanslice::quick::TransferView {
        id: "pixel-9".into(),
        device_name: "Pixel 9".into(),
        label: "Pixel 9".into(),
        state: "sending",
        done: false,
        ok: false,
        pin: Some("482913".into()),
        files: vec![
            lanslice::quick::TransferFileView {
                path: "invoice-2026-12.pdf".into(),
                name: "invoice-2026-12.pdf".into(),
                size: 254_812,
            },
            lanslice::quick::TransferFileView {
                path: "archive.zip".into(),
                name: "archive.zip".into(),
                size: 18_642_944,
            },
        ],
        total_bytes: 18_897_756,
        sent_bytes: 9_100_000,
        error: None,
    });
}

fn main() {
    rune::prewarm_gpu();
    let mut spec = AppSpec::<State> {
        fonts: &[
            include_bytes!("../../web/assets/fonts/manrope-latin.woff2"),
            include_bytes!("../../web/assets/fonts/jetbrains-mono-latin.woff2"),
        ],
        families: ("Manrope", "JetBrains Mono"),
        scenes: &[
            ("idle", scene_idle),
            ("sharing", scene_sharing),
            ("send", scene_send),
        ],
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("lanslice", (1080.0, 820.0), State::default, ui::view)
    };
    spec.min_size = Some((900.0, 640.0));
    rune::run(spec);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_states_have_deterministic_summaries() {
        let mut s = State::default();
        scene_idle(&mut s);
        let (files, dirs, _) = s.counts();
        assert_eq!((files, dirs), (4, 2));
        assert!(s.sharing.is_none());

        scene_sharing(&mut s);
        assert!(s.sharing.is_some());
        assert_eq!(s.quick_state.devices.len(), 2);

        scene_send(&mut s);
        let t = s.quick_state.transfer.as_ref().unwrap();
        assert_eq!(t.state, "sending");
        assert_eq!(t.pin.as_deref(), Some("482913"));
    }
}
