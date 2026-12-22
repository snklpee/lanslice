//! Menu bar (tray) icon and menu.

use rune::{Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};

/// Everything the tray menu shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayModel {
    /// Name other devices see.
    pub device_name: String,
    /// The Quick Share receive preference is on (and not read-only).
    pub receiving: bool,
    pub read_only: bool,
    /// The receiver is actually running, so nearby devices can see us.
    pub visible: bool,
    /// Requests waiting for approval.
    pub pending: usize,
    pub sharing_link: bool,
    pub start_at_login: bool,
    /// False while a change is running or the platform does not support it.
    pub start_at_login_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    ReviewIncoming,
    ToggleReceiving,
    ToggleStartAtLogin,
    StopSharing,
    OpenFolder,
    Settings,
    Quit,
}

impl TrayAction {
    fn id(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::ReviewIncoming => "review-incoming",
            Self::ToggleReceiving => "toggle-receiving",
            Self::ToggleStartAtLogin => "toggle-start-at-login",
            Self::StopSharing => "stop-sharing",
            Self::OpenFolder => "open-folder",
            Self::Settings => "settings",
            Self::Quit => "quit",
        }
    }
}

const STATUS_ID: &str = "status";
const APP_ID: &str = "dev.lanslice.gui";
const APP_NAME: &str = "Lanslice";
const MAX_DEVICE_NAME_CHARS: usize = 40;

fn action_for_id(id: &str) -> Option<TrayAction> {
    match id {
        "open" => Some(TrayAction::Open),
        "review-incoming" => Some(TrayAction::ReviewIncoming),
        "toggle-receiving" => Some(TrayAction::ToggleReceiving),
        "toggle-start-at-login" => Some(TrayAction::ToggleStartAtLogin),
        "stop-sharing" => Some(TrayAction::StopSharing),
        "open-folder" => Some(TrayAction::OpenFolder),
        "settings" => Some(TrayAction::Settings),
        "quit" => Some(TrayAction::Quit),
        _ => None,
    }
}

/// Strips control characters, trims, and caps a user-edited device name so it fits in the menu
/// and status accessibility text.
fn sanitize_device_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        return "this device".to_string();
    }
    if cleaned.chars().count() <= MAX_DEVICE_NAME_CHARS {
        return cleaned;
    }
    let mut capped: String = cleaned.chars().take(MAX_DEVICE_NAME_CHARS - 1).collect();
    capped.push('…');
    capped
}

fn status_text(model: &TrayModel) -> String {
    if model.read_only {
        "Receiving off (read-only)".to_string()
    } else if !model.receiving {
        "Receiving off".to_string()
    } else if model.pending > 0 {
        if model.pending == 1 {
            "1 transfer waiting".to_string()
        } else {
            format!("{} transfers waiting", model.pending)
        }
    } else if model.visible {
        format!("Visible as {}", sanitize_device_name(&model.device_name))
    } else {
        "Starting…".to_string()
    }
}

fn review_label(pending: usize) -> String {
    if pending > 1 {
        format!("Review Incoming Transfers ({pending})…")
    } else {
        "Review Incoming Transfer…".to_string()
    }
}

fn menu_items(model: &TrayModel) -> Vec<TrayItem> {
    let mut items = vec![
        TrayItem::action(STATUS_ID, status_text(model)).enabled(false),
        TrayItem::Separator,
        TrayItem::action(TrayAction::Open.id(), "Open Lanslice"),
        TrayItem::action(TrayAction::ReviewIncoming.id(), review_label(model.pending))
            .enabled(model.pending > 0),
        TrayItem::Separator,
        TrayItem::check(
            TrayAction::ToggleReceiving.id(),
            "Receive via Quick Share",
            model.receiving,
        )
        .enabled(!model.read_only),
        TrayItem::check(
            TrayAction::ToggleStartAtLogin.id(),
            "Start at Login",
            model.start_at_login,
        )
        .enabled(model.start_at_login_enabled),
    ];
    if model.sharing_link {
        items.push(TrayItem::action(
            TrayAction::StopSharing.id(),
            "Stop Sharing Link",
        ));
    }
    items.extend([
        TrayItem::action(TrayAction::OpenFolder.id(), "Open Received Files Folder"),
        TrayItem::Separator,
        TrayItem::action(TrayAction::Settings.id(), "Settings…"),
        TrayItem::action(TrayAction::Quit.id(), "Quit Lanslice"),
    ]);
    items
}

fn accessibility_label(model: &TrayModel) -> String {
    format!("{APP_NAME} — {}", status_text(model))
}

pub struct AppTray {
    model: TrayModel,
    tray: Tray,
}

impl AppTray {
    /// Create the icon. `on_action` may run on any thread.
    pub fn new(
        model: TrayModel,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let spec = TraySpec::new(APP_ID, APP_NAME, tray_icon())
            .tooltip(APP_NAME)
            .menu(menu_items(&model))
            .menu_on_primary_click(true);
        let tray = Tray::new(spec, move |event| match event {
            TrayEvent::Activate { .. } => on_action(TrayAction::Open),
            TrayEvent::Menu(id) => {
                if let Some(action) = action_for_id(&id) {
                    on_action(action);
                }
            }
            _ => {}
        })
        .map_err(|err| err.to_string())?;
        tray.set_accessibility_label(accessibility_label(&model));
        Ok(Self { model, tray })
    }

    /// Rebuild the menu only when `model` changed.
    pub fn update(&mut self, model: TrayModel) {
        if self.model == model {
            return;
        }
        self.tray.set_menu(menu_items(&model));
        self.tray
            .set_accessibility_label(accessibility_label(&model));
        self.model = model;
    }
}

// ---------------------------------------------------------------------------
// Icon: a simplified version of web/assets/favicon.svg (ring, two-wedge slice,
// centre dot, dot on the ring). On macOS it is a template image (black + alpha);
// elsewhere it keeps the favicon's dark tile and orange/cream colours so it
// stays visible on both light and dark bars.
// ---------------------------------------------------------------------------

/// Logical point size of the menu bar glyph.
const ICON_POINTS: f32 = 18.0;

fn tray_icon() -> TrayIcon {
    #[cfg(target_os = "macos")]
    {
        let one = render_icon(18, true);
        let two = render_icon(36, true);
        let three = render_icon(54, true);
        TrayIcon::rgba(18, 18, one)
            .with_rgba(36, 36, two)
            .with_rgba(54, 54, three)
            .point_size(ICON_POINTS, ICON_POINTS)
            .template(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        TrayIcon::rgba(18, 18, render_icon(18, false))
            .with_rgba(36, 36, render_icon(36, false))
            .point_size(ICON_POINTS, ICON_POINTS)
    }
}

/// Renders the mark in a `size × size` straight-RGBA buffer. The geometry uses the favicon's
/// 64-unit coordinate space and is supersampled for antialiasing.
fn render_icon(size: u32, template: bool) -> Vec<u8> {
    const SUB: u32 = 4;
    let size_f = size as f32;
    let samples = (SUB * SUB) as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let fx = (px as f32 + (sx as f32 + 0.5) / SUB as f32) / size_f;
                    let fy = (py as f32 + (sy as f32 + 0.5) / SUB as f32) / size_f;
                    let (sr, sg, sb, sa) = if template {
                        let cov = template_coverage(fx * 64.0, fy * 64.0);
                        (0.0, 0.0, 0.0, cov)
                    } else {
                        colored_sample(fx * 64.0, fy * 64.0)
                    };
                    // Accumulate premultiplied; un-premultiply once per pixel.
                    r += sr * sa;
                    g += sg * sa;
                    b += sb * sa;
                    a += sa;
                }
            }
            let idx = ((py * size + px) * 4) as usize;
            let alpha = (a / samples).clamp(0.0, 1.0);
            if a > 0.0 {
                out[idx] = ((r / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 1] = ((g / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 2] = ((b / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 3] = (alpha * 255.0).round() as u8;
            }
        }
    }
    out
}

const CENTER: f32 = 32.0;
const RING_RADIUS: f32 = 19.0;
const RING_HALF_STROKE: f32 = 1.3;
const CENTER_DOT_RADIUS: f32 = 4.6;
const ACCENT_DOT_RADIUS: f32 = 2.4;
// Accent dot centre (46.55, 19.79) lies on the ring at -40°.
const ACCENT_ANGLE_DEG: f32 = -40.0;

fn point_segment_dist(px: f32, py: f32, angle_deg: f32, radius: f32) -> f32 {
    let rad = angle_deg.to_radians();
    let ax = CENTER + radius * rad.cos();
    let ay = CENTER + radius * rad.sin();
    ((px - ax) * (px - ax) + (py - ay) * (py - ay)).sqrt()
}

/// Signed distance-ish inside test for a wedge from angle `from` to `to` (degrees, y down).
fn in_wedge(px: f32, py: f32, radius: f32, from: f32, to: f32) -> bool {
    let dx = px - CENTER;
    let dy = py - CENTER;
    if dx * dx + dy * dy > radius * radius {
        return false;
    }
    let angle = dy.atan2(dx).to_degrees();
    angle >= from && angle <= to
}

fn template_coverage(px: f32, py: f32) -> f32 {
    let dist = ((px - CENTER).powi(2) + (py - CENTER).powi(2)).sqrt();
    let ring = (RING_HALF_STROKE + 0.5 - (dist - RING_RADIUS).abs()).clamp(0.0, 1.0);
    let center_dot = (CENTER_DOT_RADIUS + 0.5 - dist).clamp(0.0, 1.0);
    let accent_dot = (ACCENT_DOT_RADIUS + 0.5
        - point_segment_dist(px, py, ACCENT_ANGLE_DEG, RING_RADIUS))
    .clamp(0.0, 1.0);
    // The coloured mark separates the two wedges by colour; the monochrome silhouette needs a
    // real gap so they stay distinct at menu bar size.
    let wedge_a = in_wedge(px, py, RING_RADIUS, -90.0, -46.0);
    let wedge_b = in_wedge(px, py, RING_RADIUS, -34.0, -18.0);
    let wedge = if wedge_a || wedge_b { 1.0 } else { 0.0 };
    ring.max(center_dot).max(accent_dot).max(wedge)
}

fn in_rounded_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> bool {
    let cx = px.clamp(x0 + radius, x1 - radius);
    let cy = py.clamp(y0 + radius, y1 - radius);
    (px - cx).powi(2) + (py - cy).powi(2) <= radius * radius
}

/// Returns straight RGBA in 0..1 for the coloured variant.
fn colored_sample(px: f32, py: f32) -> (f32, f32, f32, f32) {
    if !in_rounded_rect(px, py, 0.0, 0.0, 64.0, 64.0, 16.0) {
        return (0.0, 0.0, 0.0, 0.0);
    }
    // Tile background #1c1814.
    let mut color = [
        0x1c as f32 / 255.0,
        0x18 as f32 / 255.0,
        0x14 as f32 / 255.0,
        1.0,
    ];
    let blend = |dst: &mut [f32; 4], src: [f32; 3], alpha: f32| {
        dst[0] = dst[0] * (1.0 - alpha) + src[0] * alpha;
        dst[1] = dst[1] * (1.0 - alpha) + src[1] * alpha;
        dst[2] = dst[2] * (1.0 - alpha) + src[2] * alpha;
    };
    let cream = [
        0xf7 as f32 / 255.0,
        0xef as f32 / 255.0,
        0xe2 as f32 / 255.0,
    ];
    let dist = ((px - CENTER).powi(2) + (py - CENTER).powi(2)).sqrt();
    let ring = (RING_HALF_STROKE + 0.5 - (dist - RING_RADIUS).abs()).clamp(0.0, 1.0);
    blend(&mut color, cream, ring * 0.28);
    if in_wedge(px, py, RING_RADIUS, -90.0, -42.5) {
        blend(
            &mut color,
            [
                0xff as f32 / 255.0,
                0x5a as f32 / 255.0,
                0x1f as f32 / 255.0,
            ],
            1.0,
        );
    }
    if in_wedge(px, py, RING_RADIUS, -37.5, -18.0) {
        blend(
            &mut color,
            [
                0xff as f32 / 255.0,
                0x8a as f32 / 255.0,
                0x55 as f32 / 255.0,
            ],
            1.0,
        );
    }
    let center_dot = (CENTER_DOT_RADIUS + 0.5 - dist).clamp(0.0, 1.0);
    blend(&mut color, cream, center_dot);
    let accent_dot = (ACCENT_DOT_RADIUS + 0.5
        - point_segment_dist(px, py, ACCENT_ANGLE_DEG, RING_RADIUS))
    .clamp(0.0, 1.0);
    blend(&mut color, cream, accent_dot);
    (color[0], color[1], color[2], color[3])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_model() -> TrayModel {
        TrayModel {
            device_name: "Alex's MacBook Pro".to_string(),
            receiving: true,
            read_only: false,
            visible: true,
            pending: 0,
            sharing_link: false,
            start_at_login: false,
            start_at_login_enabled: true,
        }
    }

    fn action_ids(items: &[TrayItem]) -> Vec<(String, TrayAction)> {
        items
            .iter()
            .filter_map(|item| match item {
                TrayItem::Action { id, .. } | TrayItem::Check { id, .. } => {
                    action_for_id(id).map(|action| (id.clone(), action))
                }
                _ => None,
            })
            .collect()
    }

    fn find_action<'a>(items: &'a [TrayItem], id: &str) -> (&'a str, bool) {
        items
            .iter()
            .find_map(|item| match item {
                TrayItem::Action {
                    id: item_id,
                    label,
                    enabled,
                } if item_id == id => Some((label.as_str(), *enabled)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing action item {id}"))
    }

    fn find_check<'a>(items: &'a [TrayItem], id: &str) -> (&'a str, bool, bool) {
        items
            .iter()
            .find_map(|item| match item {
                TrayItem::Check {
                    id: item_id,
                    label,
                    enabled,
                    checked,
                } if item_id == id => Some((label.as_str(), *enabled, *checked)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing check item {id}"))
    }

    #[test]
    fn menu_order_and_labels() {
        let mut model = base_model();
        model.pending = 1;
        model.sharing_link = true;
        let items = menu_items(&model);
        assert_eq!(items.len(), 12);
        assert_eq!(
            items[0],
            TrayItem::action("status", "1 transfer waiting").enabled(false)
        );
        assert_eq!(items[1], TrayItem::Separator);
        assert_eq!(items[2], TrayItem::action("open", "Open Lanslice"));
        assert_eq!(
            items[3],
            TrayItem::action("review-incoming", "Review Incoming Transfer…")
        );
        assert_eq!(items[4], TrayItem::Separator);
        assert_eq!(
            items[5],
            TrayItem::check("toggle-receiving", "Receive via Quick Share", true)
        );
        assert_eq!(
            items[6],
            TrayItem::check("toggle-start-at-login", "Start at Login", false)
        );
        assert_eq!(
            items[7],
            TrayItem::action("stop-sharing", "Stop Sharing Link")
        );
        assert_eq!(
            items[8],
            TrayItem::action("open-folder", "Open Received Files Folder")
        );
        assert_eq!(items[9], TrayItem::Separator);
        assert_eq!(items[10], TrayItem::action("settings", "Settings…"));
        assert_eq!(items[11], TrayItem::action("quit", "Quit Lanslice"));

        let ids = action_ids(&items);
        assert_eq!(
            ids.iter().map(|(_, action)| *action).collect::<Vec<_>>(),
            vec![
                TrayAction::Open,
                TrayAction::ReviewIncoming,
                TrayAction::ToggleReceiving,
                TrayAction::ToggleStartAtLogin,
                TrayAction::StopSharing,
                TrayAction::OpenFolder,
                TrayAction::Settings,
                TrayAction::Quit,
            ]
        );
        assert!(action_for_id("status").is_none());
        assert!(action_for_id("").is_none());
        assert!(action_for_id("nope").is_none());
    }

    #[test]
    fn action_ids_round_trip() {
        let all = [
            TrayAction::Open,
            TrayAction::ReviewIncoming,
            TrayAction::ToggleReceiving,
            TrayAction::ToggleStartAtLogin,
            TrayAction::StopSharing,
            TrayAction::OpenFolder,
            TrayAction::Settings,
            TrayAction::Quit,
        ];
        for action in all {
            assert_eq!(action_for_id(action.id()), Some(action));
        }
    }

    #[test]
    fn menu_items_reflect_model_flags() {
        let model = base_model();
        let items = menu_items(&model);
        let ids = action_ids(&items);
        assert!(!ids
            .iter()
            .any(|(_, action)| *action == TrayAction::StopSharing));
        assert!(!items.iter().any(|item| matches!(
            item,
            TrayItem::Action { id, .. } if id == "stop-sharing"
        )));
        let (_, review_enabled) = find_action(&items, "review-incoming");
        assert!(!review_enabled);
        let (_, receive_enabled, receive_checked) = find_check(&items, "toggle-receiving");
        assert!(receive_enabled);
        assert!(receive_checked);
        let (_, login_enabled, login_checked) = find_check(&items, "toggle-start-at-login");
        assert!(login_enabled);
        assert!(!login_checked);

        let mut model = base_model();
        model.read_only = true;
        model.pending = 3;
        model.sharing_link = true;
        model.start_at_login = true;
        model.start_at_login_enabled = false;
        let items = menu_items(&model);
        let (label, enabled) = find_action(&items, "review-incoming");
        assert_eq!(label, "Review Incoming Transfers (3)…");
        assert!(enabled);
        let (_, receive_enabled, receive_checked) = find_check(&items, "toggle-receiving");
        assert!(!receive_enabled);
        assert!(receive_checked);
        let (_, login_enabled, login_checked) = find_check(&items, "toggle-start-at-login");
        assert!(!login_enabled);
        assert!(login_checked);
        assert!(items.iter().any(|item| matches!(
            item,
            TrayItem::Action { id, .. } if id == "stop-sharing"
        )));
        let (_, stop_enabled) = find_action(&items, "stop-sharing");
        assert!(stop_enabled);
    }

    #[test]
    fn status_text_priority_and_pluralization() {
        let mut model = base_model();
        assert_eq!(status_text(&model), "Visible as Alex's MacBook Pro");

        model.read_only = true;
        assert_eq!(status_text(&model), "Receiving off (read-only)");
        model.receiving = false;
        assert_eq!(status_text(&model), "Receiving off (read-only)");

        model.read_only = false;
        assert_eq!(status_text(&model), "Receiving off");
        model.receiving = true;

        model.pending = 1;
        assert_eq!(status_text(&model), "1 transfer waiting");
        model.pending = 2;
        assert_eq!(status_text(&model), "2 transfers waiting");

        model.pending = 0;
        model.visible = false;
        assert_eq!(status_text(&model), "Starting…");
    }

    #[test]
    fn device_name_is_sanitized_and_capped() {
        assert_eq!(
            sanitize_device_name("  Alex\u{0000}\n\t's\n  Mac  "),
            "Alex's Mac"
        );
        assert_eq!(sanitize_device_name("\u{0007}\n"), "this device");
        let long = "a".repeat(MAX_DEVICE_NAME_CHARS + 10);
        let capped = sanitize_device_name(&long);
        assert_eq!(capped.chars().count(), MAX_DEVICE_NAME_CHARS);
        assert!(capped.ends_with('…'));
        assert_eq!(
            status_text(&TrayModel {
                device_name: long,
                ..base_model()
            }),
            format!("Visible as {capped}")
        );
    }

    #[test]
    fn icon_pixels_are_well_formed() {
        for size in [18u32, 36, 54] {
            let template = render_icon(size, true);
            assert_eq!(template.len(), (size * size * 4) as usize);
            assert!(
                template.chunks_exact(4).any(|p| p[3] > 200),
                "template not opaque enough"
            );
            assert!(template
                .chunks_exact(4)
                .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));
            let colored = render_icon(size, false);
            assert_eq!(colored.len(), (size * size * 4) as usize);
            assert!(colored
                .chunks_exact(4)
                .any(|p| p[0] > 150 && p[1] < 140 && p[3] > 200));
        }
    }
}
