//! The repo guard: parse a repo reference and check its owner.
//!
//! The guard runs before any boat or network call. The owner and the name
//! later go into a remote shell string, so `parse` accepts only a small safe
//! character set. That check blocks command injection at the source.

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
