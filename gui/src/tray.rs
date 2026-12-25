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
/// 64-unit coordinate space; edge ramps are one output pixel wide at every size.
fn render_icon(size: u32, template: bool) -> Vec<u8> {
    let size_f = size as f32;
    let aa = 64.0 / size_f; // one output pixel in 64-unit space
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let fx = (px as f32 + 0.5) / size_f * 64.0;
            let fy = (py as f32 + 0.5) / size_f * 64.0;
            let (r, g, b, a) = if template {
                (0.0, 0.0, 0.0, template_coverage(fx, fy, aa))
            } else {
                colored_sample(fx, fy, aa)
            };
            let alpha = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            if alpha > 0 {
                let idx = ((py * size + px) * 4) as usize;
                out[idx] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 3] = alpha;
            }
        }
    }
    out
}

const CENTER: f32 = 32.0;
// The 64-unit favicon canvas maps to the 18 pt menu bar canvas.
const UNITS_PER_POINT: f32 = 64.0 / ICON_POINTS;
/// Ring outer radius for a 16 pt mark inside the 18 pt canvas.
const OUTER_RADIUS: f32 = 8.0 * UNITS_PER_POINT;
/// 1.4 pt ring stroke, close to the weight of the system icons.
const RING_HALF_STROKE: f32 = 0.7 * UNITS_PER_POINT;
const RING_RADIUS: f32 = OUTER_RADIUS - RING_HALF_STROKE;
const WEDGE_RADIUS: f32 = RING_RADIUS;
const CENTER_DOT_RADIUS: f32 = 1.6 * UNITS_PER_POINT;
const ACCENT_DOT_RADIUS: f32 = 0.95 * UNITS_PER_POINT;
// Accent dot centre lies on the ring at -40°.
const ACCENT_ANGLE_DEG: f32 = -40.0;

/// Converts an inside distance to coverage with an `aa`-wide ramp centred on the edge.
fn pixel_coverage(inside: f32, aa: f32) -> f32 {
    (0.5 + inside / aa).clamp(0.0, 1.0)
}

fn radius_from_center(px: f32, py: f32) -> f32 {
    ((px - CENTER).powi(2) + (py - CENTER).powi(2)).sqrt()
}

fn accent_dot_distance(px: f32, py: f32) -> f32 {
    let rad = ACCENT_ANGLE_DEG.to_radians();
    let ax = CENTER + RING_RADIUS * rad.cos();
    let ay = CENTER + RING_RADIUS * rad.sin();
    ((px - ax).powi(2) + (py - ay).powi(2)).sqrt()
}

fn ring_coverage(px: f32, py: f32, aa: f32) -> f32 {
    let dist = radius_from_center(px, py);
    pixel_coverage(RING_HALF_STROKE - (dist - RING_RADIUS).abs(), aa)
}

fn center_dot_coverage(px: f32, py: f32, aa: f32) -> f32 {
    pixel_coverage(CENTER_DOT_RADIUS - radius_from_center(px, py), aa)
}

fn accent_dot_coverage(px: f32, py: f32, aa: f32) -> f32 {
    pixel_coverage(ACCENT_DOT_RADIUS - accent_dot_distance(px, py), aa)
}

/// Coverage of a wedge from angle `from` to `to` (degrees, y down) within `radius` of the centre.
fn wedge_coverage(px: f32, py: f32, radius: f32, from: f32, to: f32, aa: f32) -> f32 {
    let dx = px - CENTER;
    let dy = py - CENTER;
    let inside_radius = radius - (dx * dx + dy * dy).sqrt();
    let from_rad = from.to_radians();
    let to_rad = to.to_radians();
    // Perpendicular distances inside the two half-planes that bound a wedge under 180°.
    let from_edge = -dx * from_rad.sin() + dy * from_rad.cos();
    let to_edge = dx * to_rad.sin() - dy * to_rad.cos();
    pixel_coverage(inside_radius.min(from_edge).min(to_edge), aa)
}

fn template_coverage(px: f32, py: f32, aa: f32) -> f32 {
    let ring = ring_coverage(px, py, aa);
    let center_dot = center_dot_coverage(px, py, aa);
    let accent_dot = accent_dot_coverage(px, py, aa);
    // The coloured mark separates the two wedges by colour; the monochrome silhouette needs a
    // real gap so they stay distinct at menu bar size.
    let wedge_a = wedge_coverage(px, py, WEDGE_RADIUS, -90.0, -46.0, aa);
    let wedge_b = wedge_coverage(px, py, WEDGE_RADIUS, -34.0, -18.0, aa);
    ring.max(center_dot)
        .max(accent_dot)
        .max(wedge_a)
        .max(wedge_b)
}

fn rounded_rect_inside_distance(
    px: f32,
    py: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5 - radius;
    let hy = (y1 - y0) * 0.5 - radius;
    let qx = (px - cx).abs() - hx;
    let qy = (py - cy).abs() - hy;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius;
    -outside
}

/// Returns straight RGBA in 0..1 for the coloured variant.
fn colored_sample(px: f32, py: f32, aa: f32) -> (f32, f32, f32, f32) {
    let tile = pixel_coverage(
        rounded_rect_inside_distance(px, py, 0.0, 0.0, 64.0, 64.0, 16.0),
        aa,
    );
    if tile <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    // Tile background #1c1814.
    let mut color = [
        0x1c as f32 / 255.0,
        0x18 as f32 / 255.0,
        0x14 as f32 / 255.0,
    ];
    let blend = |dst: &mut [f32; 3], src: [f32; 3], alpha: f32| {
        dst[0] = dst[0] * (1.0 - alpha) + src[0] * alpha;
        dst[1] = dst[1] * (1.0 - alpha) + src[1] * alpha;
        dst[2] = dst[2] * (1.0 - alpha) + src[2] * alpha;
    };
    let cream = [
        0xf7 as f32 / 255.0,
        0xef as f32 / 255.0,
        0xe2 as f32 / 255.0,
    ];
    blend(&mut color, cream, ring_coverage(px, py, aa) * 0.28);
    blend(
        &mut color,
        [
            0xff as f32 / 255.0,
            0x5a as f32 / 255.0,
            0x1f as f32 / 255.0,
        ],
        wedge_coverage(px, py, WEDGE_RADIUS, -90.0, -42.5, aa),
    );
    blend(
        &mut color,
        [
            0xff as f32 / 255.0,
            0x8a as f32 / 255.0,
            0x55 as f32 / 255.0,
        ],
        wedge_coverage(px, py, WEDGE_RADIUS, -37.5, -18.0, aa),
    );
    blend(&mut color, cream, center_dot_coverage(px, py, aa));
    blend(&mut color, cream, accent_dot_coverage(px, py, aa));
    (color[0], color[1], color[2], tile)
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

    fn template_opaque_bounds(size: u32) -> (u32, u32, u32, u32) {
        let pixels = render_icon(size, true);
        let mut min_x = size;
        let mut max_x = 0;
        let mut min_y = size;
        let mut max_y = 0;
        for y in 0..size {
            for x in 0..size {
                let alpha = pixels[((y * size + x) * 4 + 3) as usize];
                if alpha > 0 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        assert!(min_x < size, "template at {size} px is blank");
        (min_x, max_x, min_y, max_y)
    }

    #[test]
    fn icon_pixels_are_well_formed() {
        for size in [18u32, 36, 54] {
            let template = render_icon(size, true);
            assert_eq!(template.len(), (size * size * 4) as usize);
            assert!(
                template.as_chunks::<4>().0.iter().any(|p| p[3] > 200),
                "template not opaque enough"
            );
            assert!(template
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));
            let colored = render_icon(size, false);
            assert_eq!(colored.len(), (size * size * 4) as usize);
            assert!(colored
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > 150 && p[1] < 140 && p[3] > 200));

            let (min_x, max_x, min_y, max_y) = template_opaque_bounds(size);
            let width = max_x - min_x + 1;
            let height = max_y - min_y + 1;
            let expected = size * 16 / 18;
            assert!(
                (expected - 1..=expected + 1).contains(&width),
                "template at {size} px is {width} px wide, expected about {expected}"
            );
            assert!(
                (expected - 1..=expected + 1).contains(&height),
                "template at {size} px is {height} px high, expected about {expected}"
            );
            assert!(
                min_x > 0 && max_x + 1 < size,
                "width not centred at {size} px"
            );
            assert!(
                min_y > 0 && max_y + 1 < size,
                "height not centred at {size} px"
            );
            assert!(min_x.abs_diff(size - 1 - max_x) <= 1);
            assert!(min_y.abs_diff(size - 1 - max_y) <= 1);
        }

        let (min_x, max_x, min_y, max_y) = template_opaque_bounds(36);
        let width = max_x - min_x + 1;
        let height = max_y - min_y + 1;
        assert!((31..=33).contains(&width), "36 px width {width}");
        assert!((31..=33).contains(&height), "36 px height {height}");
        assert!(min_x.abs_diff(35 - max_x) <= 1);
        assert!(min_y.abs_diff(35 - max_y) <= 1);
        let template = render_icon(36, true);
        for i in 0..36u32 {
            for (x, y) in [(i, 0), (i, 35), (0, i), (35, i)] {
                let alpha = template[((y * 36 + x) * 4 + 3) as usize];
                assert_eq!(alpha, 0, "outermost pixel ({x}, {y}) is not transparent");
            }
        }
    }
}
