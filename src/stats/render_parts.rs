//! Small text pieces for the stats report: sparklines, bars, durations and
//! money. Each takes a `Charset`, so the ASCII fallback has the same shape.

use super::render::Charset;

const SPARK_UNICODE: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const SPARK_ASCII: [char; 8] = ['_', '.', '-', '~', '=', '+', '*', '#'];
const SHADE_UNICODE: [char; 5] = ['·', '░', '▒', '▓', '█'];
const SHADE_ASCII: [char; 5] = ['.', ':', '+', '*', '#'];

/// Returns one sparkline character per value, scaled to the largest value.
/// A zero value shows the lowest mark. All zeros give the lowest mark too.
pub fn sparkline(values: &[u64], cs: Charset) -> String {
    let marks = match cs {
        Charset::Unicode => SPARK_UNICODE,
        Charset::Ascii => SPARK_ASCII,
    };
    let max = values.iter().copied().max().unwrap_or(0);
    values
        .iter()
        .map(|&v| marks[scale(v, max, marks.len() - 1)])
        .collect()
}

/// Returns one shade character for a punch-card cell. Zero is the dot, so
/// an empty hour stays visible as a grid.
pub fn shade(value: u64, max: u64, cs: Charset) -> char {
    let marks = match cs {
        Charset::Unicode => SHADE_UNICODE,
        Charset::Ascii => SHADE_ASCII,
    };
    if value == 0 {
        return marks[0];
    }
    marks[1 + scale(value, max, marks.len() - 2)]
}

/// Maps `v` in `0..=max` to `0..=top`, rounding up so any non-zero value
/// leaves the floor.
fn scale(v: u64, max: u64, top: usize) -> usize {
    if max == 0 || v == 0 {
        return 0;
    }
    let top = top as u64;
    let step = (v * top).div_ceil(max);
    usize::try_from(step.min(top)).unwrap_or(0)
}

/// Returns a bar of at most `width` cells for `value` out of `max`. The
/// Unicode bar uses eighth blocks for the last cell.
pub fn bar(value: u64, max: u64, width: usize, cs: Charset) -> String {
    if max == 0 || value == 0 {
        return String::new();
    }
    let eighths = (u128::from(value) * (width as u128) * 8).div_ceil(u128::from(max));
    let eighths = usize::try_from(eighths).unwrap_or(0).min(width * 8);
    match cs {
        Charset::Ascii => "#".repeat(eighths.div_ceil(8)),
        Charset::Unicode => {
            let full = "█".repeat(eighths / 8);
            let part = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"][eighths % 8];
            full + part
        }
    }
}

/// Formats seconds as `42s`, `3m05s`, `2h07m` or `3d04h`.
pub fn dur(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m{:02}s", secs / 60, secs % 60),
        3600..86_400 => format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60),
        _ => format!("{}d{:02}h", secs / 86_400, (secs % 86_400) / 3600),
    }
}

/// Formats milliseconds as seconds with one decimal, such as `38.2s`.
pub fn dur_ms(ms: u64) -> String {
    if ms >= 60_000 {
        return dur(ms / 1000);
    }
    format!("{}.{}s", ms / 1000, (ms % 1000) / 100)
}

/// Formats micro-USD, rounded. Under one cent it shows four decimals, so
/// a short run never prints as `$0.00`.
pub fn usd(micros: u64) -> String {
    if micros < 9_950 {
        let tenths = (micros + 50) / 100;
        return format!("$0.{tenths:04}");
    }
    let cents = (micros + 5_000) / 10_000;
    format!("${}.{:02}", cents / 100, cents % 100)
}

/// Returns `part / whole` as a whole percent, rounded.
pub fn pct(part: u64, whole: u64) -> u64 {
    super::math::div_round(part * 100, whole).unwrap_or(0)
}

/// Cuts `text` to `max` characters, with a marker when it cuts.
/// Cleans a string that came from boat or a peer, before it is clipped.
/// Each control character, such as an escape, turns into a space, and
/// each invisible character drops out. So boat text cannot move the
/// cursor, hide text or change the colour of the report.
pub fn clean(text: &str) -> String {
    crate::events::prepare(text)
}

pub fn clip(text: &str, max: usize, cs: Charset) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mark = match cs {
        Charset::Unicode => "…",
        Charset::Ascii => "~",
    };
    text.chars().take(max.saturating_sub(1)).collect::<String>() + mark
}

/// A section heading that fills the report width with a rule.
pub fn heading(title: &str, cs: Charset) -> String {
    let rule = match cs {
        Charset::Unicode => "─",
        Charset::Ascii => "-",
    };
    let lead = rule.repeat(2);
    let tail = rule.repeat(super::render::WIDTH.saturating_sub(title.chars().count() + 4));
    format!("{lead} {title} {tail}")
}

/// Formats a UTC offset as `UTC+08:00`.
pub fn offset(min: i32) -> String {
    let sign = if min < 0 { '-' } else { '+' };
    let a = min.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", a / 60, a % 60)
}

/// Picks the charset from the environment. `TERM=dumb` and a Unix locale
/// without UTF-8 give ASCII. Windows 10 and later consoles draw the block
/// characters, and Rust writes to them as UTF-16, so Windows gets Unicode.
pub fn charset(env: &dyn Fn(&str) -> Option<String>, windows: bool) -> Charset {
    if env("TERM").as_deref() == Some("dumb") {
        return Charset::Ascii;
    }
    if windows {
        return Charset::Unicode;
    }
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|k| env(k).filter(|v| !v.is_empty()))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if locale.contains("utf-8") || locale.contains("utf8") {
        Charset::Unicode
    } else {
        Charset::Ascii
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_time() {
        assert_eq!(usd(420), "$0.0004");
        assert_eq!(usd(868), "$0.0009", "rounds, never truncates");
        assert_eq!(usd(9_949), "$0.0099");
        assert_eq!(usd(9_950), "$0.01");
        assert_eq!(usd(2_594_000), "$2.59");
        assert_eq!(usd(5_000_000), "$5.00");
        assert_eq!(dur(42), "42s");
        assert_eq!(dur(185), "3m05s");
        assert_eq!(dur(7620), "2h07m");
        assert_eq!(dur_ms(38_250), "38.2s");
        assert_eq!(dur_ms(65_000), "1m05s");
        assert_eq!(offset(480), "UTC+08:00");
        assert_eq!(offset(-330), "UTC-05:30");
    }

    #[test]
    fn marks_scale() {
        assert_eq!(sparkline(&[0, 4, 8], Charset::Ascii), "_=#");
        assert_eq!(sparkline(&[0, 0], Charset::Unicode), "▁▁");
        assert_eq!(bar(8, 8, 4, Charset::Unicode), "████");
        assert_eq!(bar(1, 8, 4, Charset::Unicode), "▌");
        assert_eq!(bar(1, 8, 4, Charset::Ascii), "#");
        assert_eq!(bar(0, 8, 4, Charset::Ascii), "");
        assert_eq!(shade(0, 9, Charset::Ascii), '.');
        assert_eq!(shade(9, 9, Charset::Ascii), '#');
        assert_eq!(clip("abcdef", 4, Charset::Ascii), "abc~");
    }
}
