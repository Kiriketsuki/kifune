//! The install id: one random id per kifune install, and the sandbox owner
//! rule that it drives.
//!
//! `kifune init` writes the id to the config once. `up` puts it on each new
//! sandbox as the boat label `kifune-install=<id>`. `list`, the reaper's
//! untracked sweep and `down all` act only on sandboxes with this label and
//! this id, so two machines on one boat account never delete the sandboxes
//! of each other. A sandbox from an older kifune has no install label. It is
//! `Legacy`: `list` shows it under a note, and the reaper leaves it alone.

use ring::rand::{SecureRandom, SystemRandom};

use crate::boat::Sandbox;
use crate::error::{Error, Result};

/// The boat label key that holds the install id.
pub const INSTALL_LABEL: &str = "kifune-install";

/// The number of hex characters in an install id.
pub const ID_LEN: usize = 16;

/// Who owns a `kifune=1` sandbox, from the view of one install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// The install label holds this install's id.
    Mine,
    /// The sandbox has no install label. An older kifune made it.
    Legacy,
    /// The install label holds another id.
    Other,
}

/// Returns a new random install id: 16 lowercase hex characters.
pub fn new_id() -> Result<String> {
    let mut bytes = [0u8; ID_LEN / 2];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Config("cannot read random bytes for the install id".into()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// True for a well-formed install id: 16 lowercase hex characters.
pub fn is_valid(id: &str) -> bool {
    id.len() == ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Classifies `s` for the install `install_id`. An empty `install_id` owns
/// nothing, so a config without an id never claims a sandbox.
pub fn owner(s: &Sandbox, install_id: &str) -> Owner {
    match s.labels.get(INSTALL_LABEL) {
        None => Owner::Legacy,
        Some(id) if !install_id.is_empty() && id == install_id => Owner::Mine,
        Some(_) => Owner::Other,
    }
}

/// True when `s` belongs to the install `install_id`.
pub fn is_mine(s: &Sandbox, install_id: &str) -> bool {
    owner(s, install_id) == Owner::Mine
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn labelled(id: Option<&str>) -> Sandbox {
        let labels = id.map_or_else(BTreeMap::new, |v| {
            BTreeMap::from([(INSTALL_LABEL.to_string(), v.to_string())])
        });
        Sandbox {
            id: "bx_example1".into(),
            labels,
            ..Sandbox::default()
        }
    }

    #[test]
    fn new_ids_are_valid_and_differ() {
        let a = new_id().unwrap();
        let b = new_id().unwrap();
        assert!(is_valid(&a), "{a}");
        assert!(is_valid(&b), "{b}");
        assert_ne!(a, b);
    }

    #[test]
    fn validity_needs_sixteen_lower_hex() {
        assert!(is_valid("0123456789abcdef"));
        assert!(!is_valid("0123456789ABCDEF"));
        assert!(!is_valid("0123456789abcde"));
        assert!(!is_valid("0123456789abcdeg"));
        assert!(!is_valid(""));
    }

    #[test]
    fn owner_follows_the_label() {
        let me = "0123456789abcdef";
        assert_eq!(owner(&labelled(Some(me)), me), Owner::Mine);
        assert_eq!(owner(&labelled(Some("fedcba9876543210")), me), Owner::Other);
        assert_eq!(owner(&labelled(None), me), Owner::Legacy);
    }

    #[test]
    fn an_empty_id_owns_nothing() {
        assert_eq!(owner(&labelled(None), ""), Owner::Legacy);
        assert_eq!(owner(&labelled(Some("")), ""), Owner::Other);
        assert!(!is_mine(&labelled(Some("")), ""));
    }
}
