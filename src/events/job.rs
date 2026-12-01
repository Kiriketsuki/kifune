//! The job that a sandbox ran, and how the run ended.
//!
//! An agent passes the job as free text, for example `cargo test
//! --workspace`. kifune sorts the text into a `JobKind` and stores a clean
//! copy. The clean copy masks every value that can hold a secret, then cuts
//! the text to `MAX_JOB_CHARS`. The mask runs before the cut, so a cut can
//! never split a token below the length that the mask needs to see it.

use serde::{Deserialize, Deserializer, Serialize};

use crate::error::redact;

/// The longest job text that an `up` line keeps, in characters.
pub const MAX_JOB_CHARS: usize = 200;

/// The text that replaces a masked value. `redact` uses the same text.
const MASK: &str = "***";

/// A word shorter than this never counts as an opaque token.
const MIN_OPAQUE_LEN: usize = 24;

/// A flag whose name holds one of these words takes a secret as its value.
const SECRET_FLAG_HINTS: [&str; 9] = [
    "token",
    "password",
    "passwd",
    "secret",
    "key",
    "auth",
    "cookie",
    "credential",
    "header",
];

/// Short flags that take a header or a `user:password` pair, as in curl.
const SECRET_SHORT_FLAGS: [&str; 2] = ["-H", "-u"];

/// Words after which the next word is a credential, as in an HTTP header.
const SCHEME_WORDS: [&str; 3] = ["bearer", "basic", "token"];

/// The kind of work that a sandbox ran.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Test,
    Build,
    Lint,
    Bench,
    /// A job that fits no other kind, or a kind that this kifune does not
    /// know.
    #[serde(other)]
    Other,
}

/// How the work on a sandbox ended, as the agent reports it at `down`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
    Cancel,
}

/// The words that `Outcome::from_word` accepts, for usage and tool errors.
pub const OUTCOME_WORDS: &str = "pass, fail or cancel";

impl Outcome {
    /// Reads `pass`, `fail` or `cancel`. Any other word gives `None`.
    pub fn from_word(word: &str) -> Option<Outcome> {
        match word.trim() {
            "pass" => Some(Outcome::Pass),
            "fail" => Some(Outcome::Fail),
            "cancel" => Some(Outcome::Cancel),
            _ => None,
        }
    }
}

/// The job fields of one `up` line. Only `Job::new` makes one, so no path
/// can store a job text that skipped the mask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub kind: JobKind,
    pub text: String,
}

impl Job {
    /// Sorts and cleans `raw`. A blank job gives `None`.
    pub fn new(raw: &str) -> Option<Job> {
        let text = clean(raw)?;
        Some(Job {
            kind: classify(raw),
            text,
        })
    }
}

/// Sorts a job text into a kind. The first match in the order bench, test,
/// lint, build wins, so `cargo bench` is a bench and `make test` is a test.
pub fn classify(raw: &str) -> JobKind {
    let lower = raw.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if has(&words, |w| {
        w.starts_with("bench") || matches!(w, "criterion" | "hyperfine")
    }) {
        JobKind::Bench
    } else if has(&words, |w| w.starts_with("test") || TEST_WORDS.contains(&w)) {
        JobKind::Test
    } else if has(&words, |w| w.contains("lint") || LINT_WORDS.contains(&w)) {
        JobKind::Lint
    } else if has(&words, |w| {
        w.starts_with("build") || BUILD_WORDS.contains(&w)
    }) {
        JobKind::Build
    } else {
        JobKind::Other
    }
}

fn has(words: &[&str], f: impl Fn(&str) -> bool) -> bool {
    words.iter().any(|w| f(w))
}

const TEST_WORDS: [&str; 9] = [
    "pytest", "vitest", "jest", "nextest", "mocha", "rspec", "ctest", "phpunit", "tox",
];
const LINT_WORDS: [&str; 10] = [
    "clippy",
    "ruff",
    "flake8",
    "mypy",
    "vet",
    "fmt",
    "rustfmt",
    "prettier",
    "shellcheck",
    "typecheck",
];
const BUILD_WORDS: [&str; 10] = [
    "make", "cmake", "ninja", "compile", "tsc", "bazel", "check", "msbuild", "webpack", "esbuild",
];

/// Masks each secret in `raw`, then cuts it to `MAX_JOB_CHARS`. Control
/// characters become spaces, and runs of space become one. A blank result
/// gives `None`.
pub fn clean(raw: &str) -> Option<String> {
    let flat: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let masked = redact(&mask_words(&flat));
    let cut: String = masked.chars().take(MAX_JOB_CHARS).collect();
    let cut = cut.trim_end().to_string();
    (!cut.is_empty()).then_some(cut)
}

/// Splits on whitespace outside quotes. A quoted part stays in its word
/// with its quotes, so `FOO="a b"` is one word. A backslash outside single
/// quotes keeps the next character in the word.
fn split_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, c) if c.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            (None, '"' | '\'') => {
                quote = Some(c);
                word.push(c);
            }
            (Some(q), c) if c == q => {
                quote = None;
                word.push(c);
            }
            (q, '\\') if q != Some('\'') => {
                word.push(c);
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            (_, c) => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Splits `text` into words, masks each word, and joins them with one
/// space.
fn mask_words(text: &str) -> String {
    let words = split_words(text);
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    for (i, word) in words.iter().enumerate() {
        let prev = i.checked_sub(1).map(|p| words[p].as_str());
        out.push(mask_word(word, prev));
    }
    out.join(" ")
}

/// Masks one word. `prev` is the word before it. A quoted word that holds
/// whitespace, such as the script of `bash -c "..."`, gets the same word
/// pass on its inside.
fn mask_word(word: &str, prev: Option<&str>) -> String {
    if prev.is_some_and(takes_secret) {
        return MASK.to_string();
    }
    if let Some((q, inner)) = quoted_inside(word)
        && inner.contains(char::is_whitespace)
    {
        return format!("{q}{}{q}", mask_words(inner));
    }
    if let Some(flag) = attached_secret_flag(word) {
        return format!("{flag}{MASK}");
    }
    if let Some((key, _)) = word.split_once('=')
        && !key.is_empty()
    {
        return format!("{key}={MASK}");
    }
    if let Some(masked) = mask_url_user(word) {
        return masked;
    }
    if is_opaque(word) {
        return MASK.to_string();
    }
    word.to_string()
}

/// Returns the quote and the inside of a word that one pair of quotes
/// wraps.
fn quoted_inside(word: &str) -> Option<(char, &str)> {
    let q = word.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = word.strip_prefix(q)?.strip_suffix(q)?;
    Some((q, inner))
}

/// Returns the flag of a short secret flag with its value attached, such
/// as `-uuser:pw`. `-p` stays out, because cargo uses `-p<crate>`.
fn attached_secret_flag(word: &str) -> Option<&'static str> {
    SECRET_SHORT_FLAGS
        .iter()
        .copied()
        .find(|f| word.len() > f.len() && word.starts_with(f))
}

/// True when the word after `prev` holds a secret: the value of a secret
/// flag, a header, a `user:password` pair or an auth scheme word.
fn takes_secret(prev: &str) -> bool {
    let bare = prev.trim_matches(|c| c == '"' || c == '\'');
    if SECRET_SHORT_FLAGS.contains(&bare) {
        return true;
    }
    let lower = bare.to_lowercase();
    if SCHEME_WORDS.contains(&lower.as_str()) || lower.ends_with("authorization:") {
        return true;
    }
    lower.starts_with('-') && SECRET_FLAG_HINTS.iter().any(|h| lower.contains(h))
}

/// Masks the user part of `scheme://user:password@host`.
fn mask_url_user(word: &str) -> Option<String> {
    let (scheme, rest) = word.split_once("://")?;
    let (user, host) = rest.split_once('@')?;
    if user.is_empty() || user.contains('/') {
        return None;
    }
    Some(format!("{scheme}://{MASK}@{host}"))
}

/// True for a long word of token characters with both letters and digits,
/// such as a hex or base64 token or a JWT. A path holds `/` and stays
/// readable.
fn is_opaque(word: &str) -> bool {
    let bare = word.trim_matches(|c| c == '"' || c == '\'');
    bare.chars().count() >= MIN_OPAQUE_LEN
        && bare
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '=' | '.'))
        && bare.chars().any(|c| c.is_ascii_digit())
        && bare.chars().any(|c| c.is_ascii_alphabetic())
}

/// Reads an optional field and gives `None` for a value of the wrong type
/// or an unknown word. A line from a newer kifune then still reads, so its
/// cost still counts.
pub fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> String {
        clean(s).unwrap_or_default()
    }

    #[test]
    fn kinds() {
        assert_eq!(classify("cargo test --workspace"), JobKind::Test);
        assert_eq!(classify("pytest -n 2 tests/"), JobKind::Test);
        assert_eq!(classify("npx vitest run"), JobKind::Test);
        assert_eq!(classify("go test -p 2 ./..."), JobKind::Test);
        assert_eq!(classify("cargo bench"), JobKind::Bench);
        assert_eq!(
            classify("cargo clippy --all-targets -- -D warnings"),
            JobKind::Lint
        );
        assert_eq!(classify("golangci-lint run"), JobKind::Lint);
        assert_eq!(classify("npm run build"), JobKind::Build);
        assert_eq!(classify("make -j4"), JobKind::Build);
        assert_eq!(classify("make test"), JobKind::Test);
        assert_eq!(classify("docker pull app:latest"), JobKind::Other);
        assert_eq!(classify(""), JobKind::Other);
    }

    #[test]
    fn plain_job_stays() {
        assert_eq!(c("cargo test --workspace"), "cargo test --workspace");
        assert_eq!(c("go test ./src/x/..."), "go test ./src/x/...");
    }

    #[test]
    fn blank_job_is_none() {
        assert_eq!(clean("  \n\t "), None);
        assert_eq!(Job::new(""), None);
    }

    #[test]
    fn env_values_are_masked() {
        assert_eq!(c("FOO=bar cargo test"), "FOO=*** cargo test");
        assert_eq!(c("FOO=\"a b\" cargo test"), "FOO=*** cargo test");
        assert_eq!(c("FOO='a b c' make"), "FOO=*** make");
        assert_eq!(c("run --password=hunter2"), "run --password=***");
    }

    #[test]
    fn secret_flag_values_are_masked() {
        assert_eq!(
            c("deploy --password hunter2 now"),
            "deploy --password *** now"
        );
        assert_eq!(c("tool --api-key abc now"), "tool --api-key *** now");
        assert_eq!(c("curl -u me:pw https://x"), "curl -u *** https://x");
        assert_eq!(
            c("curl -H \"Authorization: Bearer abc def\" https://x"),
            "curl -H *** https://x"
        );
        assert_eq!(c("echo Bearer abc"), "echo Bearer ***");
    }

    #[test]
    fn secrets_inside_a_quoted_script_are_masked() {
        assert_eq!(
            c("bash -c \"tool --token abc123 && cargo test\""),
            "bash -c \"tool --token *** && cargo test\""
        );
        assert_eq!(
            c("sh -c 'curl -H \"Authorization: Bearer abc\" https://x'"),
            "sh -c 'curl -H *** https://x'"
        );
        assert_eq!(c("sh -c 'FOO=bar make'"), "sh -c 'FOO=*** make'");
    }

    #[test]
    fn attached_and_jwt_values_are_masked() {
        assert_eq!(c("curl -uuser:pw https://x"), "curl -u*** https://x");
        assert_eq!(c("curl -HX-Key:abc https://x"), "curl -H*** https://x");
        assert_eq!(c("cargo test -pkifune"), "cargo test -pkifune");
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJlMTIz";
        assert_eq!(c(&format!("call {jwt}")), "call ***");
    }

    #[test]
    fn url_user_is_masked() {
        assert_eq!(
            c("git clone https://user:pw@github.com/o/r"),
            "git clone https://***@github.com/o/r"
        );
    }

    #[test]
    fn known_and_opaque_tokens_are_masked() {
        let gh = format!("ghp_{}", "a".repeat(36));
        assert!(!c(&format!("echo {gh}")).contains("ghp_a"));
        let hex = "0123456789abcdef0123456789abcdef";
        assert_eq!(c(&format!("use {hex}")), "use ***");
        assert_eq!(
            c("cargo test --all-targets --no-fail-fast"),
            "cargo test --all-targets --no-fail-fast"
        );
    }

    #[test]
    fn token_across_the_cut_is_masked_first() {
        let pad = "x ".repeat((MAX_JOB_CHARS - 10) / 2);
        let gh = format!("ghp_{}", "b".repeat(36));
        let out = c(&format!("{pad}{gh}"));
        assert!(out.chars().count() <= MAX_JOB_CHARS);
        assert!(!out.contains("ghp_b"), "{out}");
        assert!(!out.contains("bbbb"), "{out}");
    }

    #[test]
    fn cut_counts_chars_not_bytes() {
        let out = c(&"é".repeat(MAX_JOB_CHARS + 50));
        assert_eq!(out.chars().count(), MAX_JOB_CHARS);
    }

    #[test]
    fn control_chars_become_spaces() {
        assert_eq!(c("cargo test\n--x\u{1b}[31m"), "cargo test --x [31m");
    }

    #[test]
    fn outcome_words() {
        assert_eq!(Outcome::from_word("pass"), Some(Outcome::Pass));
        assert_eq!(Outcome::from_word("fail"), Some(Outcome::Fail));
        assert_eq!(Outcome::from_word("cancel"), Some(Outcome::Cancel));
        assert_eq!(Outcome::from_word("ok"), None);
    }
}
