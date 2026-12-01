//! The INFO lines for `explicit_owners`. Each entry gets one line that
//! names the owner, its token account, and whether `gh` holds a token for
//! that account. The lines never change the exit code, because kifune
//! needs the token only when the user asks for that owner. A gh timeout
//! turns the line into a WARN line, which also leaves the exit code alone.

use super::{Check, Inputs, gh_timeout_warn, info_line};
use crate::error::Error;

/// One INFO line per `explicit_owners` entry. No line prints a token.
pub fn lines(inp: &Inputs) -> Vec<Check> {
    let Ok(cfg) = inp.config.as_ref() else {
        return Vec::new();
    };
    cfg.explicit_owners
        .iter()
        .map(|e| {
            let name = format!("explicit owner {}", e.owner);
            let token = match inp.gh.token(&e.github_user) {
                Ok(_) => "present".to_string(),
                Err(err @ Error::Timeout(_)) => return gh_timeout_warn(&name, &err),
                Err(_) => format!(
                    "missing. Run gh auth login and sign in as {}",
                    e.github_user
                ),
            };
            let detail = format!(
                "needs an explicit request. Clones as {}, gh sign-in off. Token: {token}",
                e.github_user
            );
            info_line(&name, detail)
        })
        .collect()
}
