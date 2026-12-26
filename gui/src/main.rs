//! lanslice desktop control panel, built with Rune.
//!
//! The window is a thin, native front end over the same share session the CLI
//! uses: send files to nearby Android devices, share a folder with a QR code
//! and link, and track transfer activity.

mod backend;
mod card;
mod control_tile;
mod notify;
mod platform;
mod settings;
mod theme;
mod tray;
mod ui;
mod updater;

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lanslice::qr::render_svg;
use lanslice::quick::{
    DeviceView, IncomingRequestView, QuickService, QuickStateView, TransferView,
};
use lanslice::session::{list_folder, FolderItem, ReceiveSettings, ShareInfo};
use lanslice::stats::{
    ActiveTransferView, DirectionStats, HistoryEntryView, Stats, StatsSnapshot, TransferKind,
};
use rune::{AppSpec, Chord, Image, ImageCache, Key, KeyEvent, TextEdit, Tx, WakeKey, Waker};

use rune::login_item::LoginItemStatus;

use backend::{Backend, Command, Event};
use card::CardAction;
use notify::ClickAction;
use settings::{display_path, GuiSettings};
use tray::{AppTray, TrayAction, TrayModel};

const WAKE_POLL: WakeKey = WakeKey::new(1);
const LOGO_SVG: &[u8] = include_bytes!("../../web/assets/favicon.svg");
const NOTICE_SECS: u64 = 4;
const COPY_SECS: u64 = 2;
const RESET_CONFIRM_SECS: u64 = 4;
const MAX_SEND_FILES: usize = 200;
const POLL_MS: u64 = 350;
/// Poll interval while the window is closed.
const POLL_HIDDEN_MS: u64 = 1000;
/// While the card shows progress or a result about to time out.
const POLL_CARD_MS: u64 = 250;
const NETWORK_CHECK: Duration = Duration::from_secs(5);
/// Idle keep-alive tick while receiving is on.
const SAFETY_TICK: Duration = Duration::from_secs(60);
/// Folder listing refresh interval while a link share is visible.
const FOLDER_REFRESH: Duration = Duration::from_millis(800);
/// Keep refreshing decaying values/snapshots this long after a transfer ends.
/// How long macOS may take to register the app after it starts.
const TILE_RECHECK: Duration = Duration::from_secs(15);
/// The speed chart has one bar per second.
const CHART_REFRESH: Duration = Duration::from_secs(1);
const SETTLE_DURATION: Duration = Duration::from_secs(5);
/// Release memory this long after the last transfer ends.
const RELIEVE_DELAY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Send,
    ShareLink,
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    ShareLink,
    QuickShare,
    Background,
    Advanced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub is_error: bool,
}

impl Notice {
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

#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub tab: Tab,
    pub settings_open: bool,
    /// Active click-through section in the Settings sheet.
    pub settings_section: SettingsSection,
    /// Current onboarding step (`Some(0..=3)`), or `None` when closed.
    pub onboarding: Option<usize>,
    pub onboarding_replay: bool,
    pub reset_confirm: bool,

    // Settings being edited
    pub folder: String,
    pub device_input: TextEdit,
    pub port_input: TextEdit,
    pub limit_input: TextEdit,
    pub read_only: bool,
    pub include_hidden: bool,
    pub quick_share: bool,
    pub trusted_networks: Vec<String>,
    pub onboarded: bool,
    /// Selected theme family (`cream`, `ocean`), `custom` for `theme.json`, or
    /// a path to a custom theme JSON file.
    pub theme: String,
    /// Light/dark appearance mode: `light`, `dark`, or `auto` (system).
    pub theme_mode: String,
    /// Resolved light and dark palettes for the selected theme family/file.
    pub palette_light: theme::Palette,
    pub palette_dark: theme::Palette,
    /// Display name of the selected theme family (from the custom file when applicable).
    pub theme_name: String,
    /// Error from loading a custom theme file, if any.
    pub theme_error: Option<String>,
    pub run_in_background: bool,
    pub notifications: bool,
    pub keep_awake: bool,
    /// Saved choice; `control_tile` is what macOS has.
    pub offer_control_tile: bool,
    /// OS launch-at-login state; `None` until the first off-thread query lands.
    pub login_item: Option<rune::login_item::LoginItemStatus>,
    /// A login-item change is running off-thread.
    pub login_item_busy: bool,
    pub login_item_error: Option<String>,
    /// Whether macOS lists Lanslice in the Share menu.
    pub share_menu: platform::ShareMenu,
    pub share_menu_busy: bool,
    /// Whether macOS offers Lanslice as a Control Center tile.
    pub control_tile: platform::ShareMenu,
    pub control_tile_busy: bool,
    /// OS notification permission; `None` until queried.
    pub notify_permission: Option<rune_notify::Permission>,
    pub dirty: bool,

    // Live share
    pub sharing: Option<ShareInfo>,
    pub quick: Option<Arc<QuickService>>,
    pub quick_state: QuickStateView,
    pub stats: Option<Arc<Stats>>,
    pub stats_snapshot: StatsSnapshot,
    pub logo_image: Option<Image>,
    pub logo_settled: bool,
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

    // Quick Share send staging
    pub send_files: Vec<PathBuf>,
    pub send_sizes: HashMap<PathBuf, u64>,
    pub send_selected: Option<String>,
    pub quick_pending: Option<QuickPending>,
    pub send_notice: Option<Notice>,
    pub dropping_files: bool,
    pub retry_files: Vec<PathBuf>,
    pub retry_device: Option<String>,
    /// Files opened from Finder while a transfer is running; added once it finishes.
    pub pending_opened: Vec<PathBuf>,
    /// Start device discovery once files opened from Finder are staged and the backend is ready.
    pub opened_discover: bool,

    // Chrome / notices
    pub busy: Busy,
    pub banner: Option<Banner>,
    pub copy_status: Option<String>,

    /// The window is on screen and uncovered (not hidden, minimized or covered).
    pub window_shown: bool,
    // Private internals
    backend: Option<Backend>,
    cache: Option<ImageCache>,
    waker: Option<Waker>,
    folder_tx: Option<Sender<FolderScan>>,
    folder_rx: Option<Receiver<FolderScan>>,
    folder_scan_inflight: bool,
    last_folder_scan: Option<Instant>,
    stats_fp: u64,
    quick_fp: u64,
    quick_submitted: Vec<PathBuf>,
    notice_until: Option<Instant>,
    copy_until: Option<Instant>,
    reset_until: Option<Instant>,
    transfer_dismissed: bool,
    receiver_key_sent: Option<u64>,
    menu_handle: Option<rune::AppHandle<State>>,
    menu_fp: u64,
    native_scheme: Option<&'static str>,
    default_device_name: String,
    tray: Option<AppTray>,
    tray_tried: bool,
    notify_tracker: notify::Tracker,
    notify_asked: bool,
    deck: card::Deck,
    card: Option<rune::OverlayHandle<card::CardState>>,
    /// What the card shows now; `None` while it is hidden.
    card_shown: Option<(card::Content, usize)>,
    card_palettes: Option<(theme::Palette, theme::Palette)>,
    keep_awake_hold: platform::KeepAwake,
    keep_awake_applied: Option<bool>,
    networks: Option<Vec<String>>,
    network_checked: Instant,
    network_watch: bool,
    last_safety_tick: Instant,
    notifications_applied: bool,
    /// Local state changed where snapshots/deck/tracker need one refresh.
    sync_dirty: bool,
    /// When the single poll timer is due (if one is armed).
    wake_at: Option<Instant>,
    /// The armed timer is a relative work cadence (not an absolute deadline).
    wake_work: bool,
    /// Ticks continue at the work cadence until this instant after a transfer.
    settle_until: Option<Instant>,
    /// Last stats sync, for scrolling the chart after a transfer.
    chart_synced: Option<Instant>,
    /// One memory-relief pass is due at this instant after the last transfer.
    relieve_at: Option<Instant>,
    /// Force the next poll to refresh snapshots, deck and tracker (visibility/power).
    force_sync: bool,
    /// Text of the last failed-receiver banner, to clear it on recovery.
    receiver_banner: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        let (settings, settings_warning) = GuiSettings::load_with_warning();
        let onboarding = if settings.onboarded { None } else { Some(0) };
        let theme_setting = settings.theme.clone();
        let theme_mode = settings.theme_mode.clone();
        let resolved_theme = theme::resolve(&theme_setting);
        let banner_warning = settings_warning.or_else(|| resolved_theme.error.clone());
        let mut state = Self {
            tab: Tab::Send,
            settings_open: false,
            settings_section: SettingsSection::Appearance,
            onboarding,
            onboarding_replay: false,
            reset_confirm: false,
            folder: settings.folder,
            device_input: TextEdit::new(settings.device_name),
            port_input: TextEdit::new(settings.port),
            limit_input: TextEdit::new(settings.max_upload),
            read_only: settings.read_only,
            include_hidden: settings.include_hidden,
            quick_share: settings.quick_share,
            trusted_networks: settings.trusted_networks,
            onboarded: settings.onboarded,
            theme: theme_setting,
            theme_mode,
            palette_light: resolved_theme.light,
            palette_dark: resolved_theme.dark,
            theme_name: resolved_theme.name,
            theme_error: resolved_theme.error,
            run_in_background: settings.run_in_background,
            notifications: settings.notifications,
            keep_awake: settings.keep_awake,
            offer_control_tile: settings.offer_control_tile,
            login_item: None,
            login_item_busy: false,
            login_item_error: None,
            share_menu: platform::ShareMenu::Unavailable,
            share_menu_busy: false,
            control_tile: platform::ShareMenu::Unavailable,
            control_tile_busy: false,
            notify_permission: None,
            dirty: false,
            sharing: None,
            quick: None,
            quick_state: QuickStateView::unavailable(),
            stats: None,
            stats_snapshot: StatsSnapshot::default(),
            logo_image: None,
            logo_settled: false,
            qr_image: None,
            qr_settled: false,
            quick_qr_url: None,
            quick_qr_image: None,
            quick_qr_settled: false,
            items: Vec::new(),
            items_error: None,
            items_fp: 0,
            frozen_listing: false,
            send_files: Vec::new(),
            send_sizes: HashMap::new(),
            send_selected: None,
            quick_pending: None,
            send_notice: None,
            dropping_files: false,
            retry_files: Vec::new(),
            retry_device: None,
            pending_opened: Vec::new(),
            opened_discover: false,
            busy: Busy::Idle,
            banner: banner_warning.map(Banner::error),
            copy_status: None,
            backend: None,
            cache: None,
            waker: None,
            folder_tx: None,
            folder_rx: None,
            folder_scan_inflight: false,
            last_folder_scan: None,
            stats_fp: 0,
            quick_fp: 0,
            quick_submitted: Vec::new(),
            notice_until: None,
            copy_until: None,
            reset_until: None,
            transfer_dismissed: false,
            receiver_key_sent: None,
            menu_handle: None,
            menu_fp: 0,
            native_scheme: None,
            default_device_name: lanslice::cli::resolve_device_name(&None).unwrap_or_default(),
            tray: None,
            tray_tried: false,
            notify_tracker: notify::Tracker::default(),
            notify_asked: false,
            deck: card::Deck::default(),
            card: None,
            card_shown: None,
            card_palettes: None,
            keep_awake_hold: platform::KeepAwake::default(),
            keep_awake_applied: None,
            networks: None,
            network_checked: Instant::now(),
            network_watch: true,
            last_safety_tick: Instant::now(),
            notifications_applied: settings.notifications,
            sync_dirty: false,
            wake_at: None,
            wake_work: false,
            settle_until: None,
            chart_synced: None,
            relieve_at: None,
            force_sync: false,
            receiver_banner: None,
            window_shown: false,
        };
        state.refresh_folder();
        state
    }
}

impl State {
    /// Handle to the live app; `None` in snapshots and tests.
    fn app_handle(&self) -> Option<rune::AppHandle<State>> {
        if rune::is_headless() {
            return None;
        }
        self.menu_handle.clone()
    }

    fn window_hidden(&self) -> bool {
        !self.window_shown
    }

    /// The first-run guide is on screen. Closing the window on it, or starting
    /// at login before finishing it, must not hold receiving back.
    fn guide_showing(&self) -> bool {
        self.onboarding.is_some() && !self.window_hidden()
    }

    pub fn current_settings(&self) -> GuiSettings {
        GuiSettings {
            folder: self.folder.clone(),
            device_name: self.device_input.text.clone(),
            read_only: self.read_only,
            include_hidden: self.include_hidden,
            max_upload: self.limit_input.text.clone(),
            port: self.port_input.text.clone(),
            quick_share: self.quick_share,
            trusted_networks: self.trusted_networks.clone(),
            onboarded: self.onboarded,
            theme: self.theme.clone(),
            theme_mode: self.theme_mode.clone(),
            run_in_background: self.run_in_background,
            notifications: self.notifications,
            keep_awake: self.keep_awake,
            offer_control_tile: self.offer_control_tile,
        }
    }

    /// Re-resolve the selected theme from disk (built-ins are static) and
    /// update the light/dark palettes, display name and any custom-file error.
    pub fn apply_theme(&mut self) {
        let resolved = theme::resolve(&self.theme);
        self.palette_light = resolved.light;
        self.palette_dark = resolved.dark;
        self.theme_name = resolved.name;
        self.theme_error = resolved.error;
    }

    pub fn active_dark(&self, system_dark: bool) -> bool {
        theme::ThemeMode::from_setting(&self.theme_mode).is_dark(system_dark)
    }

    pub fn active_palette(&self, system_dark: bool) -> theme::Palette {
        if self.active_dark(system_dark) {
            self.palette_dark
        } else {
            self.palette_light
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

    pub fn quick_share_enabled(&self) -> bool {
        match &self.sharing {
            Some(info) => info.quick_ready,
            None => self.quick_share && !self.read_only,
        }
    }

    pub fn active_transfer(&self) -> Option<&TransferView> {
        if self.transfer_dismissed {
            return None;
        }
        self.quick_state.transfer.as_ref()
    }

    pub fn transfer_active(&self) -> bool {
        self.active_transfer().is_some_and(|t| !t.done)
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
    for req in &q.incoming {
        req.id.hash(&mut h);
        req.from.hash(&mut h);
        req.files.hash(&mut h);
        req.total_bytes.hash(&mut h);
        req.pin.hash(&mut h);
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

fn rounded(v: f64) -> i64 {
    if v.is_finite() {
        (v * 100.0).round() as i64
    } else {
        i64::MIN
    }
}

fn stats_fingerprint(snap: &StatsSnapshot) -> u64 {
    let mut h = DefaultHasher::new();
    snap.total_files.hash(&mut h);
    snap.total_bytes.hash(&mut h);
    rounded(snap.files_per_sec).hash(&mut h);
    rounded(snap.current_bps).hash(&mut h);
    rounded(snap.average_bps).hash(&mut h);
    rounded(snap.peak_bps).hash(&mut h);
    snap.directions.len().hash(&mut h);
    for d in &snap.directions {
        d.kind.hash(&mut h);
        d.files.hash(&mut h);
        d.bytes.hash(&mut h);
    }
    snap.active.len().hash(&mut h);
    for a in &snap.active {
        a.id.hash(&mut h);
        a.kind.hash(&mut h);
        a.name.hash(&mut h);
        a.files.hash(&mut h);
        a.done_bytes.hash(&mut h);
        a.total_bytes.hash(&mut h);
        rounded(a.speed_bps).hash(&mut h);
        a.eta_secs.map(rounded).hash(&mut h);
        a.percent.map(rounded).hash(&mut h);
    }
    snap.history.len().hash(&mut h);
    for e in &snap.history {
        e.id.hash(&mut h);
        e.kind.hash(&mut h);
        e.name.hash(&mut h);
        e.files.hash(&mut h);
        e.bytes.hash(&mut h);
        rounded(e.duration_secs).hash(&mut h);
        rounded(e.speed_bps).hash(&mut h);
        e.ok.hash(&mut h);
    }
    snap.series.len().hash(&mut h);
    for &v in &snap.series {
        if v.is_finite() {
            (v.round() as i64).hash(&mut h);
        } else {
            i64::MIN.hash(&mut h);
        }
    }
    h.finish()
}

fn set_notice(s: &mut State, text: impl Into<String>, is_error: bool) {
    s.send_notice = Some(Notice {
        text: text.into(),
        is_error,
    });
    s.notice_until = Some(Instant::now() + Duration::from_secs(NOTICE_SECS));
}

fn clear_notice(s: &mut State) {
    s.send_notice = None;
    s.notice_until = None;
}

fn has_modal(s: &State) -> bool {
    s.settings_open || s.onboarding.is_some() || !s.quick_state.incoming.is_empty()
}

// ---------------------------------------------------------------------------
// Actions called from view handlers
// ---------------------------------------------------------------------------

fn save_settings(s: &mut State) {
    s.dirty = false;
    if cfg!(test) || rune::is_headless() {
        return;
    }
    if let Err(e) = s.current_settings().save() {
        s.banner = Some(Banner::error(e));
    }
}

pub fn start_share(s: &mut State, _tx: &mut Tx) {
    if s.busy != Busy::Idle || s.sharing.is_some() {
        return;
    }
    let settings = s.current_settings();
    save_settings(s);
    if let Err(e) = settings.ensure_folder() {
        s.banner = Some(Banner::error(e));
        return;
    }
    let share = match settings.to_share_settings() {
        Ok(share) => share,
        Err(e) => {
            s.banner = Some(Banner::error(e));
            return;
        }
    };
    if s.backend.is_none() {
        s.banner = Some(Banner::error(
            "The background service is still starting. Try again in a moment.",
        ));
        return;
    }
    s.banner = None;
    s.copy_status = None;
    s.copy_until = None;
    s.dropping_files = false;
    s.busy = Busy::Starting;
    if let Some(backend) = &s.backend {
        backend.send(Command::Start(share));
    }
}

pub fn stop_share(s: &mut State, _tx: &mut Tx) {
    if s.busy != Busy::Idle || s.sharing.is_none() {
        return;
    }
    if s.backend.is_none() {
        return;
    }
    s.busy = Busy::Stopping;
    if let Some(backend) = &s.backend {
        backend.send(Command::Stop);
    }
}

pub fn open_settings(s: &mut State) {
    s.settings_open = true;
    // These can change in System Settings while we run.
    refresh_login_item(s);
    refresh_share_menu(s);
    refresh_control_tile(s);
    refresh_notify_permission(s);
}

/// Run blocking login-item work off the UI thread and land the result in state.
fn login_item_task(
    s: &mut State,
    work: impl FnOnce() -> Result<LoginItemStatus, String> + Send + 'static,
) {
    let Some(handle) = s.app_handle() else { return };
    s.login_item_busy = true;
    let spawned = rune::task::spawn("lanslice-gui login item", move || {
        let result = work();
        // Re-read after a failure so the toggle shows what the OS really has.
        let status = match &result {
            Ok(status) => *status,
            Err(_) => platform::login_status(),
        };
        handle.update(move |s: &mut State, _| {
            s.login_item_busy = false;
            s.login_item = Some(status);
            s.login_item_error = result.err();
            // Asked for from the menu bar: show why it failed.
            if s.login_item_error.is_some() && !s.settings_open {
                s.settings_section = SettingsSection::Background;
                s.settings_open = true;
                show_window(s);
            }
        });
    });
    if spawned.is_err() {
        s.login_item_busy = false;
    }
}

fn refresh_login_item(s: &mut State) {
    if !s.login_item_busy {
        login_item_task(s, || Ok(platform::login_status()));
    }
}

/// Register or unregister launch at login.
pub fn set_start_at_login(s: &mut State, enabled: bool) {
    if !s.login_item_busy {
        login_item_task(s, move || platform::set_login(enabled));
    }
}

fn extension_busy(s: &mut State, extension: platform::Extension) -> &mut bool {
    match extension {
        platform::Extension::Share => &mut s.share_menu_busy,
        platform::Extension::Control => &mut s.control_tile_busy,
    }
}

fn extension_slot(s: &mut State, extension: platform::Extension) -> &mut platform::ShareMenu {
    match extension {
        platform::Extension::Share => &mut s.share_menu,
        platform::Extension::Control => &mut s.control_tile,
    }
}

fn extension_task<F>(s: &mut State, extension: platform::Extension, work: F)
where
    F: FnOnce(platform::Extension) -> platform::ShareMenu + Send + 'static,
{
    if *extension_busy(s, extension) {
        return;
    }
    let Some(handle) = s.app_handle() else { return };
    *extension_busy(s, extension) = true;
    let spawned = rune::task::spawn("lanslice-gui extension", move || {
        let state = work(extension);
        handle.update(move |s: &mut State, _| {
            *extension_busy(s, extension) = false;
            *extension_slot(s, extension) = state;
        });
    });
    if spawned.is_err() {
        *extension_busy(s, extension) = false;
    }
}

fn refresh_share_menu(s: &mut State) {
    extension_task(s, platform::Extension::Share, |_| {
        platform::share_menu_status()
    });
}

/// Show or hide Lanslice in the macOS Share menu.
pub fn set_share_menu(s: &mut State, on: bool) {
    extension_task(s, platform::Extension::Share, move |_| {
        platform::set_share_menu(on)
    });
}

/// Make macOS match the saved choice, and read back what it has.
fn refresh_control_tile(s: &mut State) {
    let on = s.offer_control_tile;
    extension_task(s, platform::Extension::Control, move |_| {
        platform::sync_control_tile(on)
    });
}

/// List or unlist the macOS Control Center tile.
pub fn set_control_tile(s: &mut State, on: bool) {
    if s.control_tile_busy {
        return;
    }
    s.offer_control_tile = on;
    s.dirty = true;
    refresh_control_tile(s);
}

/// macOS registers a new or updated app a few seconds after it starts, which
/// lists the tile again. Check once more when that has settled.
fn recheck_control_tile_later(s: &State) {
    if s.offer_control_tile {
        return;
    }
    let Some(handle) = s.app_handle() else { return };
    let _ = rune::task::spawn("lanslice-gui tile check", move || {
        std::thread::sleep(TILE_RECHECK);
        handle.update(|s: &mut State, _| refresh_control_tile(s));
    });
}

/// Open the OS pane that approves login items.
pub fn open_login_settings(_s: &mut State) {
    let _ = rune::task::spawn("lanslice-gui login settings", || {
        let _ = rune::login_item::open_settings();
    });
}

/// Open the OS notification settings for Lanslice.
pub fn open_notification_settings(_s: &mut State) {
    let _ = rune::task::spawn("lanslice-gui notification settings", || {
        let _ = rune_notify::open_settings();
    });
}

fn refresh_notify_permission(s: &mut State) {
    if let Some(handle) = s.app_handle() {
        rune_notify::permission(move |p| {
            handle.update(move |s: &mut State, _| s.notify_permission = Some(p));
        });
    }
}

/// Show the window and its Dock icon.
fn show_window(s: &mut State) {
    if let Some(handle) = s.app_handle() {
        handle.set_dock_icon(true);
        handle.open();
    }
}

/// The window closed: stay in the menu bar, or quit when background mode is off
/// or there is no icon to get back in with.
fn window_closed(s: &mut State, tx: &mut Tx) {
    if rune::quitting() {
        return;
    }
    if !s.run_in_background || s.tray.is_none() {
        spawn_relieve_memory();
        tx.quit();
        return;
    }
    // Receive settings only apply once the sheet is closed.
    close_settings(s);
    // Nobody is looking at the device list; a transfer in progress carries on.
    if s.quick_state.discovering && !s.transfer_active() {
        quick_stop(s, tx);
    }
    if let Some(handle) = s.app_handle() {
        handle.set_dock_icon(false);
    }
    s.window_shown = false;
    spawn_relieve_memory();
    schedule_wake(s, tx, Instant::now());
}

fn reopened(s: &mut State, _visible: bool, _tx: &mut Tx) -> bool {
    show_window(s);
    true
}

fn power_changed(s: &mut State, event: rune::PowerEvent, tx: &mut Tx) {
    if let rune::PowerEvent::DidWake { user } = event {
        let network_changed = refresh_network_cache(s);
        if user || network_changed {
            refresh_receiver(s);
        }
        if !rune::is_headless() {
            sync_menu(s);
            sync_tray(s);
        }
        // Refresh snapshots/deck and timers at once after sleep.
        s.force_sync = true;
        let now = Instant::now();
        s.wake_at = Some(now);
        tx.wake_after_key(WAKE_POLL, Duration::ZERO);
    }
}

fn window_visibility(s: &mut State, visible: bool, tx: &mut Tx) {
    let became_visible = visible && !s.window_shown;
    s.window_shown = visible;
    if became_visible {
        // Show nothing stale: poll at once (Rune also wakes poll on visibility).
        s.force_sync = true;
        s.wake_at = Some(Instant::now());
        tx.wake_after_key(WAKE_POLL, Duration::ZERO);
    } else if !visible && !rune::is_headless() {
        schedule_wake(s, tx, Instant::now());
    }
}

/// Re-read the cached IPv4 networks used by menus. Returns whether a receiver
/// refresh is needed (a different usable network appeared).
fn refresh_network_cache(s: &mut State) -> bool {
    s.network_checked = Instant::now();
    let networks = lanslice::net::current_subnet_cidrs();
    let changed = network_needs_refresh(s.networks.as_deref(), &networks);
    s.networks = Some(networks);
    changed
}

/// Network watch callback lands on the UI thread through `AppHandle::update`.
fn network_watch_triggered(s: &mut State, tx: &mut Tx) {
    let changed = refresh_network_cache(s);
    if changed {
        refresh_receiver(s);
    }
    sync_menu(s);
    if !rune::is_headless() {
        sync_tray(s);
    }
    schedule_wake(s, tx, Instant::now());
}

fn spawn_relieve_memory() {
    if cfg!(test) || rune::is_headless() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("lanslice-gui relieve".to_string())
        .spawn(platform::relieve_memory);
}

fn refresh_receiver(s: &State) {
    if let Some(backend) = &s.backend {
        backend.send(Command::RefreshReceiver);
    }
}

fn tray_model(s: &State) -> TrayModel {
    let receiving = s.quick_share && !s.read_only;
    TrayModel {
        device_name: match s.device_input.text.trim() {
            "" => s.default_device_name.clone(),
            name => name.to_string(),
        },
        receiving,
        read_only: s.read_only,
        visible: receiving && s.quick_state.available,
        pending: s.quick_state.incoming.len(),
        sharing_link: s.sharing.is_some(),
        start_at_login: matches!(
            s.login_item,
            Some(LoginItemStatus::Enabled | LoginItemStatus::RequiresApproval)
        ),
        start_at_login_enabled: !s.login_item_busy
            && s.login_item.is_some_and(LoginItemStatus::is_supported),
    }
}

fn tray_action(s: &mut State, action: TrayAction, tx: &mut Tx) {
    match action {
        TrayAction::Open | TrayAction::ReviewIncoming => show_window(s),
        TrayAction::ToggleReceiving => menu_toggle_receiving(s, tx),
        TrayAction::ToggleStartAtLogin => {
            let on = tray_model(s).start_at_login;
            set_start_at_login(s, !on);
        }
        TrayAction::StopSharing => stop_share(s, tx),
        TrayAction::OpenFolder => open_received_folder_or_window(s, tx),
        TrayAction::Settings => {
            open_settings_from_menu(s, tx);
            show_window(s);
        }
        TrayAction::Quit => tx.quit(),
    }
}

/// Reveal the received-files folder; show the window only to explain a failure.
fn open_received_folder_or_window(s: &mut State, tx: &mut Tx) {
    s.banner = None;
    menu_open_received_folder(s, tx);
    if s.banner.is_some() {
        show_window(s);
    }
}

fn notification_clicked(s: &mut State, action: ClickAction, tx: &mut Tx) {
    match action {
        ClickAction::Accept(id) => accept_incoming(s, &id),
        ClickAction::Decline(id) => reject_incoming(s, &id),
        ClickAction::Open => show_window(s),
        ClickAction::Reveal(key) => {
            let paths = s.notify_tracker.paths_for(&key);
            reveal_received(s, &paths, tx);
        }
    }
}

/// Select the received files, or open their folder when they have moved.
fn reveal_received(s: &mut State, paths: &[PathBuf], tx: &mut Tx) {
    if !platform::reveal_files(paths) {
        open_received_folder_or_window(s, tx);
    }
}

fn is_waiting(s: &State, request: &str) -> bool {
    s.quick_state.incoming.iter().any(|r| r.id == request)
}

fn card_action(s: &mut State, action: CardAction, tx: &mut Tx) {
    match action {
        // A press can cross with the sender giving up.
        CardAction::Accept(id) if is_waiting(s, &id) => accept_incoming(s, &id),
        CardAction::Decline(id) if is_waiting(s, &id) => reject_incoming(s, &id),
        CardAction::Accept(_) | CardAction::Decline(_) => {}
        CardAction::Dismiss(subject) => s.deck.dismiss(&subject),
        CardAction::Open => show_window(s),
        CardAction::Reveal(subject, paths) => {
            reveal_received(s, &paths, tx);
            s.deck.dismiss(&subject);
        }
    }
    sync_card(s);
    schedule_wake(s, tx, Instant::now());
}

/// The card can be drawn on this system, as far as is known.
fn card_usable(s: &State) -> bool {
    s.notifications && s.card.as_ref().is_some_and(|card| card.failure().is_none())
}

/// Bring the card in line with the deck.
fn sync_card(s: &mut State) {
    if s.app_handle().is_none() {
        return;
    }
    let next = if card_usable(s) {
        s.deck.current()
    } else {
        None
    };
    let palettes = (s.active_palette(false), s.active_palette(true));
    let palettes_changed = s.card_palettes != Some(palettes);
    if next == s.card_shown && !(palettes_changed && next.is_some()) {
        return;
    }
    let Some(card) = &s.card else { return };
    let was_hidden = s.card_shown.is_none();
    match next.clone() {
        Some((content, waiting)) => {
            let new_stage = s
                .card_shown
                .as_ref()
                .is_none_or(|(shown, _)| !shown.same_stage(&content));
            if new_stage && content.wants_sound() {
                platform::chime();
            }
            card.update(move |c, _| {
                c.palettes = palettes;
                if was_hidden {
                    // Reappearing restarts the Accept guard, even for the same request.
                    c.set(None, 0, Instant::now());
                }
                c.set(Some(content), waiting, Instant::now());
            });
            if was_hidden {
                card.show();
            }
        }
        None => {
            card.hide();
            // No leave event comes from a hidden card.
            s.deck.set_hovered(false, Instant::now());
        }
    }
    s.card_palettes = Some(palettes);
    s.card_shown = next;
}

/// Create the menu bar icon once and keep its menu current.
fn sync_tray(s: &mut State) {
    let model = tray_model(s);
    if let Some(tray) = &mut s.tray {
        tray.update(model);
        return;
    }
    if s.tray_tried {
        return;
    }
    s.tray_tried = true;
    let Some(handle) = s.app_handle() else { return };
    match AppTray::new(model, move |action| {
        handle.update(move |s: &mut State, tx| tray_action(s, action, tx));
    }) {
        Ok(tray) => s.tray = Some(tray),
        Err(e) => eprintln!("lanslice-gui: no menu bar icon: {e}"),
    }
}

/// Notifications and card for the current snapshots. Call when snapshots
/// changed or a tick/deadline is due, not on every unrelated frame.
fn sync_live_ui(s: &mut State, now: Instant) {
    s.deck.sync(&s.quick_state.incoming, &s.stats_snapshot, now);
    let mut ops = s
        .notify_tracker
        .diff(&s.quick_state.incoming, &s.stats_snapshot);
    if !s.notifications {
        ops.retain(|op| matches!(op, notify::Op::Withdraw { .. }));
    }
    let card_usable = card_usable(s);
    notify::apply(&ops, |subject| card_usable && s.deck.covers(subject));
    sync_card(s);
}

/// Ask before the first transfer, but not on top of the first-run guide.
fn ask_notify_permission(s: &mut State) {
    if s.notifications && !s.notify_asked && !s.guide_showing() {
        s.notify_asked = true;
        if let Some(handle) = s.app_handle() {
            rune_notify::request_permission(move |p| {
                handle.update(move |s: &mut State, _| s.notify_permission = Some(p));
            });
        }
    }
}

fn receiver_on(s: &State) -> bool {
    !rune::is_headless() && s.quick_share && !s.read_only
}

/// A Quick Share transfer/receive or a browser transfer is in flight.
fn transfer_running(s: &State) -> bool {
    s.active_transfer().is_some_and(|transfer| !transfer.done)
        || s.quick_state
            .transfer
            .as_ref()
            .is_some_and(|transfer| !transfer.done)
        || !s.stats_snapshot.active.is_empty()
}

/// Work that still needs periodic ticks: transfers/receives, discovery,
/// folder scans, sync-counted follow-ups, queued opened files and the short
/// decay tail after a transfer.
fn work_in_progress(s: &State, now: Instant) -> bool {
    transfer_running(s)
        || s.quick_pending.is_some()
        || s.quick_state.discovering
        || s.folder_scan_inflight
        || s.deck.needs_followup()
        || s.notify_tracker.needs_followup()
        || s.opened_discover
        || !s.pending_opened.is_empty()
        || s.settle_until.is_some_and(|until| now < until)
}

/// The visible speed chart still has bars to scroll out of its 60 s window.
fn chart_scrolling(s: &State) -> bool {
    s.window_shown
        && s.tab == Tab::Activity
        && s.stats.is_some()
        && s.stats_snapshot.series.iter().any(|&bytes| bytes > 0.0)
}

fn poll_cadence(s: &State) -> Duration {
    if s.deck.busy() && s.card_shown.is_some() {
        Duration::from_millis(POLL_CARD_MS)
    } else if !s.window_shown {
        Duration::from_millis(POLL_HIDDEN_MS)
    } else {
        Duration::from_millis(POLL_MS)
    }
}

/// Upcoming wall-clock deadlines (not work cadence).
fn earliest_deadline(s: &State, now: Instant) -> Option<Instant> {
    let mut earliest: Option<Instant> = None;
    let mut consider = |at: Instant| {
        earliest = Some(earliest.map_or(at, |current: Instant| current.min(at)));
    };
    for at in [
        s.notice_until,
        s.copy_until,
        s.reset_until,
        s.relieve_at,
        s.deck.next_deadline(now),
        s.notify_tracker.next_deadline(now),
    ]
    .into_iter()
    .flatten()
    {
        consider(at);
    }
    if s.sharing.is_some() && !s.frozen_listing && s.window_shown && !s.folder_scan_inflight {
        consider(s.last_folder_scan.unwrap_or(now) + FOLDER_REFRESH);
    }
    if chart_scrolling(s) {
        consider(s.chart_synced.unwrap_or(now) + CHART_REFRESH);
    }
    // The menu shows the current network, so a visible window needs it too.
    if !s.network_watch && (receiver_on(s) || s.window_shown) {
        consider(s.network_checked + NETWORK_CHECK);
    }
    if receiver_on(s) {
        consider(s.last_safety_tick + SAFETY_TICK);
    }
    earliest
}

/// Whether a state or card deadline is due now (requires a sync tick).
fn deadline_due(s: &State, now: Instant) -> bool {
    s.notice_until.is_some_and(|until| now >= until)
        || s.copy_until.is_some_and(|until| now >= until)
        || s.reset_until.is_some_and(|until| now >= until)
        || s.deck
            .next_deadline(now)
            .is_some_and(|deadline| now >= deadline)
        || s.notify_tracker
            .next_deadline(now)
            .is_some_and(|deadline| now >= deadline)
        || (chart_scrolling(s) && s.chart_synced.is_none_or(|at| now >= at + CHART_REFRESH))
}

/// The single WAKE_POLL interval: work cadence, else the earliest pending
/// deadline, else a slow safety tick while receiving is on, else no timer.
fn next_wake(s: &State, now: Instant) -> Option<Duration> {
    if work_in_progress(s, now) {
        return Some(poll_cadence(s));
    }
    earliest_deadline(s, now).map(|deadline| deadline.saturating_duration_since(now))
}

fn schedule_wake(s: &mut State, tx: &mut Tx, now: Instant) {
    if work_in_progress(s, now) {
        let duration = poll_cadence(s);
        let target = now + duration;
        // An unrelated frame poll must not push an already armed work timer back.
        if s.wake_work && s.wake_at.is_some_and(|at| at > now && at <= target) {
            return;
        }
        s.wake_at = Some(target);
        s.wake_work = true;
        tx.wake_after_key(WAKE_POLL, duration);
        return;
    }
    s.wake_work = false;
    match next_wake(s, now) {
        Some(duration) => {
            s.wake_at = Some(now + duration);
            tx.wake_after_key(WAKE_POLL, duration);
        }
        None => {
            s.wake_at = None;
            tx.cancel_wake(WAKE_POLL);
        }
    }
}

/// A different, usable network needs a fresh advertisement. The first reading is
/// the network the receiver started on.
fn network_needs_refresh(before: Option<&[String]>, now: &[String]) -> bool {
    !now.is_empty() && before.is_some_and(|b| b != now)
}

/// Pick a built-in theme or `custom`; updates the palette immediately and persists
/// the choice with the rest of the settings.
pub fn select_theme(s: &mut State, theme_id: &str) {
    s.theme = theme_id.to_string();
    s.apply_theme();
    s.dirty = true;
}

pub fn select_theme_mode(s: &mut State, mode: &str) {
    s.theme_mode = theme::ThemeMode::from_setting(mode).id().to_string();
    s.dirty = true;
}

pub fn select_settings_section(s: &mut State, section: SettingsSection) {
    s.settings_section = section;
}

/// Create the starter `theme.json` when missing, then load it. When the file
/// already exists this reloads the user's edits into the running window.
pub fn use_custom_theme_file(s: &mut State) {
    let Some(path) = theme::custom_theme_path() else {
        s.theme_error = Some("No config folder is available for theme.json.".to_string());
        return;
    };
    if !path.is_file() {
        if let Err(e) = theme::write_custom_template(&path) {
            s.theme_error = Some(e);
            return;
        }
    }
    s.theme = theme::CUSTOM_THEME.to_string();
    s.apply_theme();
    s.dirty = true;
}

/// Trust the current IPv4 subnet so incoming files from it are auto-accepted.
pub fn add_current_network(s: &mut State) {
    let networks = lanslice::net::current_subnet_cidrs();
    let shown = s.networks.as_ref().and_then(|n| n.first());
    if shown.is_some() && shown != networks.first() {
        // Never trust a network other than the one the user was shown.
        if refresh_network_cache(s) {
            refresh_receiver(s);
        }
        s.banner = Some(Banner::error(
            "The network just changed. Check it and add it again.",
        ));
        return;
    }
    let Some(cidr) = networks.into_iter().next() else {
        s.banner = Some(Banner::error(
            "No Wi-Fi or Ethernet network was found to trust.",
        ));
        return;
    };
    let mut settings = s.current_settings();
    match settings.add_trusted_network(&cidr) {
        Ok(true) => {
            s.trusted_networks = settings.trusted_networks;
            s.dirty = true;
            s.banner = None;
        }
        Ok(false) => {}
        Err(e) => s.banner = Some(Banner::error(e)),
    }
}

pub fn remove_trusted_network(s: &mut State, idx: usize) {
    if idx < s.trusted_networks.len() {
        s.trusted_networks.remove(idx);
        s.dirty = true;
    }
}

/// Approve an inbound Quick Share request from the GUI.
pub fn accept_incoming(s: &mut State, id: &str) {
    if !s.deck.answered(id, true) {
        return;
    }
    if let Some(backend) = &s.backend {
        backend.send(Command::IncomingAccept(id.to_string()));
    }
    s.quick_state.incoming.retain(|r| r.id != id);
    s.quick_fp = 0;
    s.sync_dirty = true;
    sync_card(s);
}

/// Decline an inbound Quick Share request from the GUI.
pub fn reject_incoming(s: &mut State, id: &str) {
    if !s.deck.answered(id, false) {
        return;
    }
    if let Some(backend) = &s.backend {
        backend.send(Command::IncomingReject(id.to_string()));
    }
    s.quick_state.incoming.retain(|r| r.id != id);
    s.quick_fp = 0;
    s.sync_dirty = true;
    sync_card(s);
}

/// macOS app-menu entry for Settings. If the guide is open, finish it first so
/// the two modal overlays can never stack.
fn open_settings_from_menu(s: &mut State, _tx: &mut Tx) {
    if !s.quick_state.incoming.is_empty() {
        // Keep the approval dialog topmost; Settings can be opened after it
        // is resolved.
        return;
    }
    if s.onboarding.is_some() {
        dismiss_onboarding(s);
    }
    open_settings(s);
}

fn menu_review_incoming(s: &mut State, _tx: &mut Tx) {
    if s.quick_state.incoming.is_empty() {
        return;
    }
    if let Some(handle) = &s.menu_handle {
        handle.open();
    }
}

/// Flip the Quick Share receive setting and persist it. Read-only keeps it off.
pub fn toggle_quick_share(s: &mut State) {
    if s.read_only {
        return;
    }
    s.quick_share = !s.quick_share;
    s.dirty = true;
}

fn menu_toggle_receiving(s: &mut State, _tx: &mut Tx) {
    toggle_quick_share(s);
}

fn control_tile_state_for(read_only: bool, quick_share: bool) -> control_tile::TileState {
    if read_only {
        control_tile::TileState::Locked
    } else if quick_share {
        control_tile::TileState::On
    } else {
        control_tile::TileState::Off
    }
}

fn control_tile_state(s: &State) -> control_tile::TileState {
    control_tile_state_for(s.read_only, s.quick_share)
}

fn sync_control_tile(s: &State) {
    control_tile::publish(control_tile_state(s));
}

/// Apply a tile request to Quick Share under the same conditions as the header
/// switch. Returns whether the setting changed.
fn apply_tile_choice(s: &mut State, wanted: bool) -> bool {
    if ui::header_switch_disabled_reason(s).is_some() || s.quick_share == wanted {
        return false;
    }
    toggle_quick_share(s);
    true
}

/// Apply an optional tile request and always republish the real state so the
/// tile corrects itself after a refused or stale request.
fn handle_tile_request(s: &mut State, tx: &mut Tx, request: Option<bool>) {
    let from_request = request.is_some();
    if let Some(wanted) = request {
        apply_tile_choice(s, wanted);
    }
    if from_request {
        control_tile::publish_from_request(control_tile_state(s));
    } else {
        sync_control_tile(s);
    }
    s.sync_dirty = true;
    schedule_wake(s, tx, Instant::now());
    tx.wake_after_key(WAKE_POLL, Duration::ZERO);
}

fn menu_add_current_network(s: &mut State, _tx: &mut Tx) {
    add_current_network(s);
}

fn menu_open_received_folder(s: &mut State, tx: &mut Tx) {
    let settings = s.current_settings();
    let dir = match settings.ensure_folder() {
        Ok(dir) => dir,
        Err(e) => {
            s.banner = Some(Banner::error(e));
            return;
        }
    };
    if let Err(e) = tx.reveal_path(&dir) {
        s.banner = Some(Banner::error(format!(
            "Could not open the received-files folder: {e}"
        )));
    }
}

fn menu_noop(_s: &mut State, _tx: &mut Tx) {}

/// Native menu items shared by the app menu and the Receiving menu. On macOS
/// Settings lives in the application menu (⌘,) instead of a titlebar gear.
fn menu_items_for_state(s: &State) -> Vec<rune::MenuItem<State>> {
    #[cfg(target_os = "macos")]
    {
        let mut items = vec![rune::MenuItem::new("Settings…", open_settings_from_menu)
            .id("settings")
            .key_equivalent("cmd+,".parse().expect("valid cmd+, shortcut"))];

        let pending = s.quick_state.incoming.len();
        let mut receiving = vec![
            rune::MenuItem::new("Review Incoming Transfer…", menu_review_incoming)
                .id("receiving-review")
                .enabled(pending > 0)
                .key_equivalent("cmd+shift+a".parse().expect("valid cmd+shift+a shortcut")),
            rune::MenuItem::separator(),
            rune::MenuItem::new("Receive via Quick Share", menu_toggle_receiving)
                .id("receiving-toggle")
                .checked(s.quick_share && !s.read_only)
                .enabled(!s.read_only),
        ];

        let current = s
            .networks
            .as_deref()
            .and_then(|networks| networks.first())
            .cloned();
        let current_trusted = current.as_ref().is_some_and(|cur| {
            s.trusted_networks.iter().any(|saved| {
                lanslice::net::normalize_ipv4_cidr(saved).ok().as_deref()
                    == lanslice::net::normalize_ipv4_cidr(cur).ok().as_deref()
            })
        });
        let add_current = rune::MenuItem::new("Add Current Network", menu_add_current_network)
            .id("receiving-add-current-network")
            .enabled(current.is_some() && !current_trusted);

        let mut trusted_children: Vec<rune::MenuItem<State>> = vec![
            add_current,
            rune::MenuItem::new(
                format!("Manage Trusted Networks… ({})", s.trusted_networks.len()),
                open_settings_from_menu,
            )
            .id("receiving-manage-trusted"),
        ];
        if !s.trusted_networks.is_empty() {
            trusted_children.push(rune::MenuItem::separator());
            for (idx, network) in s.trusted_networks.iter().enumerate() {
                trusted_children.push(
                    rune::MenuItem::new(network.clone(), menu_noop)
                        .id(format!("receiving-trusted-{idx}"))
                        .checked(true)
                        .enabled(false),
                );
            }
        }
        receiving.push(
            rune::MenuItem::submenu("Trusted Networks", trusted_children)
                .id("receiving-trusted")
                .menu("Receiving"),
        );
        receiving.push(rune::MenuItem::separator());
        receiving.push(
            rune::MenuItem::new("Open Received Files Folder", menu_open_received_folder)
                .id("receiving-open-folder")
                .enabled(!s.folder.trim().is_empty()),
        );
        receiving.push(
            rune::MenuItem::new("Choose Received Files Folder…", choose_folder)
                .id("receiving-choose-folder"),
        );

        for item in receiving {
            items.push(item.menu("Receiving"));
        }
        items
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = s;
        Vec::new()
    }
}

fn menu_fingerprint(s: &State) -> u64 {
    let mut h = DefaultHasher::new();
    s.quick_share.hash(&mut h);
    s.read_only.hash(&mut h);
    s.folder.hash(&mut h);
    s.trusted_networks.hash(&mut h);
    let pending: Vec<&str> = s
        .quick_state
        .incoming
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    pending.hash(&mut h);
    s.networks.hash(&mut h);
    h.finish()
}

fn sync_menu(s: &mut State) {
    #[cfg(target_os = "macos")]
    {
        if rune::is_headless() {
            return;
        }
        let fp = menu_fingerprint(s);
        if s.menu_fp == fp && fp != 0 {
            return;
        }
        let Some(handle) = s.menu_handle.clone() else {
            return;
        };
        let items = menu_items_for_state(s);
        if handle.set_menu(items).is_ok() {
            s.menu_fp = fp;
            let _ = handle.take_menu_errors();
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = s;
    }
}

pub fn close_settings(s: &mut State) {
    s.settings_open = false;
}

pub fn open_onboarding(s: &mut State) {
    s.settings_open = false;
    s.onboarding = Some(0);
    s.onboarding_replay = true;
}

pub fn dismiss_onboarding(s: &mut State) {
    s.onboarded = true;
    s.dirty = true;
    s.onboarding = None;
    s.onboarding_replay = false;
}

pub fn onboarding_next(s: &mut State) {
    match s.onboarding {
        Some(step) if step < 3 => s.onboarding = Some(step + 1),
        Some(_) => dismiss_onboarding(s),
        None => {}
    }
}

pub fn onboarding_back(s: &mut State) {
    if let Some(step) = s.onboarding {
        if step > 0 {
            s.onboarding = Some(step - 1);
        }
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
            s.items_fp = 0;
            s.refresh_folder();
        }
        Ok(None) => {}
        Err(e) => s.banner = Some(Banner::error(format!("Folder picker failed: {e}"))),
    });
}

pub fn choose_files(s: &mut State, tx: &mut Tx) {
    if s.active_transfer().is_some() || s.quick_pending == Some(QuickPending::Send) {
        return;
    }
    if s.send_files.len() >= MAX_SEND_FILES {
        set_notice(s, "You can send up to 200 files at once.", true);
        return;
    }
    let options = rune::FileDialogOptions {
        title: "Choose files to send".into(),
        ..Default::default()
    };
    tx.open_files(options, |s: &mut State, result, _tx| match result {
        Ok(Some(files)) => add_paths(s, &files),
        Ok(None) => {}
        Err(e) => set_notice(s, format!("File picker failed: {e}"), true),
    });
}

pub fn add_paths(s: &mut State, paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let mut seen_paths: HashSet<PathBuf> = s
        .send_files
        .iter()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
        .collect();
    let mut seen_names: HashSet<String> = s
        .send_files
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
        .map(|n| n.to_lowercase())
        .collect();

    let mut pending: Vec<(PathBuf, u64)> = Vec::new();
    let mut added = 0usize;
    let mut folders = 0usize;
    let mut duplicate: Option<String> = None;
    let mut over_limit = false;
    let mut read_error: Option<String> = None;

    for path in paths {
        let md = match std::fs::metadata(path) {
            Ok(md) => md,
            Err(e) => {
                read_error
                    .get_or_insert_with(|| format!("Could not add \"{}\": {e}", path.display()));
                continue;
            }
        };
        if md.is_dir() {
            folders += 1;
            continue;
        }
        if !md.is_file() {
            read_error.get_or_insert_with(|| {
                format!("Could not add \"{}\": not a regular file", path.display())
            });
            continue;
        }
        let canonical = match std::fs::canonicalize(path) {
            Ok(canonical) => canonical,
            Err(e) => {
                read_error
                    .get_or_insert_with(|| format!("Could not add \"{}\": {e}", path.display()));
                continue;
            }
        };
        if seen_paths.contains(&canonical) {
            continue;
        }
        let name = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let lower = name.to_lowercase();
        if seen_names.contains(&lower) {
            duplicate.get_or_insert(name);
            continue;
        }
        if s.send_files.len() + added >= MAX_SEND_FILES {
            over_limit = true;
            continue;
        }
        seen_paths.insert(canonical.clone());
        seen_names.insert(lower);
        pending.push((canonical, md.len()));
        added += 1;
    }

    for (canonical, size) in pending {
        s.send_files.push(canonical.clone());
        s.send_sizes.insert(canonical, size);
    }

    if over_limit {
        set_notice(s, "You can send up to 200 files at once.", true);
    } else if let Some(name) = duplicate {
        set_notice(
            s,
            format!("Two files are both named \"{name}\". Rename one or send them separately."),
            true,
        );
    } else if folders > 0 && added == 0 {
        set_notice(s, "Folders can't be sent. Choose individual files.", true);
    } else if folders > 0 {
        let noun = if added == 1 { "file" } else { "files" };
        set_notice(
            s,
            format!("Folders can't be sent. Added {added} {noun} instead."),
            true,
        );
    } else if let Some(err) = read_error {
        set_notice(s, err, true);
    } else {
        clear_notice(s);
    }
}

pub fn remove_send_file(s: &mut State, idx: usize) {
    if idx >= s.send_files.len() {
        return;
    }
    let removed = s.send_files.remove(idx);
    s.send_sizes.remove(&removed);
    if s.send_files.is_empty() {
        s.send_selected = None;
    }
    clear_notice(s);
    maybe_stop_send_only(s);
}

pub fn clear_send_files(s: &mut State) {
    s.send_files.clear();
    s.send_sizes.clear();
    s.send_selected = None;
    clear_notice(s);
    maybe_stop_send_only(s);
}

/// Stop the send-only engine once there is nothing left to send (and no link
/// share using the same engine).
fn maybe_stop_send_only(s: &mut State) {
    if s.sharing.is_none()
        && s.quick.is_some()
        && s.send_files.is_empty()
        && !s.transfer_active()
        && s.quick_pending != Some(QuickPending::Send)
    {
        if let Some(backend) = &s.backend {
            backend.send(Command::StopSendOnly);
        }
    }
}

pub fn drop_files(s: &mut State, files: &[PathBuf], _tx: &mut Tx) {
    if s.tab != Tab::Send || has_modal(s) || files.is_empty() {
        return;
    }
    if s.active_transfer().is_some() || s.quick_pending == Some(QuickPending::Send) {
        s.dropping_files = false;
        return;
    }
    s.dropping_files = false;
    add_paths(s, files);
}

pub fn drop_hover(s: &mut State, over: bool, _tx: &mut Tx) {
    s.dropping_files = over && s.tab == Tab::Send && !has_modal(s) && s.active_transfer().is_none();
}

fn send_busy(s: &State) -> bool {
    s.transfer_active()
        || matches!(
            s.quick_pending,
            Some(QuickPending::Send | QuickPending::Cancel)
        )
}

fn stage_opened_files(s: &mut State, paths: &[PathBuf], tx: &mut Tx) {
    if s.active_transfer().is_some_and(|t| t.done) {
        send_more(s, tx);
    }
    add_paths(s, paths);
}

fn request_opened_discover(s: &mut State) {
    s.opened_discover = !s.send_files.is_empty()
        && s.quick_share_enabled()
        && !s.quick_state.discovering
        && !matches!(
            s.quick_pending,
            Some(QuickPending::Discover | QuickPending::Qr)
        );
}

/// Consume the discovery wish once the files are staged and the backend can take it.
fn take_opened_discover(s: &mut State, backend_ready: bool) -> bool {
    if !s.opened_discover {
        return false;
    }
    if s.send_files.is_empty() || !s.quick_share_enabled() || s.quick_state.discovering {
        s.opened_discover = false;
        return false;
    }
    if !backend_ready || send_busy(s) {
        return false;
    }
    if matches!(
        s.quick_pending,
        Some(QuickPending::Discover | QuickPending::Qr)
    ) {
        s.opened_discover = false;
        return false;
    }
    s.opened_discover = false;
    true
}

fn flush_opened_discover(s: &mut State, tx: &mut Tx) -> bool {
    let backend_ready = s.backend.is_some();
    if !take_opened_discover(s, backend_ready) {
        return false;
    }
    // `quick_discover` clears the notice; a validation error from `add_paths`
    // must stay visible.
    let keep_notice = s
        .send_notice
        .as_ref()
        .filter(|n| n.is_error)
        .cloned()
        .map(|notice| (notice, s.notice_until));
    quick_discover(s, false, tx);
    if let Some((notice, until)) = keep_notice {
        s.send_notice = Some(notice);
        s.notice_until = until;
    }
    true
}

/// Files handed to the app from Finder's Share menu or `open -a`.
pub fn files_opened(s: &mut State, paths: &[PathBuf], tx: &mut Tx) {
    if paths.is_empty() {
        return;
    }
    show_window(s);
    close_settings(s);
    if s.onboarding.is_some() {
        dismiss_onboarding(s);
    }
    select_tab(s, Tab::Send);
    if send_busy(s) || !s.pending_opened.is_empty() {
        s.pending_opened.extend_from_slice(paths);
        let n = s.pending_opened.len();
        let noun = if n == 1 { "file" } else { "files" };
        set_notice(
            s,
            format!("{n} {noun} will be added when this transfer finishes."),
            false,
        );
        return;
    }
    stage_opened_files(s, paths, tx);
    request_opened_discover(s);
}

pub fn quick_discover(s: &mut State, with_qr: bool, _tx: &mut Tx) {
    if !s.quick_share_enabled() || s.send_files.is_empty() {
        return;
    }
    if s.transfer_active()
        || matches!(
            s.quick_pending,
            Some(QuickPending::Send | QuickPending::Cancel)
        )
    {
        return;
    }
    if s.backend.is_none() {
        return;
    }
    let device_name = {
        let trimmed = s.device_input.text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };
    clear_notice(s);
    s.quick_pending = Some(if with_qr {
        QuickPending::Qr
    } else {
        QuickPending::Discover
    });
    s.transfer_dismissed = false;
    if let Some(backend) = &s.backend {
        backend.send(Command::QuickDiscover {
            with_qr,
            device_name,
        });
    }
}

pub fn quick_stop(s: &mut State, _tx: &mut Tx) {
    if s.quick.is_none() || s.backend.is_none() {
        return;
    }
    s.quick_pending = Some(QuickPending::Stop);
    if let Some(backend) = &s.backend {
        backend.send(Command::QuickStop);
    }
}

pub fn quick_cancel(s: &mut State, _tx: &mut Tx) {
    if s.quick.is_none() || s.backend.is_none() {
        return;
    }
    s.quick_pending = Some(QuickPending::Cancel);
    if let Some(backend) = &s.backend {
        backend.send(Command::QuickCancel);
    }
}

pub fn quick_send(s: &mut State, _tx: &mut Tx) {
    if s.quick_pending.is_some() || s.transfer_active() {
        return;
    }
    let Some(device_id) = s.send_selected.clone() else {
        set_notice(s, "Choose a nearby device first.", true);
        return;
    };
    if !s.quick_state.devices.iter().any(|d| d.id == device_id) {
        set_notice(s, "Choose a nearby device first.", true);
        return;
    }
    if s.send_files.is_empty() {
        set_notice(s, "Choose at least one file to send.", true);
        return;
    }
    if s.backend.is_none() {
        return;
    }
    let files = s.send_files.clone();
    clear_notice(s);
    s.quick_submitted = files.clone();
    s.retry_files = files.clone();
    s.retry_device = Some(device_id.clone());
    s.quick_pending = Some(QuickPending::Send);
    s.transfer_dismissed = false;
    if let Some(backend) = &s.backend {
        backend.send(Command::QuickSend {
            device_id,
            paths: files,
        });
    }
}

pub fn send_more(s: &mut State, _tx: &mut Tx) {
    s.send_files.clear();
    s.send_sizes.clear();
    s.send_selected = None;
    s.retry_files.clear();
    s.retry_device = None;
    s.quick_submitted.clear();
    s.quick_pending = None;
    clear_notice(s);
    s.dropping_files = false;
    s.transfer_dismissed = true;
    maybe_stop_send_only(s);
}

pub fn retry_send(s: &mut State, tx: &mut Tx) {
    let retry_files = std::mem::take(&mut s.retry_files);
    let retry_device = s.retry_device.clone();
    if s.send_files.is_empty() {
        for path in retry_files {
            if let Ok(md) = std::fs::metadata(&path) {
                if md.is_file() && !s.send_files.contains(&path) {
                    s.send_sizes.insert(path.clone(), md.len());
                    s.send_files.push(path);
                }
            }
        }
    }
    s.send_selected = retry_device.filter(|id| s.quick_state.devices.iter().any(|d| &d.id == id));
    s.retry_files = s.send_files.clone();
    s.retry_device = s.send_selected.clone();
    s.quick_submitted.clear();
    clear_notice(s);
    let device_still_listed = s.send_selected.is_some();
    // If the failed transfer is still showing, hide it locally and return to
    // the devices list without restarting discovery when the target is still
    // available; otherwise discover again.
    s.transfer_dismissed = device_still_listed;
    if !device_still_listed {
        quick_discover(s, false, tx);
    }
}

pub fn select_tab(s: &mut State, tab: Tab) {
    s.tab = tab;
    if tab != Tab::Activity {
        s.reset_confirm = false;
        s.reset_until = None;
    }
    if tab != Tab::Send {
        s.dropping_files = false;
    }
}

pub fn refresh_listing(s: &mut State) {
    let _ = s.refresh_folder();
}

pub fn copy_link(s: &mut State, tx: &mut Tx) {
    let Some(url) = s.sharing.as_ref().map(|info| info.url.clone()) else {
        return;
    };
    tx.copy(url);
    s.copy_status = Some("Link copied".to_string());
    s.copy_until = Some(Instant::now() + Duration::from_secs(COPY_SECS));
}

pub fn open_browser(s: &mut State, tx: &mut Tx) {
    let Some(url) = s.sharing.as_ref().map(|info| info.url.clone()) else {
        return;
    };
    if let Err(e) = tx.open_url(&url) {
        s.banner = Some(Banner::error(format!("Could not open the browser: {e}")));
    }
}

pub fn reveal_folder(s: &mut State, tx: &mut Tx) {
    let root = s.active_root();
    if root.as_os_str().is_empty() {
        return;
    }
    if let Err(e) = tx.reveal_path(&root) {
        s.banner = Some(Banner::error(format!("Could not reveal the folder: {e}")));
    }
}

pub fn reset_stats(s: &mut State, _tx: &mut Tx) {
    if s.reset_confirm {
        s.reset_confirm = false;
        s.reset_until = None;
        if let Some(backend) = &s.backend {
            backend.send(Command::ResetStats);
        }
        s.stats_snapshot = StatsSnapshot::default();
        s.stats_fp = s
            .stats
            .as_ref()
            .map(|stats| stats_fingerprint(&stats.snapshot()))
            .unwrap_or(0);
    } else {
        s.reset_confirm = true;
        s.reset_until = Some(Instant::now() + Duration::from_secs(RESET_CONFIRM_SECS));
    }
}

pub fn keys(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let is_escape = matches!(ev.key, Key::Escape) && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;

    if has_modal(s) {
        if !is_escape {
            return false;
        }
        if !s.quick_state.incoming.is_empty() {
            // An incoming transfer needs an explicit Accept or Decline.
            return true;
        }
        if s.onboarding.is_some() {
            dismiss_onboarding(s);
        } else {
            s.settings_open = false;
            if s.reset_confirm {
                s.reset_confirm = false;
                s.reset_until = None;
            }
        }
        return true;
    }

    if is_escape {
        if s.reset_confirm {
            s.reset_confirm = false;
            s.reset_until = None;
            return true;
        }
        return false;
    }

    if is_guide_shortcut(ev, tx) {
        open_onboarding(s);
        return true;
    }

    if chord_matches("mod+,", ev, tx) {
        open_settings(s);
        return true;
    }

    let mod_return = chord_matches("mod+enter", ev, tx) || chord_matches("mod+return", ev, tx);
    if mod_return {
        match s.tab {
            Tab::Send => {
                if can_send(s) {
                    quick_send(s, tx);
                    return true;
                }
                return false;
            }
            Tab::ShareLink => {
                if s.busy != Busy::Idle {
                    return false;
                }
                if s.sharing.is_some() {
                    stop_share(s, tx);
                    return true;
                }
                if !s.folder.trim().is_empty() {
                    start_share(s, tx);
                    return true;
                }
                return false;
            }
            Tab::Activity => return false,
        }
    }

    if chord_matches("mod+o", ev, tx) {
        if s.tab == Tab::Send
            && s.active_transfer().is_none()
            && s.quick_pending != Some(QuickPending::Send)
            && s.send_files.len() < MAX_SEND_FILES
        {
            choose_files(s, tx);
            return true;
        }
        return false;
    }

    if chord_matches("mod+d", ev, tx) {
        if s.tab == Tab::Send
            && !s.send_files.is_empty()
            && s.quick_share_enabled()
            && !s.transfer_active()
            && !matches!(
                s.quick_pending,
                Some(QuickPending::Send | QuickPending::Cancel)
            )
        {
            quick_discover(s, false, tx);
            return true;
        }
        return false;
    }

    if chord_matches("mod+c", ev, tx) {
        if s.tab == Tab::ShareLink && s.sharing.is_some() && !tx.text_focused() {
            copy_link(s, tx);
            return true;
        }
        return false;
    }

    if chord_matches("mod+r", ev, tx) {
        if s.tab == Tab::ShareLink && s.sharing.is_some() {
            refresh_listing(s);
            return true;
        }
        return false;
    }

    false
}

fn chord_matches(spec: &str, ev: &KeyEvent, tx: &Tx) -> bool {
    Chord::parse(spec).is_ok_and(|chord| chord.matches_tx(ev, tx))
}

fn is_guide_shortcut(ev: &KeyEvent, tx: &Tx) -> bool {
    chord_matches("mod+shift+/", ev, tx)
        || (ev.mods.cmd && ev.mods.shift && matches!(ev.key, Key::Command('?') | Key::Command('/')))
}

fn can_send(s: &State) -> bool {
    if s.send_files.is_empty() || s.transfer_active() {
        return false;
    }
    if matches!(
        s.quick_pending,
        Some(QuickPending::Send | QuickPending::Cancel)
    ) {
        return false;
    }
    let Some(id) = s.send_selected.as_ref() else {
        return false;
    };
    s.quick_state.devices.iter().any(|d| &d.id == id)
}

// ---------------------------------------------------------------------------
// Backend events + polling
// ---------------------------------------------------------------------------

fn current_receiver_settings(s: &State) -> Option<ReceiveSettings> {
    if !s.quick_share || s.read_only || s.folder.trim().is_empty() {
        return None;
    }
    let device = s.device_input.text.trim();
    let dir = crate::settings::expand_folder_path(&s.folder)
        .unwrap_or_else(|| PathBuf::from(s.folder.trim()));
    Some(ReceiveSettings {
        dir,
        device_name: if device.is_empty() {
            None
        } else {
            Some(device.to_string())
        },
        trusted_networks: s.trusted_networks.clone(),
    })
}

fn receiver_config_key(s: &State) -> u64 {
    let mut h = DefaultHasher::new();
    let cfg = current_receiver_settings(s);
    cfg.as_ref()
        .map(|c| c.dir.to_string_lossy().to_string())
        .hash(&mut h);
    cfg.as_ref()
        .and_then(|c| c.device_name.clone())
        .hash(&mut h);
    let mut trusted = s.trusted_networks.clone();
    trusted.sort();
    trusted.hash(&mut h);
    h.finish()
}

fn handle_event(s: &mut State, ev: Event) {
    match ev {
        Event::Started { info, quick, stats } => {
            let had_active_send = s.transfer_active();
            let stats_snapshot = stats.snapshot();
            let stats_fp = stats_fingerprint(&stats_snapshot);
            s.busy = Busy::Idle;
            s.sharing = Some(*info);
            s.quick = quick;
            s.quick_state = s
                .quick
                .as_ref()
                .map(|q| q.snapshot())
                .unwrap_or_else(QuickStateView::unavailable);
            s.quick_fp = s
                .quick
                .as_ref()
                .map(|_| quick_fingerprint(&s.quick_state))
                .unwrap_or(0);
            s.stats = Some(stats);
            s.stats_snapshot = stats_snapshot;
            s.stats_fp = stats_fp;
            s.qr_image = None;
            s.qr_settled = false;
            s.quick_qr_url = None;
            s.quick_qr_image = None;
            s.quick_qr_settled = false;
            s.quick_pending = None;
            s.quick_submitted.clear();
            if had_active_send {
                s.retry_files.clear();
                s.retry_device = None;
                set_notice(s, "Transfer cancelled because link sharing started.", false);
            }
            s.send_notice = None;
            s.notice_until = None;
            s.dropping_files = false;
            s.transfer_dismissed = false;
            s.copy_status = None;
            s.copy_until = None;
            s.banner = None;
            s.items_fp = 0;
            s.frozen_listing = false;
            s.folder_scan_inflight = false;
            s.last_folder_scan = None;
            s.refresh_folder();
            if had_active_send {
                set_notice(s, "Transfer cancelled because link sharing started.", false);
            }
        }
        Event::StartFailed(msg) => {
            s.busy = Busy::Idle;
            s.quick = None;
            s.quick_state = QuickStateView::unavailable();
            s.quick_fp = 0;
            s.quick_pending = None;
            s.transfer_dismissed = false;
            s.banner = Some(Banner::error(msg));
        }
        Event::Stopped => {
            if let Some(stats) = &s.stats {
                let snap = stats.snapshot();
                s.stats_fp = stats_fingerprint(&snap);
                s.stats_snapshot = snap;
            }
            s.busy = Busy::Idle;
            s.stats = None;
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
            s.quick_submitted.clear();
            s.dropping_files = false;
            s.transfer_dismissed = false;
            s.copy_status = None;
            s.copy_until = None;
            s.banner = None;
            s.items_fp = 0;
            s.frozen_listing = false;
            s.folder_scan_inflight = false;
            s.last_folder_scan = None;
            s.refresh_folder();
        }
        Event::ReceiverFailed(msg) => {
            s.receiver_banner = Some(msg.clone());
            s.banner = Some(Banner::error(msg));
            s.quick = None;
            s.quick_state = QuickStateView::unavailable();
            s.quick_fp = 0;
            s.quick_pending = None;
            s.quick_submitted.clear();
            s.dropping_files = false;
            s.transfer_dismissed = false;
        }
        Event::QuickStopped => {
            s.quick = None;
            s.quick_state = QuickStateView::unavailable();
            s.quick_fp = 0;
            s.quick_pending = None;
            s.quick_qr_url = None;
            s.quick_qr_image = None;
            s.quick_qr_settled = false;
        }
        Event::QuickReady { quick, stats } => {
            let failure = s.receiver_banner.take();
            if failure.is_some() && s.banner.as_ref().map(|b| &b.text) == failure.as_ref() {
                s.banner = None;
            }
            let snapshot = quick.snapshot();
            let stats_snapshot = stats.snapshot();
            s.quick_fp = quick_fingerprint(&snapshot);
            s.quick_state = snapshot;
            s.quick = Some(quick);
            s.stats_fp = stats_fingerprint(&stats_snapshot);
            s.stats_snapshot = stats_snapshot;
            s.stats = Some(stats);
            s.transfer_dismissed = false;
        }
        Event::QuickResult(result) => {
            let pending = s.quick_pending.take();
            match result {
                Ok(()) => {
                    if pending == Some(QuickPending::Send) {
                        let submitted = std::mem::take(&mut s.quick_submitted);
                        s.send_files.retain(|p| !submitted.contains(p));
                        for p in &submitted {
                            s.send_sizes.remove(p);
                        }
                        s.send_selected = None;
                    }
                    s.quick_submitted.clear();
                    // Starting a search must not hide why some files weren't added.
                    let searching =
                        matches!(pending, Some(QuickPending::Discover | QuickPending::Qr));
                    if !(searching && s.send_notice.as_ref().is_some_and(|n| n.is_error)) {
                        clear_notice(s);
                    }
                    s.transfer_dismissed = false;
                }
                Err(e) => {
                    s.quick_submitted.clear();
                    set_notice(s, e, true);
                }
            }
        }
        Event::StatsReset => {
            s.stats_snapshot = StatsSnapshot::default();
            s.stats_fp = 0;
        }
        Event::Changed => {}
    }
}

pub fn setup(s: &mut State, waker: Waker) {
    if !rune::is_headless() {
        // The default received-files folder is created/rechecked at startup.
        if let Err(e) = s.current_settings().ensure_folder() {
            s.banner = Some(Banner::error(e));
        }
        s.receiver_key_sent = None;
    }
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
    if !rune::is_headless() {
        s.network_checked = Instant::now();
        s.last_safety_tick = Instant::now();
        let networks = lanslice::net::current_subnet_cidrs();
        s.networks = Some(networks);
        s.network_watch = match s.app_handle() {
            Some(handle) => platform::watch_network(move || {
                let handle = handle.clone();
                handle.update(move |s: &mut State, tx: &mut Tx| {
                    network_watch_triggered(s, tx);
                });
            }),
            None => false,
        };
        refresh_login_item(s);
        refresh_share_menu(s);
        refresh_control_tile(s);
        recheck_control_tile_later(s);
    }
    sync_control_tile(s);
    s.menu_fp = 0;
    sync_menu(s);
    if !rune::is_headless() {
        sync_tray(s);
    }
}

fn apply_folder_scan(s: &mut State, scan: FolderScan) -> bool {
    if scan.root != s.active_root() || scan.include_hidden != s.active_include_hidden() {
        return false;
    }
    match scan.result {
        Ok(items) => {
            let fp = items_fingerprint(&items);
            if fp != s.items_fp || s.items_error.is_some() {
                s.items = items;
                s.items_error = None;
                s.items_fp = fp;
                true
            } else {
                false
            }
        }
        Err(e) => {
            let msg = format!("Cannot read this folder: {e}");
            if s.items_error.as_deref() != Some(msg.as_str()) || !s.items.is_empty() {
                s.items.clear();
                s.items_error = Some(msg);
                s.items_fp = 0;
                true
            } else {
                false
            }
        }
    }
}

pub fn poll(s: &mut State, _t: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let now = Instant::now();
    let mut data_changed = false;

    // Rune reports real visibility (hidden, minimised and covered count as
    // hidden) through the same runtime flag; on_visibility keeps it between polls.
    let visible = tx.window_visible();
    if visible && !s.window_shown {
        s.force_sync = true;
    }
    s.window_shown = visible;
    let due_tick = s.wake_at.is_some_and(|at| now >= at);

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
        data_changed = true;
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
        data_changed = true;
    }

    // Add files handed over while a transfer was running once it finishes.
    if !s.pending_opened.is_empty() && !send_busy(s) {
        let paths = std::mem::take(&mut s.pending_opened);
        stage_opened_files(s, &paths, tx);
        request_opened_discover(s);
        changed = true;
    }

    // Apply completed off-thread folder scans.
    let scans: Vec<FolderScan> = match &s.folder_rx {
        Some(rx) => rx.try_iter().collect(),
        None => Vec::new(),
    };
    for scan in scans {
        s.folder_scan_inflight = false;
        if apply_folder_scan(s, scan) {
            changed = true;
        }
    }

    if s.dirty {
        save_settings(s);
    }

    // Match native menus/dialogs/window chrome to the selected appearance
    // mode: Light/Dark force chrome, while Automatic follows the system.
    // Headless snapshots never touch the host appearance.
    let mode = theme::ThemeMode::from_setting(&s.theme_mode);
    let mode_id = mode.id();
    if !rune::is_headless() && s.native_scheme != Some(mode_id) {
        if let Some(handle) = &s.menu_handle {
            handle.set_color_scheme(match mode {
                theme::ThemeMode::Light => rune::ColorScheme::Light,
                theme::ThemeMode::Dark => rune::ColorScheme::Dark,
                theme::ThemeMode::Auto => rune::ColorScheme::System,
            });
            s.native_scheme = Some(mode_id);
        }
    }

    // Keep the always-on Quick Share receiver in sync with settings once the
    // Settings/onboarding overlays are closed. Headless snapshots never touch
    // the network.
    if !rune::is_headless() && s.backend.is_some() && !s.settings_open && !s.guide_showing() {
        let key = receiver_config_key(s);
        if s.receiver_key_sent != Some(key) {
            let cfg = current_receiver_settings(s);
            let mut cfg = cfg;
            if let Some(settings) = cfg.as_mut() {
                match s.current_settings().ensure_folder() {
                    Ok(path) => settings.dir = path,
                    Err(e) => {
                        s.banner = Some(Banner::error(e));
                        cfg = None;
                    }
                }
            }
            if let Some(backend) = &s.backend {
                backend.send(Command::ConfigureReceiver(cfg));
            }
            s.receiver_key_sent = Some(key);
        }
    }

    // Files opened from Finder discover devices after the receiver config
    // above is queued, so a cold launch doesn't race it.
    if flush_opened_discover(s, tx) {
        changed = true;
    }

    // Render the canonical SVG logo in the header so the in-app mark, web
    // favicon and Dock/Cmd+Tab icon are the same artwork.
    if s.logo_image.is_none() {
        if let Some(cache) = &s.cache {
            s.logo_image = Some(cache.load(LOGO_SVG.to_vec()));
            s.logo_settled = false;
            changed = true;
        }
    }
    if !s.logo_settled {
        if let Some(img) = &s.logo_image {
            if img.size().is_some() || img.error().is_some() {
                s.logo_settled = true;
                changed = true;
            }
        }
    }

    // Decode the browser-share QR from the SVG the session produced.
    if let Some(info) = s.sharing.clone() {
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
    }

    // Skip snapshot, fingerprint, deck and tracker work unless data changed,
    // a deadline is due, a work tick is due, visibility/power forced a refresh,
    // or a local setting that drives notifications changed.
    let notifications_changed = s.notifications != s.notifications_applied;
    if notifications_changed {
        s.notifications_applied = s.notifications;
    }
    let force_sync = std::mem::take(&mut s.force_sync) || std::mem::take(&mut s.sync_dirty);
    let heavy_run = data_changed
        || deadline_due(s, now)
        || (due_tick && work_in_progress(s, now))
        || force_sync
        || notifications_changed;

    let was_running = transfer_running(s);
    let history_before = s
        .stats_snapshot
        .history
        .first()
        .map(|entry| (entry.id.clone(), entry.finished_unix_ms));

    if heavy_run {
        // Poll the Quick Share engine, whether it belongs to a link share or a
        // send-only session.
        if let Some(quick) = s.quick.clone() {
            let snapshot = quick.snapshot();
            let fp = quick_fingerprint(&snapshot);
            if fp != s.quick_fp {
                s.quick_fp = fp;
                s.quick_state = snapshot;
                changed = true;
            }
            if let Some(selected) = s.send_selected.clone() {
                let listed = s.quick_state.devices.iter().any(|d| d.id == selected);
                if !listed {
                    let transient = s.quick_state.discovering || s.quick_pending.is_some();
                    if !(transient && s.quick_state.devices.is_empty()) {
                        s.send_selected = None;
                        changed = true;
                    }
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

        s.chart_synced = Some(now);
        // Poll session stats while an engine is attached.
        if let Some(stats) = s.stats.clone() {
            let snapshot = stats.snapshot();
            let fp = stats_fingerprint(&snapshot);
            if fp != s.stats_fp {
                s.stats_fp = fp;
                s.stats_snapshot = snapshot;
                changed = true;
            }
        }

        // Clear timed notices and confirmations.
        if s.notice_until.is_some_and(|until| now >= until) {
            s.notice_until = None;
            if s.send_notice.take().is_some() {
                changed = true;
            }
        }
        if s.copy_until.is_some_and(|until| now >= until) {
            s.copy_until = None;
            if s.copy_status.take().is_some() {
                changed = true;
            }
        }
        if s.reset_until.is_some_and(|until| now >= until) {
            s.reset_until = None;
            if s.reset_confirm {
                s.reset_confirm = false;
                changed = true;
            }
        }

        // Speed/ETA and the activity chart keep settling for a few seconds after
        // the last transfer; schedule one memory relief pass after it ends.
        let running = transfer_running(s);
        let history_after = s
            .stats_snapshot
            .history
            .first()
            .map(|entry| (entry.id.clone(), entry.finished_unix_ms));
        let history_added = match (&history_before, &history_after) {
            (Some(before), Some(after)) => before != after,
            (None, Some(_)) => true,
            _ => false,
        };
        if running {
            s.settle_until = Some(now + SETTLE_DURATION);
        } else if was_running || history_added {
            s.settle_until = Some(now + SETTLE_DURATION);
            s.relieve_at = Some(now + RELIEVE_DELAY);
        }

        if !rune::is_headless() {
            sync_live_ui(s, now);
        }
    } // heavy_run

    // A card/QR image loaded off-thread settles on a waker poll; this is
    // cheap and not snapshot/fingerprint work.
    if !s.quick_qr_settled {
        if let Some(img) = &s.quick_qr_image {
            if img.size().is_some() || img.error().is_some() {
                s.quick_qr_settled = true;
                changed = true;
            }
        }
    }

    // Auto-refresh the folder listing while a share link is visible.
    if s.sharing.is_some() && s.window_shown && !s.frozen_listing && !s.folder_scan_inflight {
        let due = s
            .last_folder_scan
            .is_none_or(|at| now.saturating_duration_since(at) >= FOLDER_REFRESH);
        if due {
            if let (Some(folder_tx), Some(waker)) = (s.folder_tx.clone(), s.waker.clone()) {
                let root = s.active_root();
                let include_hidden = s.active_include_hidden();
                s.folder_scan_inflight = true;
                s.last_folder_scan = Some(now);
                let send_tx = folder_tx.clone();
                let scan_root = root.clone();
                let spawned = rune::task::spawn("lanslice-gui list folder", move || {
                    let result = list_folder(&scan_root, include_hidden);
                    let _ = send_tx.send(FolderScan {
                        root: scan_root,
                        include_hidden,
                        result,
                    });
                    waker();
                });
                if spawned.is_err() {
                    // Could not get a worker thread: scan directly instead of
                    // never refreshing the list.
                    s.folder_scan_inflight = false;
                    let result = list_folder(&root, include_hidden);
                    if apply_folder_scan(
                        s,
                        FolderScan {
                            root,
                            include_hidden,
                            result,
                        },
                    ) {
                        changed = true;
                    }
                }
            } else {
                s.last_folder_scan = Some(now);
                if s.refresh_folder() {
                    changed = true;
                }
            }
        }
    }

    // One memory-relief pass about 5 s after the last transfer ends.
    if s.relieve_at.is_some_and(|at| now >= at) {
        s.relieve_at = None;
        spawn_relieve_memory();
    }

    // Safety tick and the slow network fallback when no OS watcher exists.
    let safety_due =
        receiver_on(s) && now.saturating_duration_since(s.last_safety_tick) >= SAFETY_TICK;
    let network_fallback_due = !s.network_watch
        && (receiver_on(s) || s.window_shown)
        && now.saturating_duration_since(s.network_checked) >= NETWORK_CHECK;
    if safety_due || network_fallback_due {
        if safety_due {
            s.last_safety_tick = now;
        }
        let networks_changed = refresh_network_cache(s);
        if networks_changed {
            refresh_receiver(s);
        }
    }

    // Keep-awake helper: only call when the wanted value changes, plus on the
    // safety tick so a dead helper is restarted.
    if !rune::is_headless() {
        let wanted = s.keep_awake && s.quick_share && !s.read_only;
        if s.keep_awake_applied != Some(wanted) || safety_due {
            s.keep_awake_hold.set(wanted);
            s.keep_awake_applied = Some(wanted);
        }
    }

    if !rune::is_headless() {
        ask_notify_permission(s);
    }
    sync_control_tile(s);
    sync_menu(s);
    if !rune::is_headless() {
        sync_tray(s);
    }

    schedule_wake(s, tx, Instant::now());

    changed
}

// ---------------------------------------------------------------------------
// Scenes for headless snapshots
// ---------------------------------------------------------------------------

const DEMO_URL: &str = "https://192.168.1.24:45120/s/7Hk2mQ9vR4xLpN8sT1wYzA/";

const DEMO_FINGERPRINT: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const DEMO_FOLDER: &str = "~/Downloads/Lanslice";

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
        root: PathBuf::from(DEMO_FOLDER),
        folder_name: "Lanslice".into(),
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
        fingerprint: DEMO_FINGERPRINT.into(),
        cert_der: Vec::new(),
        read_only: false,
        include_hidden: false,
        max_upload: None,
    }
}

fn demo_devices() -> Vec<DeviceView> {
    vec![
        DeviceView {
            id: "pixel-9".into(),
            name: "Pixel 9".into(),
            label: "Pixel 9".into(),
            kind: "lan",
        },
        DeviceView {
            id: "pixel-7a".into(),
            name: "Pixel 7a".into(),
            label: "Pixel 7a [QR]".into(),
            kind: "qr",
        },
    ]
}

fn demo_history_entry(
    id: &str,
    kind: TransferKind,
    name: &str,
    files: u64,
    bytes: u64,
    duration_secs: f64,
) -> HistoryEntryView {
    HistoryEntryView {
        id: id.into(),
        kind,
        name: name.into(),
        files,
        bytes,
        duration_secs,
        speed_bps: if duration_secs > 0.0 {
            bytes as f64 / duration_secs
        } else {
            0.0
        },
        ok: true,
        cancelled: false,
        finished_unix_ms: 1_797_430_000_000,
        paths: Vec::new(),
    }
}

fn demo_series() -> Vec<f64> {
    let mut series = Vec::with_capacity(60);
    for i in 0..60 {
        if i == 44 {
            series.push(22_400_000.0);
        } else {
            let d = (i as i64 - 44).abs().min(40) as u64;
            let envelope = 4_000_000 + (16_000_000 * (40 - d)) / 40;
            let jitter = ((i as u64 * 37 + 11) % 15) * 100_000;
            let v = (envelope + jitter).min(22_300_000);
            series.push((v / 100_000) as f64 * 100_000.0);
        }
    }
    series
}

fn demo_activity_snapshot() -> StatsSnapshot {
    let directions = vec![
        DirectionStats {
            kind: TransferKind::BrowserUpload,
            files: 5,
            bytes: 82_400_000,
        },
        DirectionStats {
            kind: TransferKind::BrowserDownload,
            files: 2,
            bytes: 34_100_000,
        },
        DirectionStats {
            kind: TransferKind::QuickSend,
            files: 3,
            bytes: 96_000_000,
        },
        DirectionStats {
            kind: TransferKind::QuickReceive,
            files: 2,
            bytes: 36_100_000,
        },
    ];
    let active = vec![ActiveTransferView {
        id: "quick-send-active".into(),
        kind: TransferKind::QuickSend,
        name: "Pixel 9".into(),
        files: 2,
        done_bytes: 18_200_000,
        total_bytes: Some(36_400_000),
        speed_bps: 18_200_000.0,
        eta_secs: Some(1.0),
        percent: Some(50.0),
        elapsed_secs: 1.0,
    }];
    let history = vec![
        demo_history_entry(
            "hist-1",
            TransferKind::BrowserUpload,
            "IMG_2041.HEIC",
            1,
            18_200_000,
            2.1,
        ),
        demo_history_entry(
            "hist-2",
            TransferKind::QuickReceive,
            "Pixel 7a",
            2,
            36_100_000,
            3.0,
        ),
        demo_history_entry(
            "hist-3",
            TransferKind::BrowserDownload,
            "report.pdf",
            1,
            19_800_000,
            1.9,
        ),
        demo_history_entry(
            "hist-4",
            TransferKind::QuickSend,
            "Pixel 9",
            3,
            96_000_000,
            5.4,
        ),
        demo_history_entry(
            "hist-5",
            TransferKind::BrowserUpload,
            "clip.mp4",
            1,
            21_400_000,
            2.4,
        ),
        demo_history_entry(
            "hist-6",
            TransferKind::BrowserUpload,
            "design-spec.pdf",
            1,
            12_800_000,
            1.7,
        ),
        demo_history_entry(
            "hist-7",
            TransferKind::BrowserDownload,
            "archive.zip",
            1,
            14_300_000,
            1.5,
        ),
        demo_history_entry(
            "hist-8",
            TransferKind::BrowserUpload,
            "cover.png",
            1,
            15_600_000,
            1.8,
        ),
        demo_history_entry(
            "hist-9",
            TransferKind::BrowserUpload,
            "budget.xlsx",
            1,
            14_400_000,
            1.7,
        ),
    ];
    StatsSnapshot {
        elapsed_secs: 18.0,
        total_files: 12,
        total_bytes: 248_600_000,
        files_per_sec: 0.67,
        current_bps: 18_200_000.0,
        average_bps: 13_800_000.0,
        peak_bps: 22_400_000.0,
        directions,
        active,
        history,
        series: demo_series(),
    }
}

fn scene_idle(s: &mut State) {
    s.tab = Tab::Send;
    s.settings_open = false;
    s.onboarding = None;
    s.onboarding_replay = false;
    s.reset_confirm = false;
    s.folder = DEMO_FOLDER.into();
    s.device_input = TextEdit::new("");
    s.port_input = TextEdit::new("");
    s.limit_input = TextEdit::new("");
    s.read_only = false;
    s.include_hidden = false;
    s.quick_share = true;
    s.trusted_networks.clear();
    s.onboarded = true;
    s.settings_section = SettingsSection::Appearance;
    s.theme = theme::DEFAULT_THEME.to_string();
    s.theme_mode = "light".to_string();
    s.apply_theme();
    s.dirty = false;
    s.sharing = None;
    s.quick = None;
    s.quick_state = QuickStateView::unavailable();
    s.stats = None;
    s.stats_snapshot = StatsSnapshot::default();
    s.logo_image = None;
    s.logo_settled = false;
    s.qr_image = None;
    s.qr_settled = false;
    s.quick_qr_url = None;
    s.quick_qr_image = None;
    s.quick_qr_settled = false;
    s.items = demo_items();
    s.items_error = None;
    s.items_fp = 1;
    s.frozen_listing = true;
    s.send_files.clear();
    s.send_sizes.clear();
    s.send_selected = None;
    s.quick_pending = None;
    s.send_notice = None;
    s.dropping_files = false;
    s.retry_files.clear();
    s.retry_device = None;
    s.pending_opened.clear();
    s.opened_discover = false;
    s.busy = Busy::Idle;
    s.banner = None;
    s.copy_status = None;

    s.backend = None;
    s.cache = None;
    s.waker = None;
    s.folder_tx = None;
    s.folder_rx = None;
    s.folder_scan_inflight = false;
    s.last_folder_scan = None;
    s.stats_fp = 0;
    s.quick_fp = 0;
    s.quick_submitted.clear();
    s.notice_until = None;
    s.copy_until = None;
    s.reset_until = None;
    s.transfer_dismissed = false;
    s.receiver_key_sent = None;
    s.window_shown = false;
    s.network_watch = true;
    s.network_checked = Instant::now();
    s.last_safety_tick = Instant::now();
    s.keep_awake_applied = None;
    s.notifications_applied = s.notifications;
    s.sync_dirty = false;
    s.wake_at = None;
    s.wake_work = false;
    s.settle_until = None;
    s.relieve_at = None;
    s.force_sync = false;
}

fn scene_onboarding(s: &mut State) {
    scene_idle(s);
    s.onboarded = false;
    s.onboarding = Some(0);
    s.onboarding_replay = false;
}

fn scene_sharing(s: &mut State) {
    scene_idle(s);
    s.tab = Tab::ShareLink;
    s.sharing = Some(demo_share(true));
}

fn scene_send(s: &mut State) {
    scene_idle(s);
    s.tab = Tab::Send;
    s.quick_state = QuickStateView {
        available: true,
        discovering: false,
        qr_url: None,
        devices: demo_devices(),
        transfer: None,
        incoming: Vec::new(),
    };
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
}

fn scene_activity(s: &mut State) {
    scene_idle(s);
    s.tab = Tab::Activity;
    s.sharing = Some(demo_share(true));
    s.stats = None;
    s.stats_snapshot = demo_activity_snapshot();
}

fn scene_settings(s: &mut State) {
    s.login_item = Some(LoginItemStatus::Disabled);
    s.share_menu = platform::ShareMenu::Off;
    s.control_tile = platform::ShareMenu::On;
    s.control_tile_busy = false;
    s.notify_permission = Some(rune_notify::Permission::Allowed);
    scene_sharing(s);
    s.settings_open = true;
}

fn scene_trusted(s: &mut State) {
    scene_settings(s);
    s.settings_section = SettingsSection::QuickShare;
    s.trusted_networks = vec!["192.168.0.0/24".into()];
}

fn scene_incoming(s: &mut State) {
    scene_idle(s);
    s.quick_state.available = true;
    s.quick_state.incoming = vec![IncomingRequestView {
        id: "incoming-demo".into(),
        from: "Pixel 9".into(),
        files: vec![
            "IMG_2041.HEIC".into(),
            "trip-notes.md".into(),
            "boarding-pass.pdf".into(),
        ],
        total_bytes: 18_642_944,
        pin: Some("4821".into()),
    }];
}

fn scene_midnight(s: &mut State) {
    scene_activity(s);
    s.theme = theme::DEFAULT_THEME.to_string();
    s.theme_mode = "dark".to_string();
    s.apply_theme();
}

fn scene_ocean(s: &mut State) {
    scene_sharing(s);
    s.theme = "ocean".into();
    s.theme_mode = "light".to_string();
    s.apply_theme();
}

fn main() {
    // When launched from a mounted DMG, offer to install or update in
    // Applications before anything else (including settings) is touched.
    if !cfg!(test) && !rune::is_headless() && updater::run() == updater::Outcome::Exit {
        return;
    }
    // macOS keeps one process per bundle; elsewhere a second launch (for example
    // after starting at login) brings the running window forward instead.
    #[cfg(not(target_os = "macos"))]
    if !rune::is_headless() && !rune::single_instance("dev.lanslice.gui") {
        return;
    }
    let mut spec = AppSpec::<State> {
        fonts: &[
            include_bytes!("../../web/assets/fonts/manrope-latin.woff2"),
            include_bytes!("../../web/assets/fonts/jetbrains-mono-latin.woff2"),
        ],
        families: ("Manrope", "JetBrains Mono"),
        scenes: &[
            ("idle", scene_idle),
            ("send", scene_send),
            ("sharing", scene_sharing),
            ("activity", scene_activity),
            ("onboarding", scene_onboarding),
            ("settings", scene_settings),
            ("trusted", scene_trusted),
            ("incoming", scene_incoming),
            ("midnight", scene_midnight),
            ("ocean", scene_ocean),
        ],
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("lanslice", (1080.0, 820.0), State::default, ui::view)
    };
    spec.min_size = Some((900.0, 640.0));
    // macOS uses the native traffic lights centered in the 44 pt titlebar;
    // other platforms keep Rune's custom frame and the header's own buttons.
    #[cfg(target_os = "macos")]
    let titlebar = rune::Titlebar::new(44.0);
    #[cfg(not(target_os = "macos"))]
    let titlebar = rune::Titlebar::new(44.0).controls(false);
    let mut app = rune::App::new(spec)
        .titlebar(titlebar)
        .on_open_files(files_opened)
        .on_key_capture(keys)
        // Whether to show a window is only known once launch finishes: see
        // `platform::on_launch`.
        .windowless()
        .release_gpu_when_closed()
        .release_gpu_when_minimized(Duration::from_secs(30))
        .on_close(window_closed)
        .on_reopen(reopened)
        .on_power(power_changed)
        .on_visibility(window_visibility)
        .on_quit(|s, _tx| {
            // A change made just before quitting, such as for an update.
            if s.dirty {
                save_settings(s);
            }
            control_tile::clear();
        });
    let handle = app.handle();
    let initial_state = State::default();
    let actions = handle.clone();
    let hovers = handle.clone();
    let transfer_card = app.overlay(
        card::overlay_spec(),
        card::CardState::new(
            (
                initial_state.active_palette(false),
                initial_state.active_palette(true),
            ),
            Arc::new(move |action| {
                actions.update(move |s: &mut State, tx| card_action(s, action, tx));
            }),
            Arc::new(move |inside| {
                hovers.update(move |s: &mut State, tx: &mut Tx| {
                    s.deck.set_hovered(inside, Instant::now());
                    schedule_wake(s, tx, Instant::now());
                });
            }),
        ),
    );
    if !rune::is_headless() {
        platform::prevent_app_nap();
        let clicks = handle.clone();
        rune_notify::on_click(move |click| {
            let action = notify::parse_click(&click);
            clicks.update(move |s: &mut State, tx| notification_clicked(s, action, tx));
        });
        let launch = handle.clone();
        let launch_request: Arc<std::sync::Mutex<Option<bool>>> =
            Arc::new(std::sync::Mutex::new(None));
        let launch_hint = launch_request.clone();
        let launch_apply = launch_request.clone();
        platform::on_launch(
            move |background| {
                if background {
                    launch.set_dock_icon(false);
                } else {
                    rune::prewarm_gpu();
                    launch.open();
                }
                let request = launch_apply.lock().ok().and_then(|mut slot| slot.take());
                if let Some(wanted) = request {
                    let update = launch.clone();
                    update.update(move |s: &mut State, tx: &mut Tx| {
                        handle_tile_request(s, tx, Some(wanted));
                    });
                }
                let observe = launch.clone();
                control_tile::observe(move || {
                    let request = control_tile::take_request();
                    let update = observe.clone();
                    update.update(move |s: &mut State, tx: &mut Tx| {
                        handle_tile_request(s, tx, request);
                    });
                });
            },
            move || {
                let request = control_tile::take_request();
                let found = request.is_some();
                if let Ok(mut slot) = launch_hint.lock() {
                    *slot = request;
                }
                found
            },
        );
    }
    let initial_menu = menu_items_for_state(&initial_state);
    for item in initial_menu {
        app = app.menu_item(item);
    }
    app = app.init(move || {
        let mut state = initial_state;
        state.menu_handle = Some(handle);
        state.card = Some(transfer_card);
        state
    });
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn key_event(key: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key, mods }
    }

    #[test]
    fn scene_states_have_deterministic_summaries() {
        let mut s = State::default();

        scene_idle(&mut s);
        assert_eq!(s.tab, Tab::Send);
        assert!(s.onboarded);
        assert!(s.onboarding.is_none());
        assert!(!s.settings_open);
        assert!(!s.read_only);
        assert!(!s.include_hidden);
        assert!(s.quick_share);
        assert_eq!(s.folder, DEMO_FOLDER);
        assert_eq!(s.theme, "cream");
        assert_eq!(s.theme_mode, "light");
        assert_eq!(s.theme_name, "Cream");
        assert_eq!(s.settings_section, SettingsSection::Appearance);
        assert_eq!(
            s.active_palette(false),
            theme::builtin_variant("cream", false).unwrap()
        );
        assert_eq!(
            s.active_palette(true),
            theme::builtin_variant("cream", false).unwrap(),
            "explicit Light mode ignores the system appearance"
        );
        assert!(s.theme_error.is_none());
        assert_eq!(s.active_folder_name(), "Lanslice");
        assert_eq!(s.active_path_label(), "~/Downloads/Lanslice");
        assert_eq!(s.counts(), (4, 2, 22_183_688));
        assert!(s.sharing.is_none());
        assert!(s.quick.is_none());
        assert!(s.frozen_listing);
        assert!(s.send_files.is_empty());
        assert_eq!(s.stats_snapshot.total_files, 0);

        scene_send(&mut s);
        assert_eq!(s.tab, Tab::Send);
        assert!(s.sharing.is_none());
        assert!(s.onboarding.is_none());
        assert!(s.onboarded);
        assert!(s.quick_state.available);
        assert!(!s.quick_state.discovering);
        assert_eq!(s.quick_state.devices.len(), 2);
        assert_eq!(s.quick_state.devices[0].id, "pixel-9");
        assert_eq!(s.quick_state.devices[1].kind, "qr");
        assert_eq!(s.send_selected.as_deref(), Some("pixel-9"));
        assert_eq!(s.send_files.len(), 2);
        assert_eq!(s.send_total_bytes(), 18_897_756);
        assert!(s.active_transfer().is_none());

        scene_sharing(&mut s);
        assert_eq!(s.tab, Tab::ShareLink);
        assert_eq!(s.sharing.as_ref().unwrap().url, DEMO_URL);
        assert!(s.sharing.as_ref().unwrap().quick_ready);
        assert_eq!(s.sharing.as_ref().unwrap().port, 45120);
        assert_eq!(s.sharing.as_ref().unwrap().iface.as_deref(), Some("en0"));
        assert_eq!(s.counts(), (4, 2, 22_183_688));
        assert_eq!(s.items.len(), 6);
        assert!(s.quick.is_none());
        assert!(s.copy_status.is_none());

        scene_activity(&mut s);
        assert_eq!(s.tab, Tab::Activity);
        assert!(s.sharing.is_some());
        assert!(s.quick.is_none());
        assert!(s.stats.is_none());
        let snap = &s.stats_snapshot;
        assert_eq!(snap.total_files, 12);
        assert_eq!(snap.total_bytes, 248_600_000);
        assert!((snap.files_per_sec - 0.67).abs() < 1e-9);
        assert!((snap.average_bps - 13_800_000.0).abs() < 1e-6);
        assert!((snap.peak_bps - 22_400_000.0).abs() < 1e-6);
        assert!((snap.current_bps - 18_200_000.0).abs() < 1e-6);
        assert_eq!(snap.series.len(), 60);
        assert_eq!(
            snap.series.iter().cloned().fold(f64::MIN, f64::max),
            snap.peak_bps
        );
        assert_eq!(snap.active.len(), 1);
        assert_eq!(snap.active[0].kind, TransferKind::QuickSend);
        assert_eq!(snap.active[0].name, "Pixel 9");
        assert_eq!(snap.active[0].eta_secs, Some(1.0));
        assert_eq!(snap.directions.len(), 4);
        assert_eq!(snap.directions[0].files, 5);
        assert_eq!(snap.directions[0].bytes, 82_400_000);
        assert_eq!(snap.directions[1].files, 2);
        assert_eq!(snap.directions[1].bytes, 34_100_000);
        assert_eq!(snap.directions[2].files, 3);
        assert_eq!(snap.directions[2].bytes, 96_000_000);
        assert_eq!(snap.directions[3].files, 2);
        assert_eq!(snap.directions[3].bytes, 36_100_000);
        assert_eq!(snap.history.len(), 9);
        let history_files = |kind: TransferKind| -> u64 {
            snap.history
                .iter()
                .filter(|h| h.kind == kind)
                .map(|h| h.files)
                .sum()
        };
        let history_bytes = |kind: TransferKind| -> u64 {
            snap.history
                .iter()
                .filter(|h| h.kind == kind)
                .map(|h| h.bytes)
                .sum()
        };
        for direction in &snap.directions {
            assert_eq!(history_files(direction.kind), direction.files);
            assert_eq!(history_bytes(direction.kind), direction.bytes);
        }
        assert_eq!(snap.history[3].kind, TransferKind::QuickSend);
        assert_eq!(snap.history[3].name, "Pixel 9");

        scene_onboarding(&mut s);
        assert_eq!(s.tab, Tab::Send);
        assert!(!s.onboarded);
        assert_eq!(s.onboarding, Some(0));
        assert!(!s.onboarding_replay);
        assert!(!s.settings_open);
        assert!(s.sharing.is_none());

        scene_trusted(&mut s);
        assert_eq!(s.settings_section, SettingsSection::QuickShare);
        assert_eq!(s.trusted_networks, vec!["192.168.0.0/24".to_string()]);

        scene_settings(&mut s);
        assert!(s.settings_open);
        assert_eq!(s.settings_section, SettingsSection::Appearance);
        assert_eq!(s.tab, Tab::ShareLink);
        assert!(s.sharing.is_some());
        assert!(s.onboarded);
        assert!(s.onboarding.is_none());
        assert_eq!(s.folder, DEMO_FOLDER);
        assert!(!s.read_only);
        assert!(s.quick_share);
    }

    #[test]
    fn theme_scenes_and_selection_update_palette() {
        let mut s = State::default();
        scene_midnight(&mut s);
        assert_eq!(s.theme, "cream");
        assert_eq!(s.theme_mode, "dark");
        assert_eq!(s.theme_name, "Cream");
        assert!(s.active_dark(false));
        assert_eq!(
            s.active_palette(false),
            theme::builtin_variant("cream", true).unwrap()
        );

        scene_ocean(&mut s);
        assert_eq!(s.theme, "ocean");
        assert_eq!(s.theme_mode, "light");
        assert_eq!(s.theme_name, "Ocean");
        assert!(!s.active_dark(true));
        assert_eq!(
            s.active_palette(false),
            theme::builtin_variant("ocean", false).unwrap()
        );

        // Automatic mode follows the system appearance; explicit modes override it.
        scene_idle(&mut s);
        s.dirty = false;
        select_theme(&mut s, "ocean");
        select_theme_mode(&mut s, "auto");
        assert_eq!(s.theme_mode, "auto");
        assert_eq!(s.current_settings().theme_mode, "auto");
        assert!(!s.active_dark(false));
        assert!(s.active_dark(true));
        assert_eq!(
            s.active_palette(true),
            theme::builtin_variant("ocean", true).unwrap()
        );
        assert!(s.dirty);

        s.dirty = false;
        select_theme_mode(&mut s, "dark");
        assert!(s.active_dark(false));
        assert!(s.dirty);
        select_theme_mode(&mut s, "light");
        assert!(!s.active_dark(true));

        // Settings sections are switchable.
        select_settings_section(&mut s, SettingsSection::Advanced);
        assert_eq!(s.settings_section, SettingsSection::Advanced);
        select_settings_section(&mut s, SettingsSection::QuickShare);
        assert_eq!(s.settings_section, SettingsSection::QuickShare);

        // Unknown theme names fall back to Cream and surface a readable error.
        s.dirty = false;
        select_theme(&mut s, "not-a-theme");
        assert_eq!(s.theme_name, "Cream");
        assert_eq!(
            s.active_palette(false),
            theme::builtin_variant("cream", false).unwrap()
        );
        assert!(s
            .theme_error
            .as_deref()
            .unwrap_or("")
            .contains("not-a-theme"));
        assert!(s.dirty);
    }

    #[test]
    fn add_paths_validates_and_reports_notices() {
        let mut s = State::default();
        scene_idle(&mut s);
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        std::fs::write(&a, b"hello").unwrap();
        std::fs::write(&b, b"world!").unwrap();

        add_paths(&mut s, &[a.clone(), a.clone(), b.clone()]);
        assert_eq!(s.send_files.len(), 2);
        assert_eq!(s.send_total_bytes(), 11);
        assert!(s.send_notice.is_none());
        assert_eq!(s.send_files[0], std::fs::canonicalize(&a).unwrap());

        // Duplicate basename case-insensitive. Put the file in a subfolder so
        // macOS's case-insensitive filesystem keeps both paths distinct.
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let upper = sub.join("A.txt");
        std::fs::write(&upper, b"x").unwrap();
        add_paths(&mut s, &[upper]);
        assert_eq!(s.send_files.len(), 2);
        assert_eq!(
            s.send_notice.as_ref().unwrap().text,
            "Two files are both named \"A.txt\". Rename one or send them separately."
        );
        assert!(s.send_notice.as_ref().unwrap().is_error);
        assert!(s.notice_until.is_some());

        // Folder only.
        remove_send_file(&mut s, 0);
        remove_send_file(&mut s, 0);
        add_paths(&mut s, std::slice::from_ref(&sub));
        assert!(s.send_files.is_empty());
        assert_eq!(
            s.send_notice.as_ref().unwrap().text,
            "Folders can't be sent. Choose individual files."
        );

        // Mixed folder and file.
        add_paths(&mut s, &[sub, a.clone()]);
        assert_eq!(s.send_files.len(), 1);
        assert_eq!(
            s.send_notice.as_ref().unwrap().text,
            "Folders can't be sent. Added 1 file instead."
        );

        // Over 200 files.
        clear_send_files(&mut s);
        let many: Vec<PathBuf> = (0..201)
            .map(|i| {
                let p = dir.path().join(format!("many-{i}.txt"));
                std::fs::write(&p, b"z").unwrap();
                p
            })
            .collect();
        add_paths(&mut s, &many);
        assert_eq!(s.send_files.len(), 200);
        assert_eq!(
            s.send_notice.as_ref().unwrap().text,
            "You can send up to 200 files at once."
        );
    }

    #[test]
    fn timed_notices_copy_and_reset_confirm_clear_in_poll() {
        let mut s = State::default();
        scene_idle(&mut s);
        set_notice(&mut s, "hello", false);
        s.copy_status = Some("Link copied".into());
        s.copy_until = Some(Instant::now());
        s.reset_confirm = true;
        s.reset_until = Some(Instant::now());
        s.notice_until = Some(Instant::now());
        let mut tx = Tx::default();
        let changed = poll(&mut s, 0.0, &mut tx);
        assert!(changed);
        assert!(s.send_notice.is_none());
        assert!(s.copy_status.is_none());
        assert!(!s.reset_confirm);
    }

    #[test]
    fn app_icon_uses_the_same_logo_geometry_as_the_web_brand() {
        let favicon = include_str!("../../web/assets/favicon.svg");
        let icon = include_str!("../icon.svg");
        let shared_shapes = [
            r##"<rect width="64" height="64" rx="16" fill="#1c1814"/>"##,
            r##"<circle cx="32" cy="32" r="19" fill="none" stroke="#f7efe2" stroke-opacity=".28" stroke-width="2.6"/>"##,
            r##"<path d="M32 32V13a19 19 0 0 1 14.55 6.79z" fill="#ff5a1f"/>"##,
            r##"<path d="M32 32l14.55-12.21A19 19 0 0 1 50.07 26.13z" fill="#ff8a55"/>"##,
            r##"<circle cx="32" cy="32" r="4.6" fill="#f7efe2"/>"##,
            r##"<circle cx="46.55" cy="19.79" r="2.4" fill="#f7efe2"/>"##,
        ];
        for shape in shared_shapes {
            assert!(favicon.contains(shape), "favicon is missing {shape}");
            assert!(icon.contains(shape), "app icon is missing {shape}");
        }
        assert!(icon.contains(r#"viewBox="0 0 1024 1024""#));
        assert!(icon.contains(r#"transform="translate(96 96) scale(13)""#));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_menu_exposes_settings_and_receiving_items() {
        let mut s = State::default();
        scene_idle(&mut s);
        let mut tx = Tx::default();
        let items = menu_items_for_state(&s);
        let settings = items
            .iter()
            .find(|i| i.item_id() == "settings")
            .expect("settings item");
        assert_eq!(settings.title(), "Settings…");
        assert!(matches!(settings.location(), rune::MenuLocation::App));
        assert_eq!(
            settings
                .key_equivalent_shortcut()
                .expect("Settings shortcut")
                .to_string(),
            "super+comma"
        );
        let receiving = items
            .iter()
            .find(|i| i.item_id() == "receiving-trusted")
            .expect("receiving menu");
        assert!(receiving.is_submenu());
        let flat: Vec<_> = items
            .iter()
            .flat_map(|i| std::iter::once(i).chain(i.children().into_iter().flatten()))
            .collect();
        let toggle = flat
            .iter()
            .find(|i| i.item_id() == "receiving-toggle")
            .expect("receiving toggle");
        assert!(toggle.is_checked());
        assert!(toggle.is_enabled());
        let review = flat
            .iter()
            .find(|i| i.item_id() == "receiving-review")
            .expect("review item");
        assert!(!review.is_enabled(), "disabled without a pending request");
        let trusted = receiving.children().expect("trusted submenu children");
        assert_eq!(trusted[0].item_id(), "receiving-add-current-network");

        assert!(settings.invoke(&mut s, &mut tx));
        assert!(s.settings_open);
        s.settings_open = false;

        // Choosing Settings while the guide is open dismisses the guide first
        // so the two overlays never stack.
        scene_onboarding(&mut s);
        assert!(settings.invoke(&mut s, &mut tx));
        assert!(s.settings_open);
        assert!(s.onboarding.is_none());
        assert!(s.onboarded);
        s.settings_open = false;

        // Review becomes enabled with a pending incoming transfer; Settings
        // stays out of the way until the approval modal is resolved.
        s.quick_state
            .incoming
            .push(lanslice::quick::IncomingRequestView {
                id: "req-1".into(),
                from: "Pixel 9".into(),
                files: vec!["photo.jpg".into()],
                total_bytes: 1234,
                pin: Some("4821".into()),
            });
        let items = menu_items_for_state(&s);
        let review = items
            .iter()
            .find(|i| i.item_id() == "receiving-review")
            .unwrap();
        assert!(review.is_enabled());
        assert!(review.invoke(&mut s, &mut tx));
        assert!(settings.invoke(&mut s, &mut tx));
        assert!(!s.settings_open, "Settings must not open over approval");

        // Trusted-network reflection and toggling.
        s.quick_state.incoming.clear();
        s.trusted_networks = vec!["192.168.0.0/24".into()];
        let items = menu_items_for_state(&s);
        let trusted = items
            .iter()
            .find(|i| i.item_id() == "receiving-trusted")
            .unwrap();
        let children = trusted.children().unwrap();
        assert!(children
            .iter()
            .any(|c| c.title() == "192.168.0.0/24" && c.is_checked()));
        s.quick_share = true;
        let toggle = items
            .iter()
            .find(|i| i.item_id() == "receiving-toggle")
            .unwrap();
        assert!(toggle.invoke(&mut s, &mut tx));
        assert!(!s.quick_share);
        assert!(s.dirty);
    }

    #[test]
    fn keys_resolve_shortcuts() {
        let mut s = State::default();
        scene_idle(&mut s);
        let mut tx = Tx::default();

        // Cmd+, opens Settings; Esc closes it; page shortcuts are suppressed while modal.
        assert!(keys(
            &mut s,
            &key_event(Key::Command(','), Mods::CMD),
            &mut tx
        ));
        assert!(s.settings_open);
        assert!(!keys(
            &mut s,
            &key_event(Key::Command('o'), Mods::CMD),
            &mut tx
        ));
        assert!(keys(&mut s, &key_event(Key::Escape, Mods::NONE), &mut tx));
        assert!(!s.settings_open);

        // Cmd+Shift+/ opens the replay guide at step 1.
        assert!(keys(
            &mut s,
            &key_event(Key::Command('?'), Mods::CMD | Mods::SHIFT),
            &mut tx
        ));
        assert_eq!(s.onboarding, Some(0));
        assert!(s.onboarding_replay);
        assert!(keys(&mut s, &key_event(Key::Escape, Mods::NONE), &mut tx));
        assert!(s.onboarding.is_none());
        assert!(s.onboarded);

        // Esc cancels a pending reset confirm on Activity.
        scene_activity(&mut s);
        s.reset_confirm = true;
        s.reset_until = Some(Instant::now() + Duration::from_secs(4));
        assert!(keys(&mut s, &key_event(Key::Escape, Mods::NONE), &mut tx));
        assert!(!s.reset_confirm);

        // Cmd+C copies the link on Share link.
        scene_sharing(&mut s);
        assert!(keys(
            &mut s,
            &key_event(Key::Command('c'), Mods::CMD),
            &mut tx
        ));
        assert_eq!(s.copy_status.as_deref(), Some("Link copied"));
        assert!(s.copy_until.is_some());
    }

    #[test]
    fn incoming_approval_is_modal_and_requires_an_explicit_choice() {
        let mut s = State::default();
        scene_incoming(&mut s);
        let mut tx = Tx::default();
        assert!(has_modal(&s));
        // Escape and page shortcuts must not dismiss or bypass the prompt.
        assert!(keys(&mut s, &key_event(Key::Escape, Mods::NONE), &mut tx));
        assert!(!s.quick_state.incoming.is_empty());
        assert!(!keys(
            &mut s,
            &key_event(Key::Command('o'), Mods::CMD),
            &mut tx
        ));
        assert!(!s.quick_state.incoming.is_empty());

        accept_incoming(&mut s, "incoming-demo");
        assert!(s.quick_state.incoming.is_empty());
        assert!(!has_modal(&s));
        assert_eq!(s.quick_fp, 0);

        // Reject removes the queued request as well.
        let mut s = State::default();
        scene_incoming(&mut s);
        reject_incoming(&mut s, "incoming-demo");
        assert!(s.quick_state.incoming.is_empty());
    }

    #[test]
    fn current_network_actions_update_trusted_list() {
        let mut s = State::default();
        scene_idle(&mut s);
        let before = s.trusted_networks.len();
        remove_trusted_network(&mut s, 999);
        assert_eq!(s.trusted_networks.len(), before);
        // If this test host has a live network, adding it is idempotent and
        // persists through the settings model.
        if let Some(cidr) = lanslice::net::current_subnet_cidrs().first().cloned() {
            add_current_network(&mut s);
            assert!(s.trusted_networks.contains(&cidr));
            assert!(s.dirty);
            let count = s.trusted_networks.len();
            s.dirty = false;
            add_current_network(&mut s);
            assert_eq!(s.trusted_networks.len(), count);
            assert!(!s.dirty);
        }
    }

    #[test]
    fn network_refresh_needs_a_different_usable_network() {
        let home = vec!["192.168.1.0/24".to_string()];
        let cafe = vec!["10.0.0.0/24".to_string()];
        assert!(!network_needs_refresh(None, &home), "first reading");
        assert!(!network_needs_refresh(Some(&home), &home));
        assert!(!network_needs_refresh(Some(&home), &[]), "offline");
        assert!(network_needs_refresh(Some(&[]), &home), "back online");
        assert!(network_needs_refresh(Some(&home), &cafe));
    }

    fn test_transfer(done: bool) -> TransferView {
        TransferView {
            id: "tx".into(),
            device_name: "Pixel 9".into(),
            label: "Pixel 9".into(),
            state: if done { "finished" } else { "sending" },
            done,
            ok: done,
            pin: None,
            files: Vec::new(),
            total_bytes: 10,
            sent_bytes: if done { 10 } else { 2 },
            error: None,
        }
    }

    fn temp_file(dir: &std::path::Path, name: &str, body: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn files_opened_stages_files_selects_send_and_closes_overlays() {
        let mut s = State::default();
        scene_activity(&mut s);
        s.settings_open = true;
        s.onboarding = Some(1);
        s.quick_state.incoming = vec![lanslice::quick::IncomingRequestView {
            id: "incoming-demo".into(),
            from: "Pixel 9".into(),
            files: vec!["photo.jpg".into()],
            total_bytes: 12,
            pin: Some("4821".into()),
        }];
        let dir = tempfile::tempdir().unwrap();
        let a = temp_file(dir.path(), "a.txt", b"hello");
        let b = temp_file(dir.path(), "b.txt", b"world");
        let mut tx = Tx::default();

        // Empty deliveries are ignored.
        files_opened(&mut s, &[], &mut tx);
        assert_eq!(s.tab, Tab::Activity);
        assert!(s.settings_open);

        files_opened(&mut s, &[a.clone(), b.clone()], &mut tx);
        assert_eq!(s.tab, Tab::Send);
        assert!(!s.settings_open);
        assert!(s.onboarding.is_none());
        assert!(s.onboarded);
        assert_eq!(s.send_files.len(), 2);
        assert_eq!(s.send_files[0], std::fs::canonicalize(&a).unwrap());
        assert_eq!(s.send_total_bytes(), 10);
        assert!(s.send_notice.is_none());
        // A pending approval is never answered or hidden.
        assert_eq!(s.quick_state.incoming.len(), 1);
        assert_eq!(s.quick_state.incoming[0].id, "incoming-demo");
        // No backend in a headless test: the discovery wish waits for poll.
        assert!(s.opened_discover);
        assert_eq!(s.quick_pending, None);

        // Too many files: the extra ones are reported, never dropped silently.
        let many: Vec<PathBuf> = (0..MAX_SEND_FILES + 5)
            .map(|i| temp_file(dir.path(), &format!("many-{i}.txt"), b"x"))
            .collect();
        clear_send_files(&mut s);
        files_opened(&mut s, &many, &mut tx);
        assert_eq!(s.send_files.len(), MAX_SEND_FILES);
        assert_eq!(
            s.send_notice.as_ref().unwrap().text,
            "You can send up to 200 files at once."
        );
    }

    #[test]
    fn files_opened_during_transfer_wait_until_the_transfer_finishes() {
        let mut s = State::default();
        scene_idle(&mut s);
        let dir = tempfile::tempdir().unwrap();
        let a = temp_file(dir.path(), "a.txt", b"hello");
        let mut tx = Tx::default();

        s.quick_pending = Some(QuickPending::Send);
        files_opened(&mut s, std::slice::from_ref(&a), &mut tx);
        assert!(s.send_files.is_empty());
        assert_eq!(s.pending_opened.len(), 1);
        assert_eq!(
            s.send_notice.as_ref().unwrap().text,
            "1 file will be added when this transfer finishes."
        );
        assert!(!s.send_notice.as_ref().unwrap().is_error);
        assert!(!s.opened_discover);

        // Still busy: poll leaves them queued.
        let _ = poll(&mut s, 0.0, &mut tx);
        assert_eq!(s.pending_opened.len(), 1);
        assert!(s.send_files.is_empty());

        // Transfer finishes: poll adds them on the next pass.
        s.quick_pending = None;
        let _ = poll(&mut s, 0.0, &mut tx);
        assert!(s.pending_opened.is_empty());
        assert_eq!(s.send_files.len(), 1);
        assert_eq!(s.send_total_bytes(), 5);
        assert!(s.send_notice.is_none());
        assert!(s.opened_discover);
    }

    #[test]
    fn files_opened_clears_a_finished_transfer_before_staging() {
        let mut s = State::default();
        scene_idle(&mut s);
        let dir = tempfile::tempdir().unwrap();
        let old = temp_file(dir.path(), "old.txt", b"old");
        let new = temp_file(dir.path(), "new.txt", b"new!");
        s.send_files.push(old.clone());
        s.send_sizes.insert(old.clone(), 3);
        s.send_selected = Some("pixel-9".into());
        s.retry_files.push(old.clone());
        s.quick_submitted.push(old.clone());
        s.quick_state.transfer = Some(test_transfer(true));
        s.quick_state.available = true;
        let mut tx = Tx::default();

        files_opened(&mut s, std::slice::from_ref(&new), &mut tx);
        assert_eq!(s.send_files, vec![std::fs::canonicalize(&new).unwrap()]);
        assert_eq!(s.send_total_bytes(), 4);
        assert!(!s.send_sizes.contains_key(&old));
        assert!(s.send_selected.is_none());
        assert!(s.retry_files.is_empty());
        assert!(s.quick_submitted.is_empty());
        assert!(s.transfer_dismissed);
        assert!(s.opened_discover);
    }

    #[test]
    fn files_opened_folder_keeps_its_error_notice() {
        let mut s = State::default();
        scene_idle(&mut s);
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("folder");
        std::fs::create_dir(&sub).unwrap();
        let mut tx = Tx::default();

        files_opened(&mut s, std::slice::from_ref(&sub), &mut tx);
        assert!(s.send_files.is_empty());
        let notice = s.send_notice.as_ref().unwrap();
        assert!(notice.is_error);
        assert_eq!(
            notice.text,
            "Folders can't be sent. Choose individual files."
        );
        assert!(!s.opened_discover);

        // Mixed folder and file stages the file, keeps the error notice and
        // still requests discovery.
        let file = temp_file(dir.path(), "photo.jpg", b"jpeg");
        files_opened(&mut s, &[sub, file], &mut tx);
        assert_eq!(s.send_files.len(), 1);
        let notice = s.send_notice.as_ref().unwrap();
        assert!(notice.is_error);
        assert_eq!(notice.text, "Folders can't be sent. Added 1 file instead.");
        assert!(s.opened_discover);

        // The search starting does not wipe the warning.
        s.quick_pending = Some(QuickPending::Discover);
        handle_event(&mut s, Event::QuickResult(Ok(())));
        assert!(s.send_notice.as_ref().is_some_and(|n| n.is_error));
    }

    #[test]
    fn files_opened_requests_discovery_once_when_ready() {
        let mut s = State::default();
        scene_idle(&mut s);
        let dir = tempfile::tempdir().unwrap();
        let a = temp_file(dir.path(), "a.txt", b"hello");
        let mut tx = Tx::default();

        files_opened(&mut s, &[a], &mut tx);
        assert!(s.opened_discover);

        // Cold launch: backend not there yet, the wish is kept.
        assert!(!take_opened_discover(&mut s, false));
        assert!(s.opened_discover);

        // Backend ready: consumed exactly once.
        assert!(take_opened_discover(&mut s, true));
        assert!(!s.opened_discover);
        assert!(!take_opened_discover(&mut s, true));

        // Not requested while discovering already, or when Quick Share is off.
        s.opened_discover = true;
        s.quick_state.discovering = true;
        assert!(!take_opened_discover(&mut s, true));
        assert!(!s.opened_discover);
        s.quick_state.discovering = false;
        s.quick_share = false;
        s.opened_discover = true;
        assert!(!take_opened_discover(&mut s, true));
        assert!(!s.opened_discover);
    }

    fn next_wake_state(now: Instant) -> State {
        let mut s = State::default();
        scene_idle(&mut s);
        s.window_shown = true;
        s.quick_share = true;
        s.read_only = false;
        s.network_watch = true;
        s.network_checked = now;
        s.last_safety_tick = now;
        s
    }

    fn demo_history_entry_for_result() -> HistoryEntryView {
        HistoryEntryView {
            id: "recv-result".into(),
            kind: TransferKind::QuickReceive,
            name: "Pixel 9".into(),
            files: 2,
            bytes: 4096,
            duration_secs: 1.0,
            speed_bps: 4096.0,
            ok: true,
            cancelled: false,
            finished_unix_ms: 1_797_430_000_000,
            paths: vec![PathBuf::from("/tmp/photo.jpg")],
        }
    }

    #[test]
    fn next_wake_idle_receiving_and_quick_share_off() {
        let now = Instant::now();
        let mut s = next_wake_state(now);
        assert_eq!(next_wake(&s, now), Some(SAFETY_TICK));

        // Receiving off: nothing is armed, not even the safety tick.
        s.quick_share = false;
        assert_eq!(next_wake(&s, now), None);
        s.quick_share = true;
        s.read_only = true;
        assert_eq!(next_wake(&s, now), None);
    }

    #[test]
    fn next_wake_notice_deadline() {
        let now = Instant::now();
        let mut s = next_wake_state(now);
        s.quick_share = false;
        s.notice_until = Some(now + Duration::from_secs(4));
        assert_eq!(next_wake(&s, now), Some(Duration::from_secs(4)));
        // A second deadline wins when earlier.
        s.reset_confirm = true;
        s.reset_until = Some(now + Duration::from_secs(2));
        assert_eq!(next_wake(&s, now), Some(Duration::from_secs(2)));
    }

    #[test]
    fn next_wake_card_result_and_approval_waiting() {
        let now = Instant::now();
        let empty = StatsSnapshot::default();

        let mut s = next_wake_state(now);
        s.quick_share = false;
        let mut deck = card::Deck::default();
        deck.sync(&[], &empty, now);
        let with_history = StatsSnapshot {
            history: vec![demo_history_entry_for_result()],
            ..Default::default()
        };
        deck.sync(&[], &with_history, now);
        s.deck = deck;
        let wait = next_wake(&s, now).expect("result card deadline");
        assert_eq!(wait, Duration::from_secs(15));

        // An approval waiting needs no fast timer (events wake poll).
        let mut deck = card::Deck::default();
        let request = IncomingRequestView {
            id: "req-wait".into(),
            from: "Pixel 9".into(),
            files: vec!["photo.jpg".into()],
            total_bytes: 1024,
            pin: Some("4821".into()),
        };
        deck.sync(std::slice::from_ref(&request), &empty, now);
        assert!(matches!(
            deck.current().map(|(content, _)| content),
            Some(card::Content::Approval { .. })
        ));
        s.deck = deck;
        assert_eq!(next_wake(&s, now), None);
        s.quick_share = true;
        s.last_safety_tick = now;
        assert_eq!(next_wake(&s, now), Some(SAFETY_TICK));
    }

    #[test]
    fn next_wake_transfer_running_and_just_finished() {
        let now = Instant::now();
        let mut s = next_wake_state(now);
        s.quick_state.transfer = Some(test_transfer(false));
        assert_eq!(next_wake(&s, now), Some(Duration::from_millis(POLL_MS)));
        s.window_shown = false;
        assert_eq!(
            next_wake(&s, now),
            Some(Duration::from_millis(POLL_HIDDEN_MS))
        );

        // After the last transfer ends, decaying values keep fast ticks for a
        // few seconds, then only real deadlines remain.
        let mut s = next_wake_state(now);
        s.quick_share = false;
        s.settle_until = Some(now + SETTLE_DURATION);
        assert_eq!(next_wake(&s, now), Some(Duration::from_millis(POLL_MS)));
        assert_eq!(
            next_wake(&s, now + SETTLE_DURATION + Duration::from_secs(1)),
            None
        );
        s.settle_until = None;
        s.relieve_at = Some(now + Duration::from_secs(3));
        assert_eq!(next_wake(&s, now), Some(Duration::from_secs(3)));
    }

    #[test]
    fn next_wake_scrolls_the_visible_chart_until_empty() {
        let now = Instant::now();
        let mut s = next_wake_state(now);
        s.quick_share = false;
        s.stats = Some(lanslice::stats::Stats::new().into());
        s.tab = Tab::Activity;
        s.chart_synced = Some(now);
        s.stats_snapshot.series = vec![0.0, 5.0];
        assert_eq!(next_wake(&s, now), Some(CHART_REFRESH));
        assert!(!deadline_due(&s, now));
        assert!(deadline_due(&s, now + CHART_REFRESH));
        s.window_shown = false;
        assert_eq!(next_wake(&s, now), None);
        s.window_shown = true;
        s.stats_snapshot.series = vec![0.0, 0.0];
        assert_eq!(next_wake(&s, now), None);
    }

    #[test]
    fn next_wake_checks_the_network_without_a_watcher() {
        let now = Instant::now();
        let mut s = next_wake_state(now);
        s.quick_share = false;
        s.network_watch = false;
        assert_eq!(next_wake(&s, now), Some(NETWORK_CHECK));
        s.window_shown = false;
        assert_eq!(next_wake(&s, now), None);
    }

    #[test]
    fn next_wake_link_share_refreshes_only_while_visible() {
        let now = Instant::now();
        let mut s = next_wake_state(now);
        s.quick_share = false;
        s.sharing = Some(demo_share(true));
        s.frozen_listing = false;
        s.folder_scan_inflight = false;
        s.last_folder_scan = Some(now);
        s.window_shown = true;
        assert_eq!(next_wake(&s, now), Some(FOLDER_REFRESH));
        s.window_shown = false;
        assert_eq!(next_wake(&s, now), None);
        // Receiving on keeps only the safety tick while hidden.
        s.quick_share = true;
        s.last_safety_tick = now;
        assert_eq!(next_wake(&s, now), Some(SAFETY_TICK));
    }

    #[test]
    fn next_wake_discovery_uses_visible_cadence() {
        let now = Instant::now();
        let mut s = next_wake_state(now);
        s.quick_share = false;
        s.quick_state.discovering = true;
        assert_eq!(next_wake(&s, now), Some(Duration::from_millis(POLL_MS)));
        s.window_shown = false;
        assert_eq!(
            next_wake(&s, now),
            Some(Duration::from_millis(POLL_HIDDEN_MS))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn menu_reads_only_the_cached_network_list() {
        let mut s = State::default();
        scene_idle(&mut s);
        let add_current_enabled = |state: &State| -> bool {
            let items = menu_items_for_state(state);
            items
                .iter()
                .find(|item| item.item_id() == "receiving-trusted")
                .expect("trusted network submenu")
                .children()
                .expect("submenu items")[0]
                .is_enabled()
        };
        let cached = vec!["203.0.113.0/24".to_string()];

        // A cached network marks the menu item available even on another host.
        s.trusted_networks.clear();
        s.networks = Some(cached.clone());
        let fp_cached = menu_fingerprint(&s);
        assert!(add_current_enabled(&s));

        // Trusting that cached network disables adding it.
        s.trusted_networks = cached.clone();
        assert!(!add_current_enabled(&s));

        // An empty cache offers no current network; the fingerprint follows it.
        s.trusted_networks.clear();
        s.networks = Some(Vec::new());
        let fp_empty = menu_fingerprint(&s);
        assert!(!add_current_enabled(&s));
        assert_ne!(fp_cached, fp_empty);
    }

    #[test]
    fn tray_model_follows_receive_state() {
        let mut s = State::default();
        scene_idle(&mut s);
        s.default_device_name = "lanslice (mac)".to_string();
        s.device_input = TextEdit::new("  ".to_string());
        s.quick_share = true;
        s.read_only = false;
        s.login_item = Some(LoginItemStatus::RequiresApproval);
        let m = tray_model(&s);
        assert_eq!(m.device_name, "lanslice (mac)");
        assert!(m.receiving && m.start_at_login && m.start_at_login_enabled);
        s.read_only = true;
        s.login_item_busy = true;
        let m = tray_model(&s);
        assert!(!m.receiving && !m.visible && !m.start_at_login_enabled);
    }

    #[test]
    fn control_tile_state_maps_read_only_and_quick_share() {
        use control_tile::TileState;
        assert_eq!(control_tile_state_for(false, true), TileState::On);
        assert_eq!(control_tile_state_for(false, false), TileState::Off);
        assert_eq!(control_tile_state_for(true, true), TileState::Locked);
        assert_eq!(control_tile_state_for(true, false), TileState::Locked);
        assert_eq!(TileState::On.as_str(), "on");
        assert_eq!(TileState::Off.as_str(), "off");
        assert_eq!(TileState::Locked.as_str(), "locked");
    }

    #[test]
    fn control_tile_request_uses_header_switch_conditions() {
        let mut s = State::default();
        scene_idle(&mut s);
        s.dirty = false;
        s.quick_share = true;

        // Turns receiving off and on like the header switch, saving settings.
        assert!(apply_tile_choice(&mut s, false));
        assert!(!s.quick_share);
        assert!(s.dirty);
        s.dirty = false;
        assert!(apply_tile_choice(&mut s, true));
        assert!(s.quick_share);
        assert!(s.dirty);

        // Already in the wanted state: change nothing.
        s.dirty = false;
        assert!(!apply_tile_choice(&mut s, true));
        assert!(s.quick_share);
        assert!(!s.dirty);

        // Locked (Read-only) refuses both directions.
        s.read_only = true;
        s.dirty = false;
        assert!(!apply_tile_choice(&mut s, false));
        assert!(s.quick_share);
        assert!(!s.dirty);
        s.quick_share = false;
        assert!(!apply_tile_choice(&mut s, true));
        assert!(!s.quick_share);
        assert!(!s.dirty);
        s.read_only = false;

        // Busy conditions disable the header switch too.
        s.sharing = Some(demo_share(true));
        assert!(!apply_tile_choice(&mut s, true));
        assert!(!s.quick_share);
        s.sharing = None;

        s.quick_pending = Some(QuickPending::Send);
        assert!(!apply_tile_choice(&mut s, true));
        assert!(!s.quick_share);
        s.quick_pending = None;

        s.quick_state.incoming.push(IncomingRequestView {
            id: "req".into(),
            from: "Pixel 9".into(),
            files: vec!["a.txt".into()],
            total_bytes: 1,
            pin: None,
        });
        assert!(!apply_tile_choice(&mut s, true));
        assert!(!s.quick_share);
        s.quick_state.incoming.clear();

        // Requests never touch trusted networks.
        s.trusted_networks = vec!["192.168.0.0/24".into()];
        assert!(apply_tile_choice(&mut s, true));
        assert_eq!(s.trusted_networks, vec!["192.168.0.0/24"]);
    }
}
