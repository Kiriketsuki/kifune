//! The release side of `self-update`: read the latest GitHub release, pick
//! the asset for this platform, download it and check its SHA-256.

use std::time::Duration;

use ring::digest::{SHA256, digest};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::t3::version::{self, Version};

/// The environment variable that replaces the GitHub API repo URL. Tests
/// point it at a local server.
pub const ENV_UPDATE_BASE: &str = "KIFUNE_UPDATE_BASE";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(300);

/// Body limits: the release JSON, the checksum file and the archive.
const JSON_LIMIT: u64 = 4 * 1024 * 1024;
const SHA_LIMIT: u64 = 64 * 1024;
const ARCHIVE_LIMIT: u64 = 64 * 1024 * 1024;

const USER_AGENT: &str = concat!("kifune/", env!("CARGO_PKG_VERSION"));

/// The GitHub API URL of this repo, from the repository URL in Cargo.toml.
pub fn default_base() -> String {
    let repo = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    let path = repo.strip_prefix("https://github.com/").unwrap_or(repo);
    format!("https://api.github.com/repos/{path}")
}

/// The release asset for the OS and CPU of this binary. A Windows GNU
/// build takes the MSVC asset, because both run on the same Windows.
pub fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("kifune-x86_64-pc-windows-msvc.zip"),
        ("linux", "x86_64") => Some("kifune-x86_64-unknown-linux-gnu.tar.gz"),
        ("macos", "aarch64") => Some("kifune-aarch64-apple-darwin.tar.gz"),
        _ => None,
    }
}

/// The latest release: its version and its asset download URLs.
#[derive(Debug, Clone)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub assets: Vec<(String, String)>,
}

impl Release {
    pub fn url_of(&self, name: &str) -> Result<&str> {
        self.assets
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, u)| u.as_str())
            .ok_or_else(|| {
                Error::Config(format!(
                    "self-update: release {} has no asset {name}",
                    self.tag
                ))
            })
    }
}

/// Parses the `releases/latest` JSON.
pub fn parse_release(text: &str) -> Result<Release> {
    let v: Value = serde_json::from_str(text.trim())
        .map_err(|e| Error::Config(format!("self-update: the release JSON is invalid: {e}")))?;
    let tag = v
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Config("self-update: the release has no tag_name".into()))?
        .to_string();
    let version = version::parse(&tag).ok_or_else(|| {
        Error::Config(format!(
            "self-update: the release tag {tag:?} is not a version"
        ))
    })?;
    let assets = v
        .get("assets")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let name = x.get("name")?.as_str()?;
                    let url = x.get("browser_download_url")?.as_str()?;
                    Some((name.to_string(), url.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        tag,
        version,
        assets,
    })
}

/// True when `latest` is newer than `current`. A stable release is newer
/// than a prerelease of the same core. Equal or older is never newer, so
/// self-update never downgrades.
pub fn is_newer(latest: &Version, current: &Version) -> bool {
    match latest.core.cmp(&current.core) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => current.pre.is_some() && latest.pre.is_none(),
    }
}

/// Parses a `<asset>.sha256` file: `<hex> *<filename>`. The name, when
/// present, must be `asset`.
pub fn parse_sha256(text: &str, asset: &str) -> Result<String> {
    let mut parts = text.split_whitespace();
    let hex = parts.next().unwrap_or_default().to_ascii_lowercase();
    let valid = hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return Err(Error::Config(format!(
            "self-update: {asset}.sha256 holds no SHA-256"
        )));
    }
    if let Some(name) = parts.next().map(|n| n.trim_start_matches('*'))
        && name != asset
    {
        return Err(Error::Config(format!(
            "self-update: {asset}.sha256 names {name}, not {asset}"
        )));
    }
    Ok(hex)
}

/// The lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Fails unless `bytes` hash to `want`.
pub fn verify(bytes: &[u8], want: &str, asset: &str) -> Result<()> {
    let got = sha256_hex(bytes);
    if got != want {
        return Err(Error::Config(format!(
            "self-update: the SHA-256 of {asset} does not match. Expected {want}, got {got}. kifune changed nothing"
        )));
    }
    Ok(())
}

/// Downloads over HTTPS (or plain HTTP to a test server).
pub struct Http {
    agent: ureq::Agent,
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

impl Http {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(GLOBAL_TIMEOUT))
            .user_agent(USER_AGENT)
            .build();
        Http {
            agent: ureq::Agent::new_with_config(config),
        }
    }

    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let fail = |e: &dyn std::fmt::Display| Error::Http(format!("GET {url}: {e}"));
        let mut resp = self
            .agent
            .get(url)
            .header("Accept", "application/vnd.github+json, */*")
            .call()
            .map_err(|e| fail(&e))?;
        let status = resp.status().as_u16();
        if status != 200 {
            let hint = if status == 403 || status == 429 {
                ". GitHub limits unsigned API calls. Try again later"
            } else {
                ""
            };
            return Err(Error::Http(format!("GET {url}: status {status}{hint}")));
        }
        resp.body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| fail(&e))
    }

    pub fn latest(&self, base: &str) -> Result<Release> {
        let url = format!("{}/releases/latest", base.trim_end_matches('/'));
        let body = self.get(&url, JSON_LIMIT)?;
        parse_release(&String::from_utf8_lossy(&body))
    }

    pub fn sha256_file(&self, url: &str) -> Result<String> {
        let body = self.get(url, SHA_LIMIT)?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    pub fn archive(&self, url: &str) -> Result<Vec<u8>> {
        self.get(url, ARCHIVE_LIMIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        version::parse(text).unwrap()
    }

    #[test]
    fn newer_never_downgrades() {
        assert!(is_newer(&v("0.2.0"), &v("0.1.0")));
        assert!(is_newer(&v("0.1.0"), &v("0.1.0-rc.1")));
        assert!(!is_newer(&v("0.1.0"), &v("0.1.0")));
        assert!(!is_newer(&v("0.1.0"), &v("0.2.0")));
        assert!(!is_newer(&v("0.1.0-rc.2"), &v("0.1.0")));
    }

    #[test]
    fn sha256_file_and_hash() {
        let hex = "a".repeat(64);
        let asset = "kifune-x86_64-unknown-linux-gnu.tar.gz";
        assert_eq!(
            parse_sha256(&format!("{hex} *{asset}\n"), asset).unwrap(),
            hex
        );
        assert_eq!(parse_sha256(&hex.to_uppercase(), asset).unwrap(), hex);
        assert!(parse_sha256(&format!("{hex} *other.zip"), asset).is_err());
        assert!(parse_sha256("xyz", asset).is_err());
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(verify(b"abc", &hex, asset).is_err());
    }

    #[test]
    fn release_json_and_base() {
        let r = parse_release(
            r#"{"tag_name":"v0.3.1","assets":[{"name":"a.zip","browser_download_url":"https://x/a.zip"}]}"#,
        )
        .unwrap();
        assert_eq!(r.version, v("0.3.1"));
        assert_eq!(r.url_of("a.zip").unwrap(), "https://x/a.zip");
        assert!(r.url_of("b.zip").is_err());
        assert!(parse_release(r#"{"tag_name":"latest"}"#).is_err());
        assert!(default_base().starts_with("https://api.github.com/repos/"));
        assert!(default_base().ends_with("/kifune"));
    }
}
