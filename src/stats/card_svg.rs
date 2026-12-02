//! Renders the stats card as one self-contained SVG and as an HTML page
//! that wraps it.
//!
//! The card is a dusk panel in the brand palette from
//! `assets/brand/build.py`, with the boat mark and the pixel font. The
//! panel is opaque and has a light border, so it reads on the GitHub light
//! and dark themes alike. The SVG has no script, no link and no font file.
//! Every text on it comes from `CardData`, which holds numbers only.

use super::card::CardData;
use super::card_font::{path, width};

/// The logical size of the card, in pixels.
const W: u32 = 320;
const H: u32 = 128;
/// The output scale: the SVG is 640 by 256, which fits a README.
const SCALE: u32 = 2;

/// The brand palette, from `PAL` in `assets/brand/build.py`.
const NAVY: &str = "#121c33";
const RULE: &str = "#213a63";
const BORDER: &str = "#5fa8c4";
const SAIL: &str = "#f4e8cc";
const MIST: &str = "#b4d3de";
const GOLD: &str = "#f2b84b";

/// The mark from `assets/brand/mark.svg`. The card copies its paths.
const MARK_SVG: &str = include_str!("../../assets/brand/mark.svg");

/// The paths of the mark: the text between the root tag and `</svg>`.
fn mark_paths() -> &'static str {
    let start = MARK_SVG.find("<path").unwrap_or(0);
    let end = MARK_SVG.rfind("</svg>").unwrap_or(MARK_SVG.len());
    MARK_SVG.get(start..end).unwrap_or("")
}

/// A panel with a one pixel notch at each corner, inset by `i`.
fn panel(i: u32) -> String {
    let (w, h) = (W - 2 * i, H - 2 * i);
    format!(
        "M{x} {i}h{a}v1h1v{b}h-1v1h-{a}v-1h-1v-{b}h1z",
        x = i + 1,
        a = w - 2,
        b = h - 2
    )
}

fn text(out: &mut Vec<String>, fill: &str, d: String) {
    if !d.is_empty() {
        out.push(format!(r#"<path fill="{fill}" d="{d}"/>"#));
    }
}

/// The SVG text of the card.
pub fn svg(c: &CardData) -> String {
    let tiles = c.tiles();
    let label = tiles
        .iter()
        .map(|t| format!("{} {}", t.label, t.value))
        .collect::<Vec<_>>()
        .join(", ");
    let mut body = vec![
        format!(r#"<path fill="{BORDER}" d="{}"/>"#, panel(0)),
        format!(r#"<path fill="{NAVY}" d="{}"/>"#, panel(1)),
        format!(r#"<g transform="translate(8 8)">{}</g>"#, mark_paths()),
    ];
    text(&mut body, SAIL, path("kifune", 48, 10, 2));
    text(&mut body, GOLD, path("stats", 48 + 7 * 12, 10, 2));
    text(
        &mut body,
        MIST,
        path("heavy work, off the laptop", 48, 30, 1),
    );
    let date = format!("as of {}", c.date());
    text(&mut body, MIST, path(&date, W - 10 - width(&date), 12, 1));
    body.push(format!(
        r#"<path fill="{RULE}" d="M8 46h{}v1h-{}z"/>"#,
        W - 16,
        W - 16
    ));
    let mut labels = String::new();
    let mut values = String::new();
    for (i, t) in tiles.iter().enumerate() {
        let i = u32::try_from(i).unwrap_or(0);
        let (x, y) = (12 + (i % 3) * 100, 54 + (i / 3) * 36);
        labels.push_str(&path(t.label, x, y, 1));
        values.push_str(&path(&t.value, x, y + 12, 2));
    }
    text(&mut body, MIST, labels);
    text(&mut body, SAIL, values);
    format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{sw}" height="{sh}" "#,
            r#"shape-rendering="crispEdges" role="img" aria-label="kifune stats: {label}">"#,
            "\n<title>kifune stats: {label}</title>\n{body}\n</svg>\n"
        ),
        w = W,
        h = H,
        sw = W * SCALE,
        sh = H * SCALE,
        label = label,
        body = body.join("\n"),
    )
}

/// A copperplate seascape and six readings from the same numeric allow-list.
pub fn ocean_svg(c: &CardData) -> String {
    use std::fmt::Write;

    let tiles = c.tiles();
    let description = tiles
        .iter()
        .map(|t| format!("{} {}", t.label, t.value))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 376 150" width="752" height="300" role="img" aria-label="kifune stats: {description}"><title>kifune stats: {description}</title>
<rect width="376" height="150" rx="4" fill="#10282e"/><rect x="3" y="3" width="370" height="144" rx="2" fill="none" stroke="#79958c"/>
<svg x="7" y="7" width="114" height="136" viewBox="0 0 114 136" overflow="hidden"><rect width="114" height="136" fill="#22434b"/>
<circle cx="73" cy="44" r="24" fill="none" stroke="#c19e70" stroke-width=".6"/><circle cx="73" cy="44" r="21" fill="#e8c592"/>
<path d="M0 61l14-9 7 3 9-7 16 14 14-3 15 7 15-9 8 3 16-8v32H0z" fill="#506763"/>
<path d="M0 68q32-9 60-1t54-3v74H0z" fill="#15383f"/><g fill="none" stroke="#86afa5" stroke-width=".75">"##
    );
    for row in 0..22 {
        let y = 70 + row * 3;
        let x = -22 + (row * 7) % 21;
        writeln!(out, r#"<path d="M{x} {y}q10 -4 20 0t20 0 20 0 20 0 20 0 20 0 20 0" stroke-dasharray="19 3 4 2"/>"#).unwrap();
    }
    write!(out, r##"</g><g transform="translate(12 46) scale(1.45)" shape-rendering="crispEdges">{}</g></svg>"##, mark_paths()).unwrap();
    let mut letters = Vec::new();
    text(&mut letters, SAIL, path("kifune", 131, 12, 2));
    text(&mut letters, "#efc58b", path("stats", 212, 12, 2));
    text(&mut letters, MIST, path(&c.date(), 305, 17, 1));
    out.push_str(
        r##"<path d="M131 36h231m-231 36h231m-231 36h231" stroke="#486766" stroke-width=".75"/>"##,
    );
    for (i, tile) in tiles.iter().enumerate() {
        let x = 131 + (i as u32 % 2) * 120;
        let y = 41 + (i as u32 / 2) * 36;
        text(&mut letters, MIST, path(tile.label, x, y, 1));
        text(&mut letters, SAIL, path(&tile.value, x, y + 11, 2));
    }
    out.push_str(&letters.join("\n"));
    out.push_str("</svg>\n");
    out
}

/// The HTML page that wraps the card. It sets a light or dark page to
/// match the viewer, and scales the card down on a narrow screen.
pub fn html(c: &CardData) -> String {
    wrap_html(&svg(c))
}

/// Wrap the exact SVG written alongside this page.
pub(crate) fn wrap_html(svg: &str) -> String {
    format!(
        concat!(
            "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n",
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n",
            "<title>kifune stats</title>\n<style>\n",
            ":root {{ color-scheme: light dark; }}\n",
            "body {{ margin: 0; min-height: 100vh; display: grid; place-items: center; background: #f6f8fa; }}\n",
            "@media (prefers-color-scheme: dark) {{ body {{ background: #0d1117; }} }}\n",
            "svg {{ max-width: calc(100vw - 32px); height: auto; }}\n",
            "</style>\n</head>\n<body>\n{svg}</body>\n</html>\n"
        ),
        svg = svg
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_comes_from_the_brand_asset() {
        assert!(mark_paths().starts_with("<path fill=\"#3d2412\""));
        assert!(!mark_paths().contains("</svg>"));
    }

    #[test]
    fn the_panel_closes() {
        assert_eq!(panel(1), "M2 1h316v1h1v124h-1v1h-316v-1h-1v-124h1z");
    }
}
