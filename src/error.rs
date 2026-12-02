//! One error type for the whole crate, plus the redaction helper that every
//! user-visible error string passes through.

use std::fmt;

/// The text that replaces a secret value.
const MASK: &str = "***";

/// Key prefixes for boat API keys. A key token is the prefix plus at least
/// `MIN_KEY_TAIL` characters from `[A-Za-z0-9_-]`.
const KEY_PREFIXES: [&str; 2] = ["boat_", "box_"];

/// GitHub token prefixes. A GitHub token is the prefix plus at least
/// `MIN_KEY_TAIL` characters from `[A-Za-z0-9_]`. The class has no `-`,
/// because GitHub tokens never hold one.
const GITHUB_PREFIXES: [&str; 6] = ["gho_", "ghp_", "ghu_", "ghs_", "ghr_", "github_pat_"];

/// The shortest key tail that `redact` masks. Real boat keys carry 64
/// characters after the prefix. Tool names such as `boat_up` and the boat
/// error code for a starting sandbox are much shorter, so they stay readable.
const MIN_KEY_TAIL: usize = 20;

/// Markers whose following value is a secret. The value runs up to the next
/// delimiter.
const VALUE_MARKERS: [&str; 4] = ["_token=", "pairing-code", "pairingCode", "pairing_code"];

#[derive(Debug)]
pub enum Error {
    Usage(String),
    Guard(String),
    Config(String),
    Io(std::io::Error),
    Boat {
        status: u16,
        code: String,
        message: String,
    },
    Http(String),
    T3(String),
    Step {
        step: String,
        detail: String,
    },
    Mcp(String),
    /// A local tool did not answer in time. The message is complete and
    /// names the cause, so `Display` adds no prefix.
    Timeout(String),
    NotImplemented(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// Maps the error to a process exit code. A guard refusal and a usage
    /// error give 2, so a caller can tell "refused" from "failed".
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Usage(_) | Error::Guard(_) => 2,
            _ => 1,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Usage(m) => write!(f, "usage error: {m}"),
            Error::Guard(m) => write!(f, "refused: {m}"),
            Error::Config(m) => write!(f, "config error: {m}"),
            Error::Io(e) => write!(f, "io error: {e}"),
            Error::Boat {
                status,
                code,
                message,
            } => write!(f, "boat API error {status} {code}: {message}"),
            Error::Http(m) => write!(f, "http error: {m}"),
            Error::T3(m) => write!(f, "t3 error: {m}"),
            Error::Step { step, detail } => write!(f, "step {step} failed: {detail}"),
            Error::Mcp(m) => write!(f, "mcp error: {m}"),
            Error::Timeout(m) => write!(f, "{m}"),
            Error::NotImplemented(what) => write!(f, "not implemented: {what}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// A JSON error becomes an `Io` error of kind `InvalidData`. The enum has no
/// JSON variant, and a caller that needs more context maps the error itself.
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
}

/// Argument parse failures are usage errors, so they exit with code 2.
impl From<lexopt::Error> for Error {
    fn from(e: lexopt::Error) -> Self {
        Error::Usage(e.to_string())
    }
}

/// Replaces secrets in `s` with `***`.
///
/// It masks boat key tokens (`boat_` or `box_` plus at least 20 token
/// characters), GitHub tokens (`gho_`, `ghp_`, `ghu_`, `ghs_`, `ghr_` or
/// `github_pat_` plus at least 20 characters of `[A-Za-z0-9_]`), the value after
/// `_token=`, and the value after any pairing-code key. The scan works on
/// chars, so non-ASCII input is safe. Applying it twice gives the same result.
pub fn redact(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let without_keys = mask_key_tokens(&chars);
    mask_marked_values(&without_keys)
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_github_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_value_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '&' | ',' | ';' | '#' | '}' | ']' | ')' | '<' | '>'
        )
}

/// A line break counts as a separator, so a key at the end of one line
/// masks the value at the start of the next line.
fn is_separator(c: char) -> bool {
    matches!(c, '"' | '\'' | '=' | ':' | ' ' | '\t' | '\n' | '\r')
}

fn starts_with_at(chars: &[char], at: usize, prefix: &str) -> bool {
    let len = prefix.chars().count();
    chars
        .get(at..at + len)
        .is_some_and(|window| window.iter().copied().eq(prefix.chars()))
}

fn scan_while(chars: &[char], from: usize, pred: fn(char) -> bool) -> usize {
    chars[from..]
        .iter()
        .position(|&c| !pred(c))
        .map_or(chars.len(), |n| from + n)
}

/// The one word that may hold `box_` without a key after it. The exemption
/// names the safe word, so a key after an escape such as `\n`, `%20` or an
/// ANSI colour code still gets masked.
const SAFE_BOX_STEM: &str = "sand";

fn is_sandbox_word(chars: &[char], at: usize) -> bool {
    let stem_len = SAFE_BOX_STEM.chars().count();
    at >= stem_len && starts_with_at(chars, at - stem_len, SAFE_BOX_STEM)
}

/// Returns the end index of a key token that starts at `at`. A tail shorter
/// than `MIN_KEY_TAIL` is a plain word. `box_` inside `sandbox_` is always
/// exempt, so a long `sandbox_...` identifier stays readable too.
fn key_token_end(chars: &[char], at: usize) -> Option<usize> {
    KEY_PREFIXES.iter().find_map(|prefix| {
        if !starts_with_at(chars, at, prefix) {
            return None;
        }
        if *prefix == "box_" && is_sandbox_word(chars, at) {
            return None;
        }
        let start = at + prefix.chars().count();
        let end = scan_while(chars, start, is_token_char);
        (end - start >= MIN_KEY_TAIL).then_some(end)
    })
}

/// Returns the end index of a GitHub token that starts at `at`.
fn github_token_end(chars: &[char], at: usize) -> Option<usize> {
    GITHUB_PREFIXES.iter().find_map(|prefix| {
        if !starts_with_at(chars, at, prefix) {
            return None;
        }
        let start = at + prefix.chars().count();
        let end = scan_while(chars, start, is_github_token_char);
        (end - start >= MIN_KEY_TAIL).then_some(end)
    })
}

fn mask_key_tokens(chars: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match key_token_end(chars, i).or_else(|| github_token_end(chars, i)) {
            Some(end) => {
                out.extend(MASK.chars());
                i = end;
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

/// Finds a value marker at `at` and returns `(value_start, value_end)`.
/// The marker and the separators before the value stay in the output.
fn marked_value_span(chars: &[char], at: usize) -> Option<(usize, usize)> {
    let marker = VALUE_MARKERS
        .iter()
        .find(|m| starts_with_at(chars, at, m))?;
    let after_marker = at + marker.chars().count();
    let value_start = scan_while(chars, after_marker, is_separator);
    let last_before_value = chars[..value_start].last().copied()?;
    // A marker such as "pairing-codes" has no separator. It is plain text.
    if !is_separator(last_before_value) {
        return None;
    }
    let value_end = scan_while(chars, value_start, |c| !is_value_delimiter(c));
    (value_end > value_start).then_some((value_start, value_end))
}

fn mask_marked_values(chars: &[char]) -> String {
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match marked_value_span(chars, i) {
            Some((start, end)) => {
                out.extend(&chars[i..start]);
                out.push_str(MASK);
                i = end;
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
