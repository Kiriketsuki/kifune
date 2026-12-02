//! `kifune stats --card <path>` and `kifune stats --publish`.
//!
//! Both build the card from the `--json` report through the allow-list in
//! `stats::card`, so no repo name, host name, login, path or reason
//! reaches the card file or the gist.

use std::path::{Path, PathBuf};

use super::Options;
use super::publish::{self, GhProcess, GhRunner, Request};
use crate::config;
use crate::error::{Error, Result};
use crate::stats::card::CardData;
use crate::stats::card_svg;

/// Refuses the flags that do not mix with `--card` or `--publish`.
pub fn check_flags(o: &Options) -> Result<()> {
    if o.ocean_card && (o.card.is_none() || o.publish) {
        return Err(Error::Usage(
            "--card-theme ocean requires a local --card without --publish".into(),
        ));
    }
    if o.yes && !o.publish {
        return Err(Error::Usage("--yes goes with --publish".into()));
    }
    if o.card.is_none() && !o.publish {
        return Ok(());
    }
    if o.json || o.export || o.show_private {
        return Err(Error::Usage(
            "--card and --publish do not take --json, --export or --show-private".into(),
        ));
    }
    if let Some(p) = &o.card {
        svg_path(p)?;
    }
    Ok(())
}

/// The SVG path and the HTML path of `--card <path>`. The path must end
/// with `.svg`. The HTML page goes next to it with `.html`.
pub fn svg_path(path: &str) -> Result<(PathBuf, PathBuf)> {
    let svg = PathBuf::from(path);
    let is_svg = svg
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if !is_svg {
        return Err(Error::Usage(format!(
            "--card wants a path that ends with .svg, not {path:?}"
        )));
    }
    let html = svg.with_extension("html");
    Ok((svg, html))
}

/// Writes the SVG and the HTML page, and prints the summary.
pub fn write_card(path: &str, data: &CardData) -> Result<()> {
    write_local(path, data, false)
}

/// Writes the SVG and the HTML page in the default theme, or in the
/// ocean theme when `ocean` is true. The HTML page wraps the same SVG
/// bytes, so the two files always show the same card.
pub(super) fn write_local(path: &str, data: &CardData, ocean: bool) -> Result<()> {
    let (svg, html) = svg_path(path)?;
    let image = if ocean {
        card_svg::ocean_svg(data)
    } else {
        card_svg::svg(data)
    };
    std::fs::write(&svg, &image)?;
    std::fs::write(&html, card_svg::wrap_html(&image))?;
    print!("{}", data.summary());
    println!(
        "kifune stats: wrote {} and {}",
        svg.display(),
        html.display()
    );
    Ok(())
}

/// Publishes the card to the gist on `github_user` with the real `gh`.
pub fn publish_card(data: &CardData, yes: bool) -> Result<()> {
    let cfg = config::load_no_write()?;
    let dir = config::config_dir()?;
    let url = publish_with(&GhProcess::default(), data, &cfg, yes, &dir)?;
    println!("{url}");
    Ok(())
}

/// Publishes the card through `gh`, and saves a new gist id in the config
/// file in `config_dir`. It returns the raw URL. Tests pass a fake `gh`.
pub fn publish_with(
    gh: &dyn GhRunner,
    data: &CardData,
    cfg: &config::Config,
    yes: bool,
    config_dir: &Path,
) -> Result<String> {
    if cfg.github_user.is_empty() {
        return Err(Error::Config(
            "github_user is not set. Run kifune init".into(),
        ));
    }
    let user = cfg.github_user.as_str();
    let gist_id = cfg.stats_gist_id.as_deref();
    print!("{}", data.summary());
    print!("{}", publish::target_lines(user, gist_id));
    let svg = card_svg::svg(data);
    let req = Request {
        svg: &svg,
        user,
        gist_id,
        yes,
    };
    let done = publish::publish(gh, &req)?;
    if done.created
        && let Err(e) = config::gist::save_id(config_dir, &done.gist_id)
    {
        return Err(Error::Config(format!(
            "kifune made gist {id} but could not save its id: {e}. Fix: add \"stats_gist_id\": \"{id}\" to {path}, or the next publish makes a second gist",
            id = done.gist_id,
            path = config_dir.join(config::CONFIG_FILE).display()
        )));
    }
    Ok(publish::raw_url(user, &done.gist_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ocean(card: Option<&str>, publish: bool) -> Options {
        Options {
            card: card.map(str::to_string),
            ocean_card: true,
            publish,
            ..Options::default()
        }
    }

    fn is_usage(r: Result<()>) -> bool {
        matches!(r, Err(Error::Usage(m)) if m.contains("--card-theme"))
    }

    #[test]
    fn the_ocean_theme_needs_a_local_card() {
        assert!(is_usage(check_flags(&ocean(None, false))));
    }

    #[test]
    fn the_ocean_theme_refuses_publish() {
        assert!(is_usage(check_flags(&ocean(Some("c.svg"), true))));
        assert!(is_usage(check_flags(&ocean(None, true))));
    }

    #[test]
    fn the_ocean_theme_passes_with_a_local_card() {
        assert!(check_flags(&ocean(Some("c.svg"), false)).is_ok());
    }
}
