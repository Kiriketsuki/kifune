//! The version skew policy: the T3 Code versions that kifune supports.
//!
//! T6 captured the CLI output of T3 v0.1.13 (stable) and
//! v0.1.14-nightly.20261201.5530 on a boat sandbox (fixtures in
//! `tests/fixtures/t3/<version>/`). Every help text that kifune depends on
//! was identical. The parsers read both outputs of `--version`, the pairing
//! JSON, the `project add` line and the empty lists. The `Linked ...` line
//! and non-empty lists come from 0.1.13 only. So the range covers the rest
//! of the 0.1 line, nightlies included.

use std::cmp::Ordering;
use std::fmt;

use crate::error::{Error, Result};

/// A `major.minor.patch` triple.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Core {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl fmt::Display for Core {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// A parsed T3 version, such as `0.1.13` or `0.1.14-nightly.20261201.5530`.
/// The parser drops a `+build` suffix, because it does not change the order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub core: Core,
    /// The text after the first `-`, such as `nightly.20261201.5530`.
    pub pre: Option<String>,
}

impl Version {
    pub fn environments_always_enabled(&self) -> bool {
        let cutoff = Core {
            major: 0,
            minor: 1,
            patch: 16,
        };
        match self.core.cmp(&cutoff) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => self.pre.as_deref().is_none_or(|pre| {
                pre.strip_prefix("nightly.")
                    .and_then(|suffix| suffix.split_once('.'))
                    .and_then(|(date, build)| {
                        Some((date.parse::<u64>().ok()?, build.parse::<u64>().ok()?))
                    })
                    .is_some_and(|build| build >= (20261210, 6030))
            }),
        }
    }
}

/// A supported range: `min` inclusive, `max` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionRange {
    pub min: Core,
    pub max: Core,
    /// True when a prerelease (a nightly) of an in-range version passes.
    pub prereleases: bool,
}

/// The T3 Code versions that kifune supports. The README and the spec
/// repeat this range, so change all three together.
pub const SUPPORTED: VersionRange = VersionRange {
    min: Core {
        major: 0,
        minor: 1,
        patch: 13,
    },
    max: Core {
        major: 0,
        minor: 2,
        patch: 0,
    },
    prereleases: true,
};

impl fmt::Display for VersionRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, ">={}, <{}", self.min, self.max)
    }
}

impl VersionRange {
    /// Compares the core triple only at the top, so `0.2.0-nightly.1` fails
    /// `<0.2.0`. Plain semver order puts that prerelease below 0.2.0, but it
    /// belongs to the next line. A prerelease of `min` itself fails, because
    /// it comes before the stable build that kifune tested.
    pub fn contains(&self, v: &Version) -> bool {
        if v.core >= self.max {
            return false;
        }
        match (&v.pre, v.core.cmp(&self.min)) {
            (_, Ordering::Less) => false,
            (None, _) => true,
            (Some(_), Ordering::Equal) => false,
            (Some(_), Ordering::Greater) => self.prereleases,
        }
    }
}

/// Parses `0.1.13`, `v0.1.13` or `0.1.14-nightly.20261201.5530`. The core
/// needs three numeric parts, and a prerelease needs at least one character
/// of `[0-9A-Za-z.-]`.
pub fn parse(text: &str) -> Option<Version> {
    let text = text.trim();
    let text = text.strip_prefix('v').unwrap_or(text);
    let without_build = text.split_once('+').map_or(text, |(v, _)| v);
    let (core_text, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };
    let pre_ok = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    };
    if pre.is_some_and(|p| !pre_ok(p)) {
        return None;
    }
    let parts: Vec<u64> = core_text
        .split('.')
        .map(parse_number)
        .collect::<Option<_>>()?;
    let [major, minor, patch] = parts.as_slice() else {
        return None;
    };
    Some(Version {
        core: Core {
            major: *major,
            minor: *minor,
            patch: *patch,
        },
        pre: pre.map(str::to_string),
    })
}

fn parse_number(part: &str) -> Option<u64> {
    let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| part.parse().ok()).flatten()
}

/// Returns an error that names the found version and `SUPPORTED`, unless
/// `SUPPORTED` holds `v`. `doctor` and the `up` step `t3-version` call it.
pub fn check(v: &str) -> Result<()> {
    check_in(&SUPPORTED, v)
}

/// The same check against any range, so tests can vary the range.
pub fn check_in(range: &VersionRange, v: &str) -> Result<()> {
    match parse(v) {
        Some(parsed) if range.contains(&parsed) => Ok(()),
        Some(_) => Err(Error::T3(format!(
            "T3 Code {v} is not supported. kifune supports T3 Code {range}. Update T3 Code or kifune."
        ))),
        None => Err(Error::T3(format!(
            "T3 Code reports version {v:?}, which kifune cannot read. kifune supports T3 Code {range}. Update T3 Code or kifune."
        ))),
    }
}
