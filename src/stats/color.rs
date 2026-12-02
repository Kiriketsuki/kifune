//! Whether the terminal report gets colour, and how many colours.
//!
//! `decide` is pure. The caller passes the flag, the env lookup, the tty
//! test and the Windows console switch, so a test can drive each case
//! without a real terminal and without `set_var`.

use anstyle::{Ansi256Color, Color, RgbColor, Style};

use crate::error::{Error, Result};

/// The `--color` flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// Colour only on a terminal, after the env rules.
    #[default]
    Auto,
    Always,
    Never,
}

/// Parses a `--color` value.
pub fn parse_choice(text: &str) -> Result<Choice> {
    match text {
        "auto" => Ok(Choice::Auto),
        "always" => Ok(Choice::Always),
        "never" => Ok(Choice::Never),
        other => Err(Error::Usage(format!(
            "--color wants auto, always or never, not {other:?}"
        ))),
    }
}

/// How many colours the escape codes use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// 24-bit colour: the exact card palette.
    Truecolor,
    /// The 256-colour palette: the nearest index to each card colour.
    Ansi256,
}

/// The inputs of `decide`.
pub struct Inputs<'a> {
    pub choice: Choice,
    /// True when the report uses the ASCII charset, from `--ascii` or the
    /// `TERM=dumb` and locale fall back. ASCII output never gets colour.
    pub ascii: bool,
    /// True when stdout is a terminal.
    pub tty: bool,
    /// True when stdout is a Windows console. Git Bash (mintty) gives a
    /// pipe that is a terminal but not a console.
    pub console: bool,
    pub windows: bool,
    pub env: &'a dyn Fn(&str) -> Option<String>,
}

/// Returns the colour depth, or `None` for plain text. The order is:
/// ASCII, then `--color`, then `NO_COLOR`, then `CLICOLOR_FORCE` and
/// `FORCE_COLOR`, then the tty test. `enable_vt` turns on virtual
/// terminal processing on a Windows console and returns true when it
/// worked. `decide` calls it only on Windows, and only when colour is on.
pub fn decide(i: &Inputs, enable_vt: &mut dyn FnMut() -> bool) -> Option<Depth> {
    let set = |k: &str| (i.env)(k).filter(|v| !v.is_empty());
    let on = match i.choice {
        _ if i.ascii => false,
        Choice::Never => false,
        Choice::Always => true,
        Choice::Auto if set("NO_COLOR").is_some() => false,
        Choice::Auto if forced(&set) => true,
        Choice::Auto => i.tty,
    };
    if !on {
        return None;
    }
    let vt = i.windows && enable_vt();
    // A forced or `always` run keeps colour when the switch fails: the
    // user asked for escapes. An `auto` run on Windows keeps colour only
    // when the switch worked, or when stdout is not a console and TERM
    // names a terminal, such as mintty, which reads escapes itself. A
    // legacy console with no switch prints escapes as text, so it gets
    // plain text.
    let auto_tty = i.choice == Choice::Auto && set("NO_COLOR").is_none() && !forced(&set);
    let mintty = !i.console && term_reads_ansi(&set);
    if i.windows && auto_tty && !vt && !mintty {
        return None;
    }
    Some(depth(&set, vt))
}

/// True when `CLICOLOR_FORCE` or `FORCE_COLOR` asks for colour. The value
/// `0` and, for `FORCE_COLOR`, `false` do not ask.
fn forced(set: &dyn Fn(&str) -> Option<String>) -> bool {
    let clicolor = set("CLICOLOR_FORCE").is_some_and(|v| v != "0");
    let force = set("FORCE_COLOR").is_some_and(|v| v != "0" && v != "false");
    clicolor || force
}

fn term_reads_ansi(set: &dyn Fn(&str) -> Option<String>) -> bool {
    set("TERM").is_some_and(|t| t != "dumb")
}

/// `COLORTERM` names 24-bit colour, or the Windows console switch
/// worked. A Windows 10 or later console shows 24-bit colour.
fn depth(set: &dyn Fn(&str) -> Option<String>, vt: bool) -> Depth {
    let colorterm = set("COLORTERM").is_some_and(|v| v == "truecolor" || v == "24bit");
    if colorterm || vt {
        Depth::Truecolor
    } else {
        Depth::Ansi256
    }
}

/// What a painted span shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// No style. It keeps data, such as a repo or a host, from a rule.
    Plain,
    /// The `kifune stats:` prefix.
    Title,
    /// A section heading.
    Heading,
    /// The rule line of a heading.
    Rule,
    /// A bar, a sparkline or a punch-card cell.
    Bar,
    /// A label word, and an empty punch-card cell.
    Dim,
    /// A good number, such as the job time moved or no failures.
    Good,
    /// A failure or a block.
    Bad,
    /// A spend warning, a refused run or a stale peer.
    Warn,
    /// The total cost.
    Money,
}

/// One card colour with its nearest 256-colour index.
struct Swatch {
    rgb: (u8, u8, u8),
    index: u8,
}

/// The card palette, from `src/stats/card_svg.rs` and `PAL` in
/// `assets/brand/build.py`. The card has no green and no red, so `GOOD`
/// and `BAD` are new. Each one is a 256-colour entry, so both depths show
/// the same colour. NAVY, RULE and SAIL are not used, because each one
/// fades into a dark or a light background.
const BORDER: Swatch = Swatch {
    rgb: (0x5f, 0xa8, 0xc4),
    index: 74,
};
const MIST: Swatch = Swatch {
    rgb: (0xb4, 0xd3, 0xde),
    index: 152,
};
const GOLD: Swatch = Swatch {
    rgb: (0xf2, 0xb8, 0x4b),
    index: 215,
};
const GOOD: Swatch = Swatch {
    rgb: (0x87, 0xd7, 0x87),
    index: 114,
};
const BAD: Swatch = Swatch {
    rgb: (0xff, 0x5f, 0x5f),
    index: 203,
};

fn color(s: &Swatch, d: Depth) -> Color {
    match d {
        Depth::Truecolor => Color::Rgb(RgbColor(s.rgb.0, s.rgb.1, s.rgb.2)),
        Depth::Ansi256 => Color::Ansi256(Ansi256Color(s.index)),
    }
}

/// The style of `role` at depth `d`.
pub fn style(role: Role, d: Depth) -> Style {
    let fg = |s: &Swatch| Style::new().fg_color(Some(color(s, d)));
    match role {
        Role::Plain => Style::new(),
        Role::Title => Style::new().bold(),
        Role::Heading => fg(&GOLD).bold(),
        Role::Rule | Role::Bar => fg(&BORDER),
        Role::Dim => Style::new().dimmed(),
        Role::Good => fg(&GOOD),
        Role::Bad => fg(&BAD).bold(),
        Role::Warn => fg(&GOLD),
        Role::Money => fg(&MIST),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        choice: Choice,
        tty: bool,
        windows: bool,
        vars: &[(&str, &str)],
        vt: bool,
    ) -> Option<Depth> {
        let env = |k: &str| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        };
        let i = Inputs {
            choice,
            ascii: false,
            tty,
            console: windows && tty,
            windows,
            env: &env,
        };
        decide(&i, &mut || vt)
    }

    #[test]
    fn auto_follows_the_tty() {
        assert_eq!(
            run(Choice::Auto, true, false, &[], false),
            Some(Depth::Ansi256)
        );
        assert_eq!(run(Choice::Auto, false, false, &[], false), None);
    }

    #[test]
    fn the_flag_wins_over_the_env() {
        let no = [("NO_COLOR", "1")];
        assert!(run(Choice::Always, false, false, &no, false).is_some());
        let force = [("CLICOLOR_FORCE", "1"), ("FORCE_COLOR", "1")];
        assert_eq!(run(Choice::Never, true, false, &force, false), None);
    }

    #[test]
    fn no_color_needs_a_value_and_wins_over_force() {
        assert_eq!(
            run(Choice::Auto, true, false, &[("NO_COLOR", "1")], false),
            None
        );
        assert!(run(Choice::Auto, true, false, &[("NO_COLOR", "")], false).is_some());
        let both = [("NO_COLOR", "1"), ("CLICOLOR_FORCE", "1")];
        assert_eq!(run(Choice::Auto, false, false, &both, false), None);
    }

    #[test]
    fn force_turns_colour_on_for_a_pipe() {
        assert!(
            run(
                Choice::Auto,
                false,
                false,
                &[("CLICOLOR_FORCE", "1")],
                false
            )
            .is_some()
        );
        assert!(run(Choice::Auto, false, false, &[("FORCE_COLOR", "3")], false).is_some());
        for off in [
            ("CLICOLOR_FORCE", "0"),
            ("FORCE_COLOR", "0"),
            ("FORCE_COLOR", "false"),
        ] {
            assert_eq!(
                run(Choice::Auto, false, false, &[off], false),
                None,
                "{off:?}"
            );
        }
    }

    #[test]
    fn ascii_is_always_plain() {
        let env = |_: &str| None;
        let i = Inputs {
            choice: Choice::Always,
            ascii: true,
            tty: true,
            console: false,
            windows: false,
            env: &env,
        };
        assert_eq!(decide(&i, &mut || true), None);
    }

    /// An `auto` run on a Windows terminal.
    fn windows_auto(console: bool, vars: &[(&str, &str)], vt: bool) -> Option<Depth> {
        let env = |k: &str| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        };
        let i = Inputs {
            choice: Choice::Auto,
            ascii: false,
            tty: true,
            console,
            windows: true,
            env: &env,
        };
        decide(&i, &mut || vt)
    }

    #[test]
    fn a_windows_console_needs_the_switch() {
        let term = [("TERM", "xterm-256color")];
        assert_eq!(windows_auto(true, &[], true), Some(Depth::Truecolor));
        assert_eq!(windows_auto(true, &[], false), None);
        // A legacy console with TERM set still prints escapes as text.
        assert_eq!(windows_auto(true, &term, false), None);
        assert_eq!(
            run(Choice::Always, false, true, &[], false),
            Some(Depth::Ansi256)
        );
    }

    #[test]
    fn mintty_needs_a_term() {
        let term = [("TERM", "xterm-256color")];
        assert_eq!(windows_auto(false, &term, false), Some(Depth::Ansi256));
        assert_eq!(windows_auto(false, &[], false), None);
        assert_eq!(windows_auto(false, &[("TERM", "dumb")], false), None);
    }

    #[test]
    fn the_switch_runs_only_on_windows_with_colour_on() {
        let env = |_: &str| None;
        let mut calls = 0;
        for (windows, choice) in [(false, Choice::Always), (true, Choice::Never)] {
            let i = Inputs {
                choice,
                ascii: false,
                tty: true,
                console: windows,
                windows,
                env: &env,
            };
            decide(&i, &mut || {
                calls += 1;
                true
            });
        }
        assert_eq!(calls, 0);
    }

    #[test]
    fn colorterm_picks_24_bit() {
        let vars = [("COLORTERM", "truecolor")];
        assert_eq!(
            run(Choice::Auto, true, false, &vars, false),
            Some(Depth::Truecolor)
        );
    }

    #[test]
    fn choices_parse() {
        assert_eq!(parse_choice("always").unwrap(), Choice::Always);
        assert!(parse_choice("yes").is_err());
    }
}
