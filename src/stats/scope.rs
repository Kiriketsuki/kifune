//! What the report knows beyond the log lines: the name of the machine
//! behind each install id, and which repos it shows only as private work.
//!
//! The command builds a `Context` from the config and the peer reads. The
//! pure stats code only reads it.

use std::collections::{BTreeMap, BTreeSet};

use crate::events::{Body, Event};

/// The name that replaces each explicit-owner repo in a folded report.
pub const PRIVATE_WORK: &str = "private work";

/// The machine name for an install id that no source claims.
pub const UNKNOWN_MACHINE: &str = "unknown";

/// The machine names and the private-repo rule of one report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// The short host name of each install id.
    pub machines: BTreeMap<String, String>,
    /// Repo owners in lower case. Their repos are private work.
    pub private_owners: BTreeSet<String>,
    /// The fail-closed rule for a config that did not load. When set, the
    /// repo of every owner outside this set, in lower case, is private.
    pub public_owners: Option<BTreeSet<String>>,
    /// True folds each private repo into `PRIVATE_WORK`.
    pub fold_private: bool,
}

impl Context {
    /// Returns the machine name of `install_id`.
    pub fn machine(&self, install_id: &str) -> &str {
        self.machines
            .get(install_id)
            .map_or(UNKNOWN_MACHINE, String::as_str)
    }

    /// True when the owner of `repo` is a private owner.
    pub fn is_private(&self, repo: &str) -> bool {
        let owner = repo
            .split('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        self.private_owners.contains(&owner)
            || self
                .public_owners
                .as_ref()
                .is_some_and(|public| !public.contains(&owner))
    }

    /// Returns the name that the report shows for `repo`.
    pub fn repo_name(&self, repo: &str) -> String {
        if self.fold_private && self.is_private(repo) {
            PRIVATE_WORK.to_string()
        } else {
            repo.to_string()
        }
    }
}

/// Returns the private owners: each owner in `configured`, and each owner
/// that an `explicit` line names. The explicit lines also come from the
/// peers, so a repo that only a peer served stays private here too.
pub fn private_owners(events: &[Event], configured: &[String]) -> BTreeSet<String> {
    let from_lines = events.iter().filter_map(|e| match &e.body {
        Body::Explicit(x) => x.repo.split('/').next().map(str::to_string),
        _ => None,
    });
    configured
        .iter()
        .cloned()
        .chain(from_lines)
        .map(|o| o.to_ascii_lowercase())
        .filter(|o| !o.is_empty())
        .collect()
}

/// Returns the short form of a host name: the part before the first dot,
/// in lower case. `kiwork.example.ts.net` gives `kiwork`.
pub fn short_host(name: &str) -> String {
    name.trim()
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Explicit;

    #[test]
    fn folds_only_private_owners() {
        let ctx = Context {
            private_owners: ["example-org".to_string()].into(),
            fold_private: true,
            ..Context::default()
        };
        assert_eq!(ctx.repo_name("Example-Org/app"), PRIVATE_WORK);
        assert_eq!(ctx.repo_name("octo-user/app"), "octo-user/app");
        let open = Context {
            fold_private: false,
            ..ctx
        };
        assert_eq!(open.repo_name("example-org/app"), "example-org/app");
        assert_eq!(open.machine("abc"), UNKNOWN_MACHINE);
    }

    #[test]
    fn a_failed_config_folds_every_owner_outside_the_public_set() {
        let ctx = Context {
            public_owners: Some(["octo-user".to_string()].into()),
            fold_private: true,
            ..Context::default()
        };
        assert_eq!(ctx.repo_name("octo-user/app"), "octo-user/app");
        assert_eq!(ctx.repo_name("someone-else/app"), PRIVATE_WORK);
        let none = Context {
            public_owners: Some(BTreeSet::new()),
            ..ctx
        };
        assert_eq!(none.repo_name("octo-user/app"), PRIVATE_WORK);
    }

    #[test]
    fn private_owners_come_from_config_and_lines() {
        let line = Event {
            v: 1,
            install_id: "0123456789abcdef".into(),
            at: 1,
            tz_offset_min: 0,
            body: Body::Explicit(Explicit {
                repo: "Peer-Org/tool".into(),
                github_user: "example-user".into(),
                reason: String::new(),
            }),
        };
        let got = private_owners(&[line], &["Example-Org".to_string()]);
        assert_eq!(
            got,
            ["example-org".to_string(), "peer-org".to_string()].into()
        );
    }

    #[test]
    fn short_host_drops_the_domain() {
        assert_eq!(short_host("KiWork.example.ts.net"), "kiwork");
        assert_eq!(short_host("laptop"), "laptop");
    }
}
