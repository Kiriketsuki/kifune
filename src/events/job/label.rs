//! The short label of a job: up to three leading words of the command.
//!
//! A label is an allow list, not a mask. kifune never stores the job text.
//! It keeps a word only when the word has a safe shape, and it stops at the
//! first word that does not, at the first flag and at the first separator.
//! A secret in a flag value, a URL, an env value or a quoted string can
//! then never reach the label.

use crate::error::redact;

/// The most words that a label keeps.
const MAX_LABEL_WORDS: usize = 3;

/// The longest word that a label keeps, in characters.
const MAX_WORD_CHARS: usize = 40;

/// A word this long or longer with both letters and digits reads as a
/// token, so the label stops before it.
const TOKEN_LEN: usize = 20;

/// Commands that run the command after them. The label skips them.
const WRAPPERS: [&str; 8] = [
    "sudo", "time", "env", "nice", "nohup", "exec", "heavy.sh", "flock",
];

/// Wrapper flags that take a value as the next word, such as `nice -n 10`
/// or `flock -w 3000`.
const WRAPPER_VALUE_FLAGS: [&str; 6] = ["-u", "-g", "-n", "-w", "-E", "-C"];

/// The label stops before a word that holds one of these words, because
/// the word after it can be a secret.
const SECRET_HINTS: [&str; 10] = [
    "bearer", "basic", "token", "pass", "secret", "auth", "key", "cred", "cookie", "login",
];

/// Returns up to three leading command words of `raw`, or `None` when the
/// first command word fails the allow list.
pub fn label(raw: &str) -> Option<String> {
    let words: Vec<&str> = raw.split_whitespace().collect();
    let start = command_start(&words);
    let kept: Vec<&str> = words[start..]
        .iter()
        .copied()
        .take_while(|w| is_safe_word(w))
        .take(MAX_LABEL_WORDS)
        .collect();
    (!kept.is_empty()).then(|| kept.join(" "))
}

/// Returns the index of the first command word: after each env assignment,
/// each wrapper, and the flags and values of a wrapper. `flock` also takes
/// a lock file before its command.
fn command_start(words: &[&str]) -> usize {
    let mut i = 0;
    let mut in_wrapper = false;
    let mut lock_path = false;
    while let Some(w) = words.get(i) {
        let base = w.rsplit('/').next().unwrap_or_default();
        if is_env_assignment(w) {
            i += 1;
        } else if WRAPPERS.contains(&base) {
            in_wrapper = true;
            lock_path = base == "flock";
            i += 1;
        } else if in_wrapper && w.starts_with('-') {
            i += if WRAPPER_VALUE_FLAGS.contains(w) {
                2
            } else {
                1
            };
        } else if lock_path {
            lock_path = false;
            i += 1;
        } else {
            break;
        }
    }
    i.min(words.len())
}

/// True for `NAME=...`, where `NAME` is an env variable name.
fn is_env_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// True when `word` may go into a label. The word matches
/// `^[A-Za-z0-9][A-Za-z0-9._:/+-]{0,39}$`, holds no `://`, does not read
/// as a token, holds no secret hint, and `redact` leaves it alone. The
/// character set already leaves out `=`, `@`, quotes and separators.
fn is_safe_word(word: &str) -> bool {
    let mut chars = word.chars();
    let shape = chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '+' | '-'))
        && word.chars().count() <= MAX_WORD_CHARS;
    let lower = word.to_ascii_lowercase();
    shape
        && !word.contains("://")
        && !is_token_like(word)
        && !SECRET_HINTS.iter().any(|h| lower.contains(h))
        && redact(word) == word
}

/// True for a long word with both letters and digits, such as a token.
fn is_token_like(word: &str) -> bool {
    word.chars().count() >= TOKEN_LEN
        && word.chars().any(|c| c.is_ascii_digit())
        && word.chars().any(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(s: &str) -> String {
        label(s).unwrap_or_default()
    }

    #[test]
    fn owner_examples() {
        assert_eq!(l("cargo test --workspace"), "cargo test");
        assert_eq!(l("npm run build"), "npm run build");
        assert_eq!(l("mysql -phunter2 db"), "mysql");
        assert_eq!(l("PASSWORD=x make"), "make");
    }

    #[test]
    fn wrappers_are_skipped() {
        assert_eq!(l("sudo mysql -phunter2"), "mysql");
        assert_eq!(l("time cargo test"), "cargo test");
        assert_eq!(l("env -i FOO=1 cargo build"), "cargo build");
        assert_eq!(l("nice -n 10 pytest -n 2"), "pytest");
        assert_eq!(
            l("HEAVY_MAX_LOAD=20 /home/u/.local/share/agent-governor/heavy.sh go test -p 2 ./..."),
            "go test"
        );
        assert_eq!(
            l("flock -w 3000 /tmp/browser.lock.3 heavy.sh npx playwright test"),
            "npx playwright test"
        );
    }

    #[test]
    fn blank_or_unsafe_first_word_gives_none() {
        assert_eq!(label(""), None);
        assert_eq!(label("   "), None);
        assert_eq!(label("-x run"), None);
        assert_eq!(label("\"quoted\" run"), None);
        assert_eq!(label("FOO=bar"), None);
    }

    /// Every leak input from both reviews of PR 32. `hunter2`, `abc123`,
    /// `admin`, `root`, `me` and the tokens must never reach a label.
    const LEAKS: [&str; 24] = [
        "psql postgres://app:hunter2@db.example.test/app?sslmode=require",
        "tool login dXNlcjpodW50ZXIyaHVudGVyMmh1bnRlcjI=",
        "tool dXNlcjpodW50ZXIyaHVudGVyMmh1bnRlcjI",
        "bash -c \"tool --token abc123 && make\"&& echo",
        "bash -c \"curl -u admin:hunter2 https://x\";",
        "bash -c \"curl -u admin:hunter2 https://x",
        "sshpass -p hunter2 ssh host",
        "docker login -u me -p hunter2",
        "mysql -uroot -phunter2 db",
        "tool --pass hunter2",
        "aws configure set aws_secret_access_key wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "curl -d '{\"password\":\"hunter2\"}' https://x",
        "curl https://x/api?password=hunter2",
        "curl -u'admin:hunter2' https://x",
        "sudo mysql -phunter2 db",
        "time mysql -phunter2 db",
        "kubectl exec pod -- mysql -phunter2 db",
        "ssh host mysql -phunter2",
        "curl -d \"{\\\"password\\\":\\\"hunter2\\\"}\" https://x",
        "redis-cli -a hunter2 ping",
        "echo Bearer abc123",
        "vault write token hunter2",
        "API_TOKEN=hunter2 cargo test --token abc123",
        "git clone https://admin:hunter2@github.com/o/r",
    ];

    #[test]
    fn no_leak_input_puts_a_secret_in_the_label() {
        let gh = format!("echo ghp_{}", "a".repeat(36));
        let jwt = "call eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJlMTIz";
        for input in LEAKS.iter().copied().chain([gh.as_str(), jwt]) {
            let got = l(input);
            for secret in [
                "hunter2", "abc123", "admin", "root", "ghp_", "eyJ", "dXNl", "wJal",
            ] {
                assert!(!got.contains(secret), "{input:?} gave {got:?}");
            }
            assert!(!got.contains(' ') || got.split(' ').count() <= MAX_LABEL_WORDS);
        }
    }

    #[test]
    fn leak_inputs_keep_a_useful_label() {
        assert_eq!(l(LEAKS[0]), "psql");
        assert_eq!(l(LEAKS[7]), "docker");
        assert_eq!(l(LEAKS[16]), "kubectl exec pod");
        assert_eq!(l(LEAKS[19]), "redis-cli");
        assert_eq!(l(LEAKS[22]), "cargo test");
    }

    #[test]
    fn long_words_and_tokens_stop_the_label() {
        assert_eq!(l(&format!("run {}", "a".repeat(41))), "run");
        assert_eq!(l("run 0123456789abcdef0123"), "run");
        assert_eq!(l("cargo test some_test_name"), "cargo test some_test_name");
    }
}
