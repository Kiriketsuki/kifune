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

/// The HTML page that wraps the card. It sets a light or dark page to
/// match the viewer, and scales the card down on a narrow screen.
pub fn html(c: &CardData) -> String {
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
        svg = svg(c)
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
