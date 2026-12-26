//! QR rendering (ANSI half-blocks for terminals, inline SVG for the web UI).
//!
//! The terminal path uses half-block characters with explicit 256-colour
//! foreground/background so the code is dark-on-white regardless of the
//! terminal's own theme, and roughly square in a typical monospace cell.

use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};

const DARK: &str = "\x1b[38;5;16m";
const LIGHT_BG: &str = "\x1b[48;5;231m";
const RESET: &str = "\x1b[0m";
const QUIET: usize = 4;

/// Render `data` as an ANSI half-block QR code. Returns an error if the data
/// is too large for a QR code.
pub fn render_terminal(data: &str) -> Result<String, String> {
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M)
        .map_err(|e| format!("could not create QR code: {e}"))?;
    let n = code.width();
    let colors = code.to_colors();
    let is_dark = |x: isize, y: isize| -> bool {
        if x < 0 || y < 0 || x >= n as isize || y >= n as isize {
            return false;
        }
        colors[y as usize * n + x as usize] == qrcode::Color::Dark
    };

    let total = n + QUIET * 2;
    let mut out = String::new();
    let mut row = 0usize;
    while row < total {
        out.push_str("  ");
        out.push_str(DARK);
        out.push_str(LIGHT_BG);
        for col in 0..total {
            let x = col as isize - QUIET as isize;
            let top = is_dark(x, row as isize - QUIET as isize);
            let bottom = if row + 1 < total {
                is_dark(x, (row + 1) as isize - QUIET as isize)
            } else {
                false
            };
            out.push(match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        out.push_str(RESET);
        out.push('\n');
        row += 2;
    }
    Ok(out)
}

/// Render `data` as a standalone SVG image (no scripts, no external refs) for
/// the web UI's `<img>` tag.
pub fn render_svg(data: &str) -> Result<String, String> {
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M)
        .map_err(|e| format!("could not create QR code: {e}"))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(260, 260)
        .quiet_zone(true)
        .dark_color(svg::Color("#14100c"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

/// Build a Quick Share QR URL for starting discovery from a phone. The URL is
/// produced by the protocol engine; this helper just makes tests/readability
/// easier.
pub fn qr_url_host(url: &str) -> &str {
    url.split("://")
        .nth(1)
        .and_then(|s| s.split('/').next())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_qr_contains_no_raw_escape_leak_at_end() {
        let out = render_terminal("https://192.168.1.23:40000/s/0123456789abcdef0123456789abcdef/")
            .unwrap();
        assert!(out.ends_with(RESET) || out.ends_with('\n'));
        assert!(out.contains('█') || out.contains('▀') || out.contains('▄'));
        assert!(out.lines().count() >= 20);
        let first = out.lines().next().unwrap();
        assert!(first.starts_with("  \x1b[38;5;16m"));
        assert!(first.ends_with(RESET));
    }

    #[test]
    fn quick_share_url_fits_a_qr_code() {
        let url = format!("https://quickshare.google/qrcode#key={}", "A".repeat(47));
        let out = render_terminal(&url).unwrap();
        assert!(out.lines().count() >= 15);
        let widest = out.lines().map(|l| l.chars().count()).max().unwrap();
        // Reasonable width for an 80-column terminal even with long QR URLs.
        assert!(widest <= 80, "QR line too wide: {widest}");
    }

    #[test]
    fn svg_qr_is_standalone_and_sized() {
        let url = format!("https://quickshare.google/qrcode#key={}", "A".repeat(47));
        let svg = render_svg(&url).unwrap();
        assert!(svg.starts_with("<?xml"));
        assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.contains("viewBox="));
        assert!(svg.contains("<path fill=\"#14100c\""));
        assert!(!svg.contains("<script"));
        assert!(!svg.contains("href="));
    }
}
