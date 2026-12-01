//! The word pass that masks secrets in a job text.
//!
//! The pass splits the text into shell words and masks each word that can
//! hold a secret. It knows the command word of each part of the line, so
//! `-p` masks a password for `mysql` and keeps a crate name for `cargo`.
//! It errs toward a mask: a lost word in the stats log costs little, and a
//! leaked secret costs a lot.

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

/// Flag names, without dashes, that take a secret but are too short to
/// match as a part of a longer name.
const SECRET_FLAG_NAMES: [&str; 2] = ["pass", "pw"];

/// A plain word that holds one of these words names a secret. The word
/// after it, and the value of a JSON key with it, is the secret.
const SECRET_KEY_HINTS: [&str; 5] = ["secret", "password", "passwd", "token", "key"];

/// Words after which the next word is a credential, as in an HTTP header.
const SCHEME_WORDS: [&str; 3] = ["bearer", "basic", "token"];

/// Commands whose `-p` flag takes a password. Other commands, such as
/// cargo, use `-p` for other values.
const PASSWORD_P_COMMANDS: [&str; 6] = ["sshpass", "docker", "podman", "mysql", "mariadb", "psql"];

/// Words that end one command and start the next.
const SEPARATORS: [&str; 5] = ["&&", "||", ";", "|", "&"];

/// Words that run the command after them.
const WRAPPERS: [&str; 3] = ["sudo", "env", "exec"];

/// Masks each secret in `text` and joins the words with one space.
pub fn mask_words(text: &str) -> String {
    let text = mask_json_values(text);
    let words = split_words(&text);
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut cmd: Option<String> = None;
    for (i, word) in words.iter().enumerate() {
        let prev = i.checked_sub(1).map(|p| words[p].as_str());
        out.push(mask_word(word, prev, cmd.as_deref()));
        cmd = next_command(cmd, word);
    }
    out.join(" ")
}

/// Returns the command word after `word`. A separator clears it. The first
/// word that is not an env assignment or a wrapper sets it.
fn next_command(cmd: Option<String>, word: &str) -> Option<String> {
    if SEPARATORS.contains(&word) || word.ends_with(';') {
        return None;
    }
    if cmd.is_some() || env_key(word).is_some() || WRAPPERS.contains(&word) {
        return cmd;
    }
    let base = word.rsplit('/').next().unwrap_or(word);
    Some(base.to_lowercase())
}

/// Splits on whitespace outside quotes. A quoted part stays in its word
/// with its quotes, so `FOO="a b"` is one word. An unclosed quote runs to
/// the end of the text. A backslash outside single quotes keeps the next
/// character in the word.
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

/// Masks one word. `prev` is the word before it, and `cmd` is the command
/// word of its part of the line.
fn mask_word(word: &str, prev: Option<&str>, cmd: Option<&str>) -> String {
    if prev.is_some_and(|p| takes_secret(p, cmd)) || is_opaque(word) {
        return MASK.to_string();
    }
    if let Some(key) = env_key(word) {
        return format!("{key}={MASK}");
    }
    if word.contains(['"', '\'']) {
        return mask_quoted_spans(word);
    }
    if let Some(flag) = attached_secret_flag(word, cmd) {
        return format!("{flag}{MASK}");
    }
    if let Some(masked) = mask_url_user(word) {
        return masked;
    }
    word.to_string()
}

/// Returns the key of a `KEY=value` word when the key is an env name or a
/// flag name, such as `FOO` or `--password`. Any other word with `=`, such
/// as a URL query or a base64 pad, gives `None`.
fn env_key(word: &str) -> Option<&str> {
    let (key, _) = word.split_once('=')?;
    let name = key.trim_start_matches('-');
    let mut chars = name.chars();
    let first = chars.next()?;
    let ok = (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    ok.then_some(key)
}

/// Runs the word pass on the inside of each quoted span in `word`, and
/// keeps the quotes and the text between the spans. An unclosed quote runs
/// to the end of the word.
fn mask_quoted_spans(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while let Some(start) = rest.find(['"', '\'']) {
        let q = rest[start..].chars().next().unwrap_or('"');
        out.push_str(&mask_bare(&rest[..start]));
        out.push(q);
        let inner_from = start + q.len_utf8();
        let (inner, after, closed) = match rest[inner_from..].find(q) {
            Some(end) => (
                &rest[inner_from..inner_from + end],
                &rest[inner_from + end + q.len_utf8()..],
                true,
            ),
            None => (&rest[inner_from..], "", false),
        };
        out.push_str(&mask_words(inner));
        if closed {
            out.push(q);
        }
        rest = after;
    }
    out.push_str(&mask_bare(rest));
    out
}

/// Masks a part of a word outside quotes, such as `&&` after a quoted
/// script. A part that looks like a token or a URL with a user is masked.
fn mask_bare(part: &str) -> String {
    if is_opaque(part) {
        return MASK.to_string();
    }
    mask_url_user(part).unwrap_or_else(|| part.to_string())
}

/// Returns the flag of a short secret flag with its value attached, such
/// as `-uuser:pw`, or `-ppw` for a command in `PASSWORD_P_COMMANDS`.
fn attached_secret_flag(word: &str, cmd: Option<&str>) -> Option<&'static str> {
    ["-H", "-u", "-p"]
        .into_iter()
        .filter(|f| is_secret_short_flag(f, cmd))
        .find(|f| word.len() > f.len() && word.starts_with(f))
}

/// True when the short flag `flag` takes a secret for `cmd`. `-u` sets
/// the upstream for git, and `-p` names a crate for cargo.
fn is_secret_short_flag(flag: &str, cmd: Option<&str>) -> bool {
    match flag {
        "-H" => true,
        "-u" => cmd != Some("git"),
        "-p" => cmd.is_some_and(|c| PASSWORD_P_COMMANDS.contains(&c)),
        _ => false,
    }
}

/// True when the word after `prev` holds a secret: the value of a secret
/// flag, a header, a `user:password` pair, an auth scheme word, or a
/// secret key name.
fn takes_secret(prev: &str, cmd: Option<&str>) -> bool {
    let bare = prev.trim_matches(|c| c == '"' || c == '\'');
    if is_secret_short_flag(bare, cmd) {
        return true;
    }
    let lower = bare.to_lowercase();
    if SCHEME_WORDS.contains(&lower.as_str()) || lower.ends_with("authorization:") {
        return true;
    }
    if let Some(name) = lower.strip_prefix('-') {
        let name = name.trim_start_matches('-');
        return SECRET_FLAG_NAMES.contains(&name)
            || SECRET_FLAG_HINTS.iter().any(|h| name.contains(h));
    }
    is_key_name(&lower) && SECRET_KEY_HINTS.iter().any(|h| lower.contains(h))
}

/// True for a plain key name such as `aws_secret_access_key` or `token:`.
/// A word with other characters, such as JSON, is not a key name.
fn is_key_name(word: &str) -> bool {
    let name = word.strip_suffix(':').unwrap_or(word);
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Masks the user part of `scheme://user:password@host/path`.
fn mask_url_user(word: &str) -> Option<String> {
    let (scheme, rest) = word.split_once("://")?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (user, host) = rest[..authority_end].rsplit_once('@')?;
    if user.is_empty() {
        return None;
    }
    Some(format!(
        "{scheme}://{MASK}@{host}{}",
        &rest[authority_end..]
    ))
}

/// True for a long word of token characters with both letters and digits,
/// such as a hex or base64 token or a JWT. A word with `/` counts only
/// when it reads like base64: upper and lower case, digits, and no `.`. A
/// path such as `src/x/y.rs` stays readable.
fn is_opaque(word: &str) -> bool {
    let bare = word.trim_matches(|c| c == '"' || c == '\'');
    let has = |f: fn(&char) -> bool| bare.chars().any(|c| f(&c));
    let token_chars = bare
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '=' | '.' | '/'));
    let base64_slash = !bare.contains('/')
        || (has(char::is_ascii_uppercase)
            && has(char::is_ascii_lowercase)
            && !bare.contains('.')
            && !bare.starts_with('/'));
    bare.chars().count() >= MIN_OPAQUE_LEN
        && token_chars
        && base64_slash
        && has(char::is_ascii_digit)
        && has(char::is_ascii_alphabetic)
}

/// Masks the string value of each JSON key that names a secret, such as
/// `"password": "x"`. It scans for a quoted key, a colon and a quoted
/// value, so it works inside a quoted word.
fn mask_json_values(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, key, after_key)) = next_json_key(rest) {
        out.push_str(before);
        let lower = key.to_lowercase();
        let secret = SECRET_KEY_HINTS.iter().any(|h| lower.contains(h));
        match json_string_value(after_key) {
            Some((gap, value_len)) if secret => {
                out.push_str(&after_key[..gap]);
                out.push_str(MASK);
                rest = &after_key[gap + value_len..];
            }
            _ => rest = after_key,
        }
    }
    out.push_str(rest);
    out
}

/// Finds the next `"key"` followed by `:`. Returns the text before the
/// key's closing quote and its colon, the key, and the text from the colon
/// on.
fn next_json_key(text: &str) -> Option<(&str, &str, &str)> {
    let mut from = 0;
    while let Some(open) = text[from..].find('"').map(|i| from + i) {
        let close = open + 1 + text[open + 1..].find('"')?;
        let after = &text[close + 1..];
        if after.trim_start().starts_with(':') {
            return Some((&text[..=close], &text[open + 1..close], after));
        }
        from = close + 1;
    }
    None
}

/// Reads `: "value"` at the start of `text`. Returns the length up to and
/// with the value's opening quote, and the length of the value.
fn json_string_value(text: &str) -> Option<(usize, usize)> {
    let colon = text.find(':')?;
    let after = &text[colon + 1..];
    let pad = after.len() - after.trim_start().len();
    let value = after.trim_start().strip_prefix('"')?;
    let len = value.find('"')?;
    Some((colon + 1 + pad + 1, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(s: &str) -> String {
        mask_words(s)
    }

    #[test]
    fn url_query_keeps_the_mask_on_the_user() {
        assert_eq!(
            m("psql postgres://app:hunter2@db.example.test/app?sslmode=require"),
            "psql postgres://***@db.example.test/app?sslmode=require"
        );
    }

    #[test]
    fn base64_with_a_pad_is_masked() {
        assert_eq!(
            m("tool login dXNlcjpodW50ZXIyaHVudGVyMmh1bnRlcjI="),
            "tool login ***"
        );
    }

    #[test]
    fn env_keys_need_an_env_or_flag_name() {
        assert_eq!(env_key("FOO=bar"), Some("FOO"));
        assert_eq!(env_key("--password=x"), Some("--password"));
        assert_eq!(env_key("a/b?x=1"), None);
        assert_eq!(env_key("=x"), None);
    }

    #[test]
    fn quoted_spans_glued_to_other_text_are_masked() {
        assert_eq!(
            m("bash -c \"tool --token abc123 && make\"&& echo"),
            "bash -c \"tool --token *** && make\"&& echo"
        );
        assert_eq!(
            m("bash -c \"curl -u admin:hunter2 https://x\";"),
            "bash -c \"curl -u *** https://x\";"
        );
    }

    #[test]
    fn an_unclosed_quote_runs_to_the_end() {
        assert_eq!(
            m("bash -c \"curl -u admin:hunter2 https://x"),
            "bash -c \"curl -u *** https://x"
        );
    }

    #[test]
    fn password_flags_by_command() {
        assert_eq!(m("sshpass -p hunter2 ssh host"), "sshpass -p *** ssh host");
        assert_eq!(
            m("docker login -u me -p hunter2"),
            "docker login -u *** -p ***"
        );
        assert_eq!(m("mysql -uroot -phunter2 db"), "mysql -u*** -p*** db");
        assert_eq!(m("tool --pass hunter2"), "tool --pass ***");
        assert_eq!(m("tool --pw hunter2"), "tool --pw ***");
        assert_eq!(
            m("cargo test -p kifune -pother"),
            "cargo test -p kifune -pother"
        );
        assert_eq!(
            m("FOO=1 sudo /usr/bin/mysql -phunter2"),
            "FOO=*** sudo /usr/bin/mysql -p***"
        );
        assert_eq!(
            m("cargo build && mysql -p hunter2"),
            "cargo build && mysql -p ***"
        );
    }

    #[test]
    fn git_upstream_flag_stays() {
        assert_eq!(m("git push -u origin main"), "git push -u origin main");
    }

    #[test]
    fn slash_tokens_and_key_names_are_masked() {
        assert_eq!(
            m("aws configure set aws_secret_access_key wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
            "aws configure set aws_secret_access_key ***"
        );
        assert!(is_opaque("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"));
        assert!(!is_opaque("./target/debug/deps/kifune-0a1b2c3d"));
        assert!(!is_opaque("src/events/job/mask12345678.rs"));
        assert_eq!(m("vault write token hunter2"), "vault write token ***");
    }

    #[test]
    fn json_secret_values_are_masked() {
        assert_eq!(
            m("curl -d '{\"password\":\"hunter2\",\"user\":\"me\"}' https://x"),
            "curl -d '{\"password\":\"***\",\"user\":\"me\"}' https://x"
        );
        assert_eq!(
            m("curl -d '{\"api_key\": \"abc\"}'"),
            "curl -d '{\"api_key\": \"***\"}'"
        );
    }
}
