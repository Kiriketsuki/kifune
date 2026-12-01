//! The checks that run before `init` changes anything: the GitHub identity,
//! T3, the boat environment name and the risk gate.

use serde_json::Value;

use super::{Deps, Flow, Options, at, line, stop, text_value};
use crate::config::layers::Values;
use crate::guard;
use crate::t3::version;

/// The threat model, from the repository URL in `Cargo.toml`.
pub const THREAT_MODEL_URL: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/docs/threat-model.md"
);

/// The T3 Code UI path of the linked environments switch.
pub const LINKED_ENV_UI: &str = "Settings > Labs > Linked environments";

/// Resolves `github_user` and `allowed_owners`. The user comes from the
/// flag, the file, the active `gh` account, then a prompt. The owners come
/// from the flags, the file, then the user alone.
pub fn github(opts: &Options, existing: &Values, d: &mut Deps) -> Flow<(String, Vec<String>)> {
    const STEP: &str = "github";
    let (user, source) = if let Some(u) = &opts.github_user {
        (u.trim().to_string(), "--github-user")
    } else if let Some(u) = text_value(existing, "github_user") {
        (u, "config")
    } else if let Some(u) = d.gh.login() {
        (u.trim().to_string(), "gh")
    } else if !opts.non_interactive && !opts.print_plan {
        let u = d
            .prompt
            .text("GitHub login that kifune reads a token for: ")
            .map_err(at(STEP))?;
        (u.trim().to_string(), "prompt")
    } else {
        return Err(stop(
            2,
            STEP,
            "no GitHub user found. Pass --github-user <login>, or sign gh in with: gh auth login",
        ));
    };
    if !guard::is_valid_name(&user) {
        return Err(stop(
            2,
            STEP,
            format!("GitHub user {user:?} must match [A-Za-z0-9_.-]+. Pass --github-user <login>"),
        ));
    }
    let owners = pick_owners(opts, existing, &user);
    if let Some(bad) = owners.iter().find(|o| !guard::is_valid_name(o)) {
        return Err(stop(
            2,
            STEP,
            format!("owner {bad:?} must match [A-Za-z0-9_.-]+"),
        ));
    }
    let status = format!(
        "done (github_user {user} from {source}, allowed_owners {})",
        owners.join(", ")
    );
    line(d.out, STEP, &status);
    Ok((user, owners))
}

fn pick_owners(opts: &Options, existing: &Values, user: &str) -> Vec<String> {
    if !opts.allow_owners.is_empty() {
        let mut owners: Vec<String> = Vec::new();
        for o in opts.allow_owners.iter().map(|o| o.trim().to_string()) {
            if !owners.contains(&o) {
                owners.push(o);
            }
        }
        return owners;
    }
    let from_file: Vec<String> = existing
        .get("allowed_owners")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if from_file.is_empty() {
        vec![user.to_string()]
    } else {
        from_file
    }
}

/// Checks that T3 Code is installed, in the supported range, and has
/// linked environments on. An interactive run without T3 goes on, because
/// the user can install it later. A scripted run stops.
pub fn t3(opts: &Options, d: &mut Deps) -> Flow<()> {
    const STEP: &str = "t3";
    let found = match &d.t3 {
        Ok(found) => found,
        Err(e) if opts.non_interactive => {
            return Err(stop(
                1,
                STEP,
                format!(
                    "T3 Code not found ({e}). Install T3 Code and open it once, then run kifune init again"
                ),
            ));
        }
        Err(_) => {
            line(
                d.out,
                STEP,
                "skipped (T3 Code not found. Install it, then run kifune doctor)",
            );
            return Ok(());
        }
    };
    let v = found.cli.version().map_err(at(STEP))?;
    version::check(&v).map_err(at(STEP))?;
    if !found.cli.linked_environments_enabled().map_err(at(STEP))? {
        return Err(stop(
            1,
            STEP,
            format!(
                "linked environments are off in T3 Code. Turn them on in {LINKED_ENV_UI}, or set \"linkedEnvironmentsEnabled\": true in {}. Then run kifune init again",
                found.settings.display()
            ),
        ));
    }
    line(
        d.out,
        STEP,
        &format!("done (T3 Code {v}, linked environments on)"),
    );
    Ok(())
}

/// The boat environment: the flag, the file, then `kifune`.
pub fn environment(opts: &Options, existing: &Values) -> Flow<String> {
    let name = opts
        .boat_environment
        .clone()
        .or_else(|| text_value(existing, "environment"))
        .unwrap_or_else(|| crate::config::Config::default().environment);
    if !guard::is_valid_name(&name) {
        return Err(stop(
            2,
            "boat environment",
            format!("environment {name:?} must match [A-Za-z0-9_.-]+"),
        ));
    }
    Ok(name)
}

/// Prints the risk summary and returns the `gh_signin` choice. A scripted
/// run needs `--accept-risks`. An interactive run asks.
pub fn risks(opts: &Options, existing: &Values, user: &str, d: &mut Deps) -> Flow<bool> {
    const STEP: &str = "risks";
    let from_file = existing.get("gh_signin").and_then(Value::as_bool);
    let interactive = !opts.non_interactive && !opts.print_plan;
    let gh_signin = match opts.gh_signin {
        Some(v) => v,
        None if interactive => d
            .prompt
            .yes_no(
                &format!(
                    "Sign gh in on each sandbox as {user}? It puts your GitHub token on the sandbox"
                ),
                from_file.unwrap_or(false),
            )
            .map_err(at(STEP))?,
        None => from_file.unwrap_or(false),
    };
    let access = text_value(existing, "t3_access")
        .unwrap_or_else(|| crate::config::Config::default().t3_access);
    let _ = write!(d.out, "{}", summary(&access, gh_signin, user));
    if opts.accept_risks {
        line(d.out, STEP, "done (accepted with --accept-risks)");
        return Ok(gh_signin);
    }
    if opts.print_plan {
        line(d.out, STEP, "would ask you to accept the risks above");
        return Ok(gh_signin);
    }
    if opts.non_interactive {
        return Err(stop(
            2,
            STEP,
            "--non-interactive needs --accept-risks. Read the risks above. Nothing changed",
        ));
    }
    if !d
        .prompt
        .yes_no("Continue with these settings?", false)
        .map_err(at(STEP))?
    {
        return Err(stop(
            2,
            STEP,
            "you did not accept the risks. Nothing changed",
        ));
    }
    line(d.out, STEP, "done (accepted)");
    Ok(gh_signin)
}

/// The plain risk summary. Each line names one risk of the threat model.
pub fn summary(access: &str, gh_signin: bool, user: &str) -> String {
    let mut lines = vec![
        "kifune init: the risks of this setup".to_string(),
        "  - Each sandbox serves T3 Code on a public port. Only the pairing code guards the first link.".to_string(),
    ];
    if access == "full-access" {
        lines.push("  - The T3 link uses full-access. Agents on the sandbox run commands with no approval prompt.".to_string());
    } else {
        lines.push(format!("  - The T3 link uses {access} access."));
    }
    lines.push(
        "  - boat puts your Claude and Codex logins on each sandbox as real tokens.".to_string(),
    );
    if gh_signin {
        lines.push(format!(
            "  - gh sign-in is on. gh on each sandbox signs in as {user} with your GitHub token, and any process there can read it."
        ));
    } else {
        lines.push("  - gh sign-in is off. A private repo clones with a token that lives in one command only.".to_string());
    }
    lines.push(format!("  Read: {THREAT_MODEL_URL}"));
    let mut text = lines.join("\n");
    text.push('\n');
    text
}
