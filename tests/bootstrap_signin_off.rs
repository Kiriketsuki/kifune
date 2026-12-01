//! `bootstrap::up` with `gh_signin` false, the default: `gh` on the sandbox
//! stays signed out, a public repo clones with no token, and a private repo
//! gets the token only through the exec env and a one-shot credential helper.

mod bootstrap_support;

use bootstrap_support::*;
use kifune::boat::ExecRequest;

fn rig() -> Rig {
    let cfg = signin_off_config();
    assert!(!cfg.gh_signin, "the default config has gh sign-in off");
    Rig::new(cfg)
}

/// A rig whose probe fails, as `git ls-remote` does for a private repo.
fn private_rig() -> Rig {
    let rig = rig();
    rig.boat.on_exec(
        "ls-remote",
        failed(
            128,
            "",
            "fatal: could not read Username for 'https://github.com'",
        ),
    );
    rig
}

const PROBE: &str = "GIT_TERMINAL_PROMPT=0 git -c credential.helper= ls-remote -- \
    'https://github.com/octo-user/sample-repo.git' HEAD > /dev/null";

/// Asserts that no exec command and no non-env field of any boat call holds
/// the token, and returns the execs whose env is not empty.
fn token_only_in_env(rig: &Rig) -> Vec<ExecRequest> {
    for call in rig.boat.calls() {
        let shown = match &call {
            Call::Exec { id, req } => format!("{id} {} {}", req.command, req.timeout_seconds),
            other => format!("{other:?}"),
        };
        assert!(!shown.contains(GH_TOKEN), "token outside the env: {shown}");
    }
    rig.execs()
        .into_iter()
        .filter(|r| !r.env.is_empty())
        .collect()
}

#[test]
fn public_repo_runs_no_gh_step_and_reads_no_token() {
    let rig = rig();
    rig.up("octo-user/sample-repo", None).unwrap();
    let want = [
        "guard",
        "t3-version",
        "create",
        "wait-ready",
        "install-t3",
        "settings",
        "serve",
        "host",
        "pair",
        "link",
        "probe-repo",
        "clone",
        "project",
    ];
    assert_eq!(*rig.steps.borrow(), want);
    assert!(rig.gh.asked().is_empty(), "a public repo reads no token");
    assert!(token_only_in_env(&rig).is_empty(), "no exec has an env");
}

#[test]
fn public_repo_sends_the_exact_probe_and_plain_clone() {
    let rig = rig();
    rig.up("octo-user/sample-repo", Some("main")).unwrap();
    let cmds = rig.boat.exec_commands();
    assert_eq!(cmds.len(), 7, "{cmds:#?}");
    assert_eq!(cmds[4], PROBE);
    assert_eq!(
        cmds[5],
        "mkdir -p ~/work && git clone --depth 50 --branch 'main' -- \
         'https://github.com/octo-user/sample-repo.git' ~/work/'sample-repo'"
    );
    assert!(cmds[6].contains("project add"), "{}", cmds[6]);
}

/// Spec scenario "default up leaves gh signed out".
#[test]
fn default_up_leaves_gh_signed_out() {
    let rig = private_rig();
    rig.up("octo-user/sample-repo", None).unwrap();
    let cmds = rig.boat.exec_commands();
    for cmd in &cmds {
        assert!(!cmd.contains("gh auth"), "gh sign-in command: {cmd}");
        assert!(!cmd.contains("gh api"), "gh call: {cmd}");
        assert!(!cmd.contains("git config --global"), "git identity: {cmd}");
    }
    let with_env = token_only_in_env(&rig);
    assert_eq!(with_env.len(), 1, "only the clone gets an env");
    assert!(
        with_env[0].command.contains(" clone "),
        "{}",
        with_env[0].command
    );
    assert_eq!(
        with_env[0].env.get("KIFUNE_GH_TOKEN").map(String::as_str),
        Some(GH_TOKEN)
    );
    assert_eq!(with_env[0].env.len(), 1);
}

#[test]
fn private_repo_reads_the_token_after_the_probe_and_uses_the_helper() {
    let rig = private_rig();
    rig.up("octo-user/sample-repo", Some("main")).unwrap();
    let steps = rig.steps.borrow().clone();
    let tail = &steps[steps.len() - 4..];
    assert_eq!(tail, ["probe-repo", "gh-token", "clone", "project"]);
    assert!(!steps[..steps.len() - 4].contains(&"gh-token".to_string()));
    assert_eq!(rig.gh.asked(), ["octo-user"]);
    let cmds = rig.boat.exec_commands();
    assert_eq!(cmds[4], PROBE);
    assert_eq!(
        cmds[5],
        "mkdir -p ~/work && GIT_TERMINAL_PROMPT=0 git -c credential.helper= \
         -c credential.helper='!f() { echo username=x-access-token; \
         echo \"password=$KIFUNE_GH_TOKEN\"; }; f' clone --depth 50 --branch 'main' -- \
         'https://github.com/octo-user/sample-repo.git' ~/work/'sample-repo'"
    );
    assert!(
        !cmds[5].contains("x-access-token:"),
        "no token URL form: {}",
        cmds[5]
    );
}

#[test]
fn probe_timeout_takes_the_token_path() {
    let rig = rig();
    let timed_out = kifune::boat::ExecResult {
        timed_out: true,
        ..kifune::boat::ExecResult::default()
    };
    rig.boat.on_exec("ls-remote", timed_out);
    rig.up("octo-user/sample-repo", None).unwrap();
    assert_eq!(rig.gh.asked(), ["octo-user"]);
}

#[test]
fn missing_token_for_a_private_repo_rolls_back_and_names_the_fix() {
    let mut rig = private_rig();
    rig.gh.fail = true;
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "gh-token");
    assert!(detail.contains("gh auth login"), "{detail}");
    assert!(detail.contains("could not read Username"), "{detail}");
    let cmds = rig.boat.exec_commands();
    assert!(!cmds.iter().any(|c| c.contains(" clone ")), "{cmds:#?}");
    let ev = rig.events();
    let unlink = ev.iter().position(|e| e == &format!("t3.unlink:{ENV_ID}"));
    let delete = ev.iter().rposition(|e| e == "boat.delete");
    assert!(unlink.is_some() && unlink < delete, "{ev:?}");
    assert!(rig.state_ids().is_empty());
}

#[test]
fn empty_github_user_names_the_config_key() {
    let mut rig = private_rig();
    rig.cfg.github_user = String::new();
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "gh-token");
    assert!(detail.contains("github_user is empty"), "{detail}");
    assert!(rig.gh.asked().is_empty());
}

#[test]
fn public_repo_works_with_no_github_user() {
    let mut rig = rig();
    rig.cfg.github_user = String::new();
    rig.up("octo-user/sample-repo", None).unwrap();
    assert!(rig.gh.asked().is_empty());
}

#[test]
fn private_clone_error_hides_the_token() {
    let rig = private_rig();
    let echo = format!("fatal: password {GH_TOKEN} rejected");
    rig.boat.on_exec("clone --depth", failed(128, &echo, &echo));
    let err = rig.up("octo-user/sample-repo", None).unwrap_err();
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains(GH_TOKEN), "{shown}");
    let (step, _) = step_error(err);
    assert_eq!(step, "clone");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
}

#[test]
fn probe_transport_error_fails_the_step() {
    let rig = rig();
    *rig.boat.fail_exec_on.lock().unwrap() = Some("ls-remote".into());
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "probe-repo");
    assert!(detail.contains("fake exec transport failure"), "{detail}");
    assert!(
        rig.gh.asked().is_empty(),
        "no token read after a transport error"
    );
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
}
