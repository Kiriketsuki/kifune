//! The repo guard: parse a repo reference and check its owner.
//!
//! The guard runs before any boat or network call. The owner and the name
//! later go into a remote shell string, so `parse` accepts only a small safe
//! character set. That check blocks command injection at the source.
//!
//! `authorize` adds the explicit owners. An owner in `explicit_owners`
//! passes only when the call carries a reason that is not blank. The
//! caller runs `parse`, then `authorize`, before any network call.

use crate::config::Config;
use crate::error::{Error, Result};

/// The longest owner or name that the guard accepts. GitHub limits are
/// shorter, so a longer value is never a real repo.
const MAX_NAME_LEN: usize = 100;

/// URL prefixes that point at github.com. Each prefix leaves `owner/name`.
const GITHUB_PREFIXES: [&str; 3] = [
    "https://github.com/",
    "git@github.com:",
    "ssh://git@github.com/",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    /// Returns `owner/name`.
    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// Returns true when `s` is a safe owner or repo name.
///
/// The rule is `^[A-Za-z0-9_.-]+$`, at most 100 characters, not `.` or `..`,
/// and no leading `-`. A leading `-` could read as a flag to `git`.
pub fn is_valid_name(s: &str) -> bool {
    let safe_chars = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    !s.is_empty()
        && s.len() <= MAX_NAME_LEN
        && safe_chars
        && s != "."
        && s != ".."
        && !s.starts_with('-')
}

/// Accepts `owner/name`, `https://github.com/owner/name`,
/// `git@github.com:owner/name.git` and `ssh://git@github.com/owner/name.git`.
/// A trailing `.git` and a trailing `/` are optional. Any other host fails.
pub fn parse(input: &str) -> Result<RepoRef> {
    let trimmed = input.trim();
    let path = strip_github_prefix(trimmed).ok_or_else(|| invalid(input, "unsupported host"))?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = split_owner_name(path).ok_or_else(|| invalid(input, "want owner/name"))?;
    for part in [owner, name] {
        if !is_valid_name(part) {
            return Err(invalid(input, &format!("bad name {part:?}")));
        }
    }
    Ok(RepoRef {
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

/// Refuses an owner that is not in `allowed`. The match ignores case,
/// because GitHub owner names ignore case.
pub fn check(r: &RepoRef, allowed: &[String]) -> Result<()> {
    if allowed.iter().any(|a| a.eq_ignore_ascii_case(&r.owner)) {
        return Ok(());
    }
    Err(Error::Guard(format!(
        "repo owner {:?} is not allowed. Allowed owners: {}",
        r.owner,
        allowed.join(", ")
    )))
}

/// How a repo passed the guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// The owner is in `allowed_owners`.
    Allowed,
    /// The owner is in `explicit_owners`, and the call carried `reason`.
    /// `github_user` is the account of the matching entry.
    Explicit { github_user: String, reason: String },
}

impl Access {
    /// Returns the config that `up` runs with. For an explicit owner, the
    /// token account is the one of the entry, and `gh_signin` is off
    /// whatever the config says, so agents on the sandbox cannot push as
    /// that account. An allowed owner keeps the config as it is.
    pub fn effective(&self, cfg: &Config) -> Config {
        match self {
            Access::Allowed => cfg.clone(),
            Access::Explicit { github_user, .. } => Config {
                github_user: github_user.clone(),
                gh_signin: false,
                ..cfg.clone()
            },
        }
    }

    /// The reason of an explicit owner, else `None`.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Access::Allowed => None,
            Access::Explicit { reason, .. } => Some(reason),
        }
    }
}

/// Returns the refusal for an explicit owner with no reason or a blank one.
pub fn explicit_refusal(owner: &str) -> String {
    format!(
        "repo owner {owner:?} needs an explicit request. Pass the user's own words from this request with kifune up --explicit \"<request>\" or boat_up explicit_reason"
    )
}

/// The fewest characters that a cleaned explicit reason must hold.
pub const MIN_REASON_CHARS: usize = 8;

/// Returns the refusal for an explicit reason that is too short after
/// `clean_reason`, or that holds no letter or digit.
pub fn weak_reason_refusal(owner: &str) -> String {
    format!(
        "the explicit reason for repo owner {owner:?} must quote the user's request: at least {MIN_REASON_CHARS} visible characters, with a letter or a digit"
    )
}

/// Removes ANSI escape sequences, control characters, format (Cf)
/// characters and blank fillers, then trims white space. A reason of only
/// invisible characters becomes empty, so it cannot pass the guard. The
/// log then also holds no escape that could change a terminal.
pub fn clean_reason(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            skip_escape(&mut chars);
        } else if !is_invisible(c) {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// The most characters that `skip_escape` reads for one OSC sequence. A
/// real title or link sequence is far shorter.
const MAX_OSC_CHARS: usize = 512;

/// Skips the rest of an escape sequence after ESC: a CSI sequence up to
/// its final byte, an OSC sequence up to BEL or ESC, or one more printable
/// character. A sequence that does not end well is not skipped, and the
/// text after the ESC stays. A CSI ends badly at a character outside its
/// byte ranges. An OSC ends badly at a line feed or after `MAX_OSC_CHARS`.
/// So an unterminated sequence cannot hide the rest of the output.
pub(crate) fn skip_escape(chars: &mut std::str::Chars<'_>) {
    let mut probe = chars.clone();
    let done = match probe.next() {
        Some('[') => skip_csi(&mut probe),
        Some(']') => skip_osc(&mut probe),
        Some(c) => !c.is_control() && !c.is_whitespace(),
        None => false,
    };
    if done {
        *chars = probe;
    }
}

/// Reads CSI parameter and intermediate bytes up to the final byte.
fn skip_csi(chars: &mut std::str::Chars<'_>) -> bool {
    for c in chars.by_ref() {
        if ('\u{40}'..='\u{7e}').contains(&c) {
            return true;
        }
        if !('\u{20}'..='\u{3f}').contains(&c) {
            return false;
        }
    }
    false
}

/// Reads an OSC body up to BEL or ESC. A string terminator `ESC \` loses
/// its backslash too.
fn skip_osc(chars: &mut std::str::Chars<'_>) -> bool {
    for _ in 0..MAX_OSC_CHARS {
        match chars.next() {
            Some('\u{7}') => return true,
            Some('\u{1b}') => {
                let mut after = chars.clone();
                if after.next() == Some('\\') {
                    *chars = after;
                }
                return true;
            }
            Some('\n') | None => return false,
            Some(_) => {}
        }
    }
    false
}

/// True for a control character, a Unicode format (Cf) character, a line
/// or paragraph separator (Zl, Zp), a variation selector, or a character
/// that renders as blank space but counts as a letter or symbol.
pub fn is_invisible(c: char) -> bool {
    const CF: &[(u32, u32)] = &[
        (0x00AD, 0x00AD),
        (0x0600, 0x0605),
        (0x061C, 0x061C),
        (0x06DD, 0x06DD),
        (0x070F, 0x070F),
        (0x0890, 0x0891),
        (0x08E2, 0x08E2),
        (0x180E, 0x180E),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x2064),
        (0x2066, 0x206F),
        (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0001, 0xE0001),
        (0xE0020, 0xE007F),
    ];
    // Blank fillers: the combining grapheme joiner, the Hangul fillers, the
    // Khmer inherent vowels and the blank Braille pattern.
    const BLANK: &[u32] = &[
        0x034F, 0x115F, 0x1160, 0x17B4, 0x17B5, 0x2800, 0x3164, 0xFFA0,
    ];
    // The line separator, the paragraph separator, and the two blocks of
    // variation selectors. A selector changes the look of the character
    // before it and shows nothing by itself.
    const OTHER: &[(u32, u32)] = &[(0x2028, 0x2029), (0xFE00, 0xFE0F), (0xE0100, 0xE01EF)];
    let n = u32::from(c);
    let in_ranges = |ranges: &[(u32, u32)]| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&n));
    c.is_control() || in_ranges(CF) || in_ranges(OTHER) || BLANK.contains(&n)
}

/// Checks the owner against both owner lists. An allowed owner passes and
/// ignores `reason`. An explicit owner passes only with a reason that,
/// after `clean_reason`, holds at least `MIN_REASON_CHARS` characters and
/// a letter or a digit. The access keeps the cleaned reason. Any other
/// owner gets the `check` refusal. The match ignores case. This function
/// makes no network call.
pub fn authorize(r: &RepoRef, cfg: &Config, reason: Option<&str>) -> Result<Access> {
    if check(r, &cfg.allowed_owners).is_ok() {
        return Ok(Access::Allowed);
    }
    let Some(entry) = cfg
        .explicit_owners
        .iter()
        .find(|e| e.owner.eq_ignore_ascii_case(&r.owner))
    else {
        return check(r, &cfg.allowed_owners).map(|()| Access::Allowed);
    };
    let cleaned = reason.map(clean_reason).unwrap_or_default();
    if cleaned.is_empty() {
        return Err(Error::Guard(explicit_refusal(&r.owner)));
    }
    let strong =
        cleaned.chars().count() >= MIN_REASON_CHARS && cleaned.chars().any(char::is_alphanumeric);
    if !strong {
        return Err(Error::Guard(weak_reason_refusal(&r.owner)));
    }
    Ok(Access::Explicit {
        github_user: entry.github_user.clone(),
        reason: cleaned,
    })
}

/// Returns the `owner/name` part of `s`, or `None` for a foreign host.
/// A bare reference has no scheme, no `@` and no `:`.
fn strip_github_prefix(s: &str) -> Option<&str> {
    let lower = s.to_ascii_lowercase();
    if let Some(prefix) = GITHUB_PREFIXES.iter().find(|p| lower.starts_with(*p)) {
        return Some(&s[prefix.len()..]);
    }
    let has_scheme_or_host = s.contains("://") || s.contains('@') || s.contains(':');
    (!has_scheme_or_host).then_some(s)
}

/// Splits `owner/name`. More or fewer than two segments is an error, so
/// `gitlab.com/owner/name` and `owner/name/tree/main` both fail.
fn split_owner_name(path: &str) -> Option<(&str, &str)> {
    let mut parts = path.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(name), None) => Some((owner, name)),
        _ => None,
    }
}

/// Builds the refusal for a malformed reference. `{:?}` escapes control
/// characters, so a newline in the input cannot forge a line on stderr.
fn invalid(input: &str, why: &str) -> Error {
    Error::Guard(format!("invalid repo reference {input:?}: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_name_rule() {
        assert!(is_valid_name("kifune"));
        assert!(is_valid_name("a.b_c-d"));
        assert!(!is_valid_name(""));
        assert!(!is_valid_name("."));
        assert!(!is_valid_name(".."));
        assert!(!is_valid_name("-x"));
        assert!(!is_valid_name("a b"));
        assert!(!is_valid_name(&"a".repeat(101)));
        assert!(is_valid_name(&"a".repeat(100)));
    }

    #[test]
    fn slug_joins_owner_and_name() {
        let r = parse("octo-user/sample-repo").unwrap();
        assert_eq!(r.slug(), "octo-user/sample-repo");
    }
}
