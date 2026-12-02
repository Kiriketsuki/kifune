//! Cleans the boat error text that an `up` line keeps.
//!
//! A boat message can be huge, and it can hold characters that reorder or
//! hide text in a terminal. `prepare` cuts it to a safe upper bound and
//! cleans it before any mask runs. `short_text` then masks and cuts it to
//! the length that the log keeps.

use crate::error::redact;
use crate::guard::is_invisible;

/// The longest error code or message that an `up` line keeps, in
/// characters.
pub const MAX_ERROR_CHARS: usize = 200;

/// The most characters of a raw boat text that kifune cleans and masks.
/// The bound keeps the scrub and redact passes small for a huge message.
pub const MAX_RAW_CHARS: usize = 4096;

/// The line separator (Zl) and the paragraph separator (Zp).
const LINE_BREAKS: [char; 2] = ['\u{2028}', '\u{2029}'];

/// Cuts `text` to `MAX_RAW_CHARS`, turns each control character (Cc), line
/// separator (Zl) and paragraph separator (Zp) into a space, and drops
/// each other character that `guard::is_invisible` names: format (Cf)
/// characters, variation selectors and blank fillers. Call it before any
/// mask.
///
/// The drop runs before the mask, so an invisible character inside a
/// token cannot hide the token from the mask. The peer import drops the
/// same characters, so it cannot rebuild a token that the mask missed. When the cut shortens the text,
/// `prepare` also drops the last word. That word can be the head of a
/// token that the cut split, and no mask matches a split token. A secret
/// never holds whitespace, so a whole token always ends before that word.
pub fn prepare(text: &str) -> String {
    clean(text, false)
}

/// Runs `prepare`, but keeps each line feed, so a multi-line error such
/// as an exec stderr tail stays readable. Each other control character
/// still turns into a space, so a carriage return cannot overwrite a
/// line in a terminal.
pub fn prepare_lines(text: &str) -> String {
    clean(text, true)
}

/// Runs `prepare_lines`, then `redact`, then trims the text. kifune uses
/// it for an error line that it prints or returns as a whole.
pub fn clean_text(text: &str) -> String {
    redact(&prepare_lines(text)).trim().to_string()
}

/// Prepares exec output for `redact`. It drops each ANSI escape sequence,
/// each control character except whitespace and NUL, and each other
/// character that `guard::is_invisible` names. A token split by one of
/// them is whole again when the mask runs. NUL stays and ends a token,
/// because it often parts two fields, such as in `/proc/<pid>/environ`.
/// The text keeps its line feeds and is not cut, so a failed run still
/// shows its last lines.
pub fn exec_output(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            crate::guard::skip_escape(&mut chars);
        } else if c == '\0' || c.is_whitespace() || !is_invisible(c) {
            out.push(c);
        }
    }
    out
}

/// Drops each well-formed ANSI escape sequence and keeps all else. A
/// token split by a colour code is then whole for the mask.
pub fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            crate::guard::skip_escape(&mut chars);
        } else {
            out.push(c);
        }
    }
    out
}

/// Runs the clean step of `prepare_lines` with no cut. kifune scrubs the
/// result and cuts it after the scrub, so the cut cannot part a mask key
/// from its value.
pub fn prepare_lines_whole(text: &str) -> String {
    clean_with(text, true, usize::MAX)
}

fn clean(text: &str, keep_lf: bool) -> String {
    clean_with(text, keep_lf, MAX_RAW_CHARS)
}

fn clean_with(text: &str, keep_lf: bool, limit: usize) -> String {
    let (head, cut) = match text.char_indices().nth(limit) {
        Some((at, _)) => (&text[..at], true),
        None => (text, false),
    };
    let clean: String = head
        .chars()
        .filter_map(|c| {
            if keep_lf && c == '\n' {
                Some(c)
            } else if c.is_control() || LINE_BREAKS.contains(&c) {
                Some(' ')
            } else if is_invisible(c) {
                None
            } else {
                Some(c)
            }
        })
        .collect();
    if !cut {
        return clean;
    }
    match clean.rfind(char::is_whitespace) {
        Some(at) => clean[..at].to_string(),
        None => String::new(),
    }
}

/// Runs `prepare`, then `redact`, then trims the text and cuts it to
/// `MAX_ERROR_CHARS`. The mask runs before the final cut, so that cut
/// never splits a token below the length that `redact` matches.
pub fn short_text(text: &str) -> String {
    let masked = redact(&prepare(text));
    masked.trim().chars().take(MAX_ERROR_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake GitHub token that `redact` masks.
    fn fake_token() -> String {
        format!("ghp_{}", "a".repeat(36))
    }

    #[test]
    fn format_and_separator_characters_do_not_pass() {
        let text = "a\u{2028}b\u{2029}c\u{202E}d\u{200B}e\u{2066}f\u{FEFF}g\u{E0041}h\u{AD}i";
        assert_eq!(short_text(text), "a b cdefghi");
    }

    /// Each of these passed a Cf-only filter. The peer import strips them,
    /// so a token split by one would come back whole in the stats.
    #[test]
    fn blank_fillers_and_variation_selectors_do_not_pass() {
        let chars = [
            '\u{034F}',
            '\u{115F}',
            '\u{1160}',
            '\u{3164}',
            '\u{FFA0}',
            '\u{FE00}',
            '\u{FE0F}',
            '\u{E0100}',
            '\u{E01EF}',
        ];
        for c in chars {
            let got = short_text(&format!("a{c}b"));
            assert_eq!(got, "ab", "U+{:04X}", u32::from(c));
        }
    }

    #[test]
    fn prepare_lines_keeps_only_the_line_feed() {
        assert_eq!(prepare_lines("a\nb\rc\u{2028}d\u{202E}e"), "a\nb c de");
    }

    #[test]
    fn clean_text_masks_a_split_token_and_trims() {
        let token = fake_token();
        let hidden = format!("{}\u{034F}{}", &token[..10], &token[10..]);
        assert_eq!(clean_text(&format!("  bad {hidden}\n")), "bad ***");
    }

    #[test]
    fn exec_output_keeps_whitespace_and_nul_and_drops_the_rest() {
        let text = "a\n\tb\u{200B}c\u{202E}d\u{7}e\u{7f}f\0g\u{1b}[31mh\r\n";
        assert_eq!(exec_output(text), "a\n\tbcdef\0gh\r\n");
    }

    /// Each of these used to split a token past the mask (#77).
    #[test]
    fn exec_output_joins_a_token_split_by_a_control_or_an_escape() {
        let token = fake_token();
        for split in ["\u{7}", "\u{7f}", "\u{1b}[0m", "\u{200B}"] {
            let text = format!("x {}{split}{} y", &token[..14], &token[14..]);
            assert_eq!(redact(&exec_output(&text)), "x *** y", "{split:?}");
        }
    }

    /// NUL ends a token, so the next field stays readable.
    #[test]
    fn exec_output_keeps_nul_as_the_end_of_a_token() {
        let text = format!("{}\0HOME=/root", fake_token());
        assert_eq!(redact(&exec_output(&text)), "***\0HOME=/root");
    }

    /// An unterminated sequence must not hide the rest of the output.
    #[test]
    fn an_unterminated_escape_keeps_the_rest() {
        assert_eq!(strip_escapes("a\u{1b}]title\nrest"), "a]title\nrest");
        assert_eq!(strip_escapes("a\u{1b}[31\nrest"), "a[31\nrest");
        assert_eq!(strip_escapes("a\u{1b}[31mb\u{1b}]0;t\u{7}c"), "abc");
        assert_eq!(strip_escapes("a\u{1b}]8;;x\u{1b}\\b"), "ab");
        let long = format!("a\u{1b}]{}", "x".repeat(600));
        assert!(strip_escapes(&long).ends_with("xxx"));
    }

    #[test]
    fn prepare_lines_whole_does_not_cut() {
        let text = "w ".repeat(MAX_RAW_CHARS);
        assert_eq!(prepare_lines_whole(&text), text);
    }

    #[test]
    fn control_characters_become_spaces() {
        assert_eq!(short_text("a\nb\tc\u{1b}[31md"), "a b c [31md");
    }

    #[test]
    fn plain_text_passes_unchanged() {
        assert_eq!(
            short_text("quota reached: café ünïcode"),
            "quota reached: café ünïcode"
        );
    }

    #[test]
    fn a_format_character_cannot_hide_a_token_from_the_mask() {
        let token = fake_token();
        let hidden = format!("{}\u{200B}{}", &token[..10], &token[10..]);
        let got = short_text(&format!("bad key {hidden} end"));
        assert_eq!(got, "bad key *** end");
    }

    #[test]
    fn a_short_text_is_not_cut_by_prepare() {
        let text = "x".repeat(MAX_RAW_CHARS);
        assert_eq!(prepare(&text), text);
    }

    #[test]
    fn the_raw_cut_drops_the_split_word() {
        let text = format!("{} {}", "w".repeat(MAX_RAW_CHARS - 10), "y".repeat(20));
        let got = prepare(&text);
        assert_eq!(got, "w".repeat(MAX_RAW_CHARS - 10));
    }

    #[test]
    fn a_long_text_with_no_space_is_dropped() {
        assert_eq!(prepare(&"z".repeat(MAX_RAW_CHARS + 1)), "");
    }

    /// Leading blanks shrink to nothing under `trim`. The split token head
    /// would then land inside the kept 200 characters.
    #[test]
    fn a_token_split_after_blank_lead_does_not_leak() {
        let token = fake_token();
        let lead = "\n".repeat(MAX_RAW_CHARS - 12);
        let got = short_text(&format!("{lead}{token} tail"));
        assert!(!got.contains("ghp_"), "{got:?}");
        assert!(!got.contains("aaaa"), "{got:?}");
    }

    /// Each masked token shrinks to `***`. The split token head would then
    /// move inside the kept 200 characters.
    #[test]
    fn a_token_split_after_many_masks_does_not_leak() {
        let split_at = MAX_RAW_CHARS - 12;
        let mut text = String::new();
        while text.len() < split_at - 300 {
            text.push_str(&format!("ghp_{} ", "a".repeat(200)));
        }
        let fill = split_at - text.len() - "ghp_ ".len();
        text.push_str(&format!("ghp_{} ", "a".repeat(fill)));
        assert_eq!(text.len(), split_at);
        text.push_str(&fake_token());
        let got = short_text(&text);
        assert!(!got.contains("ghp_"), "{got:?}");
        assert!(!got.contains('a'), "{got:?}");
    }

    #[test]
    fn a_huge_message_is_cut_and_masked() {
        let token = fake_token();
        let text = format!("{token} {}", "word ".repeat(100_000));
        let got = short_text(&text);
        assert!(got.starts_with("*** word"), "{got}");
        assert_eq!(got.chars().count(), MAX_ERROR_CHARS);
    }
}
