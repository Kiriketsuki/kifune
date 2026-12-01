//! Stores the id of the stats card gist in the config file.
//!
//! `kifune stats --publish` makes the gist once and then updates it. The id
//! must reach the file, or the next publish makes a second gist. The write
//! holds `config.lock`, reads the file again inside the lock, and writes it
//! through a temp file and a rename, like the install id migration.

use std::path::Path;

use serde_json::Value;

use super::{CONFIG_FILE, CONFIG_VERSION, layers, migrate, render_config};
use crate::error::{Error, Result};

/// The config key that holds the gist id.
pub const KEY: &str = "stats_gist_id";

/// The lock file in the config dir. `ensure_install_id` uses the same one.
const LOCK: &str = "config.lock";

/// True when `id` looks like a gist id: 6 to 64 hex characters.
pub fn is_valid_id(id: &str) -> bool {
    (6..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// Writes `id` as `stats_gist_id` into the version 2 config file in
/// `config_dir`. A missing file or a version 1 file is an error, because
/// only `kifune init` makes the file.
pub fn save_id(config_dir: &Path, id: &str) -> Result<()> {
    if !is_valid_id(id) {
        return Err(Error::Config(format!("{id:?} is not a gist id")));
    }
    let path = config_dir.join(CONFIG_FILE);
    crate::state::with_lock(&config_dir.join(LOCK), || {
        let file = layers::read_file(&path)?;
        if !file.exists || file.version != Some(CONFIG_VERSION) {
            return Err(Error::Config(format!(
                "{} is missing or old. Run kifune init",
                path.display()
            )));
        }
        let mut values = file.values.clone();
        values.insert(KEY.to_string(), Value::String(id.to_string()));
        let text = render_config(&path, &values)?;
        migrate::write_atomic(&path, &text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_hex_ids_only() {
        for id in ["aa34f2", "0123456789abcdef0123456789abcdef", "ABCDEF12"] {
            assert!(is_valid_id(id), "{id}");
        }
        for id in ["", "abc", "g12345", "abc/def", "../../x", &"a".repeat(65)] {
            assert!(!is_valid_id(id), "{id}");
        }
    }
}
