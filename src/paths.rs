//! Platform directories for the config file and the state file.
//!
//! kifune writes the rules by hand instead of using a crate, because three
//! short rules cover every supported OS. Every function here is pure: it
//! takes the OS and an environment lookup as values, so tests never read
//! or change the real environment.

use std::path::PathBuf;

use crate::error::{Error, Result};

/// The directory name under each platform base directory.
const APP: &str = "kifune";

/// The v1 directory under the user home.
const LEGACY_DIR: &str = ".kifune";

/// The environment variable that replaces both the config and data dir.
pub const ENV_KIFUNE_HOME: &str = "KIFUNE_HOME";

/// An environment lookup. It returns `None` for an unset variable.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The operating system family that picks the directory rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
    Windows,
}

impl Os {
    /// The OS this binary runs on. Every Unix other than macOS uses the
    /// Linux (XDG) rules.
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        }
    }
}

/// The directories kifune uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Holds `config.json` and the `secrets` fallback dir.
    pub config: PathBuf,
    /// Holds `state.json` and `state.lock`.
    pub data: PathBuf,
    /// The v1 `~/.kifune` dir. It is `None` when `KIFUNE_HOME` is set,
    /// because the override turns the legacy migration off.
    pub legacy: Option<PathBuf>,
    /// True when `KIFUNE_HOME` picked the dirs.
    pub overridden: bool,
}

/// Reads the real process environment.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Returns the directories for `os`. `KIFUNE_HOME` replaces both dirs.
/// An empty variable counts as unset.
pub fn resolve(os: Os, env: Env) -> Result<Dirs> {
    if let Some(home) = non_empty(env(ENV_KIFUNE_HOME)) {
        let dir = PathBuf::from(home);
        return Ok(Dirs {
            config: dir.clone(),
            data: dir,
            legacy: None,
            overridden: true,
        });
    }
    let home = user_home(os, env)?;
    let (config, data) = match os {
        Os::Linux => (
            xdg(env, "XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
            xdg(env, "XDG_DATA_HOME").unwrap_or_else(|| home.join(".local").join("share")),
        ),
        Os::MacOs => {
            let base = home.join("Library").join("Application Support");
            (base.clone(), base)
        }
        Os::Windows => (
            windows_base(env, "APPDATA", &home, "Roaming"),
            windows_base(env, "LOCALAPPDATA", &home, "Local"),
        ),
    };
    Ok(Dirs {
        config: config.join(APP),
        data: data.join(APP),
        legacy: Some(home.join(LEGACY_DIR)),
        overridden: false,
    })
}

/// Returns the user home: `USERPROFILE` on Windows, `HOME` elsewhere.
fn user_home(os: Os, env: Env) -> Result<PathBuf> {
    let var = if os == Os::Windows {
        "USERPROFILE"
    } else {
        "HOME"
    };
    non_empty(env(var)).map(PathBuf::from).ok_or_else(|| {
        Error::Config(format!(
            "home: cannot find the home directory. Set {ENV_KIFUNE_HOME}, or {var}"
        ))
    })
}

/// Reads an XDG base dir. The XDG spec says to ignore a relative path, so
/// only a value that starts with `/` counts.
fn xdg(env: Env, var: &str) -> Option<PathBuf> {
    non_empty(env(var))
        .filter(|v| v.starts_with('/'))
        .map(PathBuf::from)
}

/// Reads a Windows known-folder variable, else builds the usual path under
/// the user profile.
fn windows_base(env: Env, var: &str, home: &std::path::Path, leaf: &str) -> PathBuf {
    non_empty(env(var))
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join(leaf))
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn linux_uses_xdg_then_home() {
        let env = env_of(&[
            ("HOME", "/home/u"),
            ("XDG_CONFIG_HOME", "/xc"),
            ("XDG_DATA_HOME", "/xd"),
        ]);
        let d = resolve(Os::Linux, &env).unwrap();
        assert_eq!(d.config, PathBuf::from("/xc").join("kifune"));
        assert_eq!(d.data, PathBuf::from("/xd").join("kifune"));
        assert_eq!(d.legacy, Some(PathBuf::from("/home/u").join(".kifune")));
        assert!(!d.overridden);

        let env = env_of(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "rel/dir")]);
        let d = resolve(Os::Linux, &env).unwrap();
        let home = PathBuf::from("/home/u");
        assert_eq!(d.config, home.join(".config").join("kifune"));
        assert_eq!(d.data, home.join(".local").join("share").join("kifune"));
    }

    #[test]
    fn macos_uses_application_support_for_both() {
        let d = resolve(Os::MacOs, &env_of(&[("HOME", "/Users/u")])).unwrap();
        let want = PathBuf::from("/Users/u")
            .join("Library")
            .join("Application Support")
            .join("kifune");
        assert_eq!(d.config, want);
        assert_eq!(d.data, want);
    }

    #[test]
    fn windows_uses_appdata_and_localappdata() {
        let env = env_of(&[
            ("USERPROFILE", r"C:\Users\u"),
            ("APPDATA", r"C:\R"),
            ("LOCALAPPDATA", r"C:\L"),
            ("HOME", "/ignored"),
        ]);
        let d = resolve(Os::Windows, &env).unwrap();
        assert_eq!(d.config, PathBuf::from(r"C:\R").join("kifune"));
        assert_eq!(d.data, PathBuf::from(r"C:\L").join("kifune"));
        assert_eq!(d.legacy, Some(PathBuf::from(r"C:\Users\u").join(".kifune")));

        let d = resolve(Os::Windows, &env_of(&[("USERPROFILE", r"C:\Users\u")])).unwrap();
        let home = PathBuf::from(r"C:\Users\u");
        assert_eq!(
            d.config,
            home.join("AppData").join("Roaming").join("kifune")
        );
        assert_eq!(d.data, home.join("AppData").join("Local").join("kifune"));
    }

    #[test]
    fn kifune_home_overrides_both_and_turns_legacy_off() {
        for os in [Os::Linux, Os::MacOs, Os::Windows] {
            let env = env_of(&[("KIFUNE_HOME", "/k"), ("HOME", "/h"), ("USERPROFILE", "/h")]);
            let d = resolve(os, &env).unwrap();
            assert_eq!(d.config, PathBuf::from("/k"));
            assert_eq!(d.data, PathBuf::from("/k"));
            assert_eq!(d.legacy, None);
            assert!(d.overridden);
        }
    }

    #[test]
    fn blank_kifune_home_is_unset_and_missing_home_fails() {
        let d = resolve(Os::Linux, &env_of(&[("KIFUNE_HOME", " "), ("HOME", "/h")])).unwrap();
        assert!(!d.overridden);
        assert!(matches!(
            resolve(Os::Linux, &env_of(&[])),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            resolve(Os::Windows, &env_of(&[("HOME", "/h")])),
            Err(Error::Config(_))
        ));
    }
}
