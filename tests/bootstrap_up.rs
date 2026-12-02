//! `bootstrap::up` against the fakes: the happy path, each rollback case,
//! the guard, and secret handling.

mod bootstrap_support;

use bootstrap_support::*;
use kifune::Error;
use kifune::config::Config;

/// The v1 flow: `gh_signin` true. `tests/bootstrap_signin_off.rs` covers
/// the default.
fn test_config() -> Config {
    Config {
        gh_signin: true,
        ..signin_off_config()
    }
}

#[test]
fn happy_path_runs_every_step_in_order() {
    let rig = Rig::new(test_config());
    let out = rig.up("octo-user/sample-repo", None).unwrap();
    let want = [
        "guard",
        "t3-version",
        "gh-token",
        "create",
        "wait-ready",
        "install-t3",
        "settings",
        "serve",
        "host",
        "pair",
        "link",
        "gh-login",
        "clone",
        "project",
    ];
    assert_eq!(*rig.steps.borrow(), want);
    assert_eq!(out.sandbox_id, SANDBOX_ID);
    assert_eq!(out.environment_id, ENV_ID);
    assert_eq!(out.project_id, PROJECT_ID);
    assert_eq!(out.project_path, "/home/user/work/sample-repo");
    assert_eq!(out.url, HOST_URL);
}

#[test]
fn happy_path_sends_the_exact_remote_commands() {
    let rig = Rig::new(test_config());
    rig.up("octo-user/sample-repo", Some("feature/1-kifune-v1"))
        .unwrap();
    let cmds = rig.boat.exec_commands();
    assert_eq!(cmds.len(), 9, "{cmds:#?}");
    assert!(
        cmds[0].contains("curl -fsSL https://t3.codes/install.sh | T3CODE_VERSION='0.1.13' sh")
    );
    assert_eq!(
        cmds[1],
        "nohup ~/.local/bin/t3 serve --host 127.0.0.1 --port 3773 > ~/t3-serve.log 2>&1 &"
    );
    assert!(cmds[2].contains("curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:3773/"));
    assert_eq!(
        cmds[3],
        "~/.local/bin/t3 auth pairing create --json --ttl 5m --label kifune"
    );
    assert_eq!(
        cmds[4],
        "printf '%s' \"$KIFUNE_GH_TOKEN\" | gh auth login --hostname github.com --with-token \
         && gh auth setup-git && gh auth status --hostname github.com"
    );
    assert!(cmds[5].contains("gh api user --jq"), "{}", cmds[5]);
    assert_eq!(
        cmds[6],
        "git config --global user.name 'octo-user' && \
         git config --global user.email '12345+octo-user@users.noreply.github.com'"
    );
    assert_eq!(
        cmds[7],
        "mkdir -p ~/work && git clone --depth 50 --branch 'feature/1-kifune-v1' -- \
         'https://github.com/octo-user/sample-repo.git' ~/work/'sample-repo'"
    );
    assert_eq!(
        cmds[8],
        "~/.local/bin/t3 project add ~/work/'sample-repo' --title 'sample-repo'"
    );
}

#[test]
fn gh_login_runs_after_link_and_before_clone() {
    let rig = Rig::new(test_config());
    rig.up("octo-user/sample-repo", None).unwrap();
    let cmds = rig.boat.exec_commands();
    let login = cmds.iter().position(|c| c.contains("gh auth login"));
    let identity = cmds.iter().position(|c| c.contains("git config --global"));
    let clone = cmds.iter().position(|c| c.contains("git clone"));
    assert!(login.is_some() && identity.is_some() && clone.is_some());
    assert!(login < identity && identity < clone, "{cmds:#?}");
    let ev = rig.events();
    let link = ev.iter().position(|e| e.starts_with("t3.link"));
    assert!(link.is_some(), "{ev:?}");
}

#[test]
fn token_read_uses_github_user_not_the_repo_owner() {
    let rig = Rig::new(test_config());
    rig.boat
        .on_exec("gh api user", ok("kifune-gh-user octo-user 7\n"));
    let cfg = Config {
        allowed_owners: vec!["Other".into()],
        ..test_config()
    };
    rig.up_with(&cfg, "Other/x", None).unwrap();
    assert_eq!(rig.gh.asked(), ["octo-user"]);
    let cmds = rig.boat.exec_commands();
    assert!(
        cmds.iter()
            .any(|c| c.contains("'https://github.com/Other/x.git'")),
        "{cmds:#?}"
    );
}

#[test]
fn gh_login_accepts_a_login_in_another_case() {
    let rig = Rig::new(test_config());
    rig.boat
        .on_exec("gh api user", ok("kifune-gh-user Octo-User 12345\n"));
    rig.up("octo-user/sample-repo", None).unwrap();
    let cmds = rig.boat.exec_commands();
    assert!(
        cmds.iter()
            .any(|c| c.contains("'12345+Octo-User@users.noreply.github.com'")),
        "{cmds:#?}"
    );
}

#[test]
fn gh_login_mismatch_rolls_back_before_clone() {
    let rig = Rig::new(test_config());
    rig.boat
        .on_exec("gh api user", ok("kifune-gh-user other-user 99\n"));
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "gh-login");
    assert!(detail.contains("other-user"), "{detail}");
    assert!(detail.contains("not octo-user"), "{detail}");
    let cmds = rig.boat.exec_commands();
    assert!(!cmds.iter().any(|c| c.contains("git clone")), "{cmds:#?}");
    assert!(!cmds.iter().any(|c| c.contains("git config")), "{cmds:#?}");
    let ev = rig.events();
    let unlink = ev.iter().position(|e| e == &format!("t3.unlink:{ENV_ID}"));
    let delete = ev.iter().rposition(|e| e == "boat.delete");
    assert!(unlink.is_some() && unlink < delete, "{ev:?}");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
    assert!(rig.state_ids().is_empty());
}

#[test]
fn gh_login_without_a_user_line_rolls_back() {
    let rig = Rig::new(test_config());
    rig.boat.on_exec("gh api user", ok("nothing useful\n"));
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "gh-login");
    assert!(detail.contains("no login line"), "{detail}");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
}

#[test]
fn gh_login_failure_hides_the_token() {
    let rig = Rig::new(test_config());
    let echo = format!("error validating token {GH_TOKEN}");
    rig.boat.on_exec("gh auth login", failed(1, &echo, &echo));
    let err = rig.up("octo-user/sample-repo", None).unwrap_err();
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains(GH_TOKEN), "{shown}");
    let (step, _) = step_error(err);
    assert_eq!(step, "gh-login");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
}

#[test]
fn happy_path_create_settings_host_and_link_arguments() {
    let rig = Rig::new(test_config());
    rig.up("octo-user/sample-repo", None).unwrap();
    let calls = rig.boat.calls();
    let Call::Create(req) = &calls[0] else {
        panic!("first call is not create: {calls:?}")
    };
    assert_eq!(req.sandbox_type, "default");
    assert_eq!(req.ttl_seconds, 3600);
    assert_eq!(req.environment.as_deref(), Some("kifune"));
    assert_eq!(req.labels.get("kifune").map(String::as_str), Some("1"));
    assert_eq!(
        req.labels.get("kifune.repo").map(String::as_str),
        Some("octo-user.sample-repo")
    );
    assert_eq!(
        req.labels.get("kifune-install").map(String::as_str),
        Some(INSTALL_ID)
    );
    assert!(
        req.idempotency_key.starts_with("kifune-"),
        "{}",
        req.idempotency_key
    );
    assert!(req.idempotency_key.len() > "kifune-1-1".len());
    let write = calls
        .iter()
        .find(|c| matches!(c, Call::WriteFile { .. }))
        .unwrap();
    let Call::WriteFile { path, content, .. } = write else {
        unreachable!()
    };
    assert_eq!(path, ".t3/userdata/settings.json");
    assert_eq!(content, "{\"linkedEnvironmentsEnabled\": true}\n");
    let host = calls
        .iter()
        .find(|c| matches!(c, Call::Host { .. }))
        .unwrap();
    assert!(matches!(
        host,
        Call::Host {
            port: 3773,
            public: true,
            localhost: true,
            ..
        }
    ));
    let link = format!("t3.link:{HOST_URL}:full-access");
    assert!(rig.events().contains(&link), "{:?}", rig.events());
}

#[test]
fn happy_path_state_holds_the_entry_with_the_environment() {
    let rig = Rig::new(test_config());
    rig.up("octo-user/sample-repo", None).unwrap();
    let st = rig.tmp.store.load().unwrap();
    assert_eq!(st.sandboxes.len(), 1);
    let e = &st.sandboxes[0];
    assert_eq!(e.sandbox_id, SANDBOX_ID);
    assert_eq!(e.environment_id.as_deref(), Some(ENV_ID));
    assert_eq!(e.repo, "octo-user/sample-repo");
    assert_eq!(e.url.as_deref(), Some(HOST_URL));
    assert!(e.created_at > 0);
    // The never-used clock starts when `up` returns, not at create.
    assert!(e.ready_at.is_some_and(|r| r >= e.created_at), "{e:?}");
}

#[test]
fn outcome_json_has_the_five_camel_case_fields() {
    let rig = Rig::new(test_config());
    let out = rig.up("octo-user/sample-repo", None).unwrap();
    let v: serde_json::Value = serde_json::to_value(&out).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "environmentId",
            "projectId",
            "projectPath",
            "sandboxId",
            "url"
        ]
    );
}

#[test]
fn install_failure_rolls_back_and_names_the_step() {
    let rig = Rig::new(test_config());
    rig.boat
        .on_exec("t3.codes/install.sh", failed(1, "", "boom"));
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "install-t3");
    assert!(detail.contains("boom"), "{detail}");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
    assert!(rig.state_ids().is_empty());
    assert!(!rig.events().iter().any(|e| e.starts_with("t3.unlink")));
}

#[test]
fn install_of_the_wrong_version_fails() {
    let rig = Rig::new(test_config());
    rig.boat.on_exec("t3.codes/install.sh", ok("t3 v0.1.12\n"));
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "install-t3");
    assert!(detail.contains("0.1.13"), "{detail}");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
}

#[test]
fn link_failure_deletes_without_unlink_and_hides_the_credential() {
    let mut rig = Rig::new(test_config());
    rig.t3.link_error = Some("not a T3 Code environment".into());
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "link");
    assert!(!detail.contains(CREDENTIAL), "{detail}");
    assert!(!rig.events().iter().any(|e| e.starts_with("t3.unlink")));
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
    assert!(rig.state_ids().is_empty());
}

#[test]
fn failure_after_link_unlinks_then_deletes() {
    let rig = Rig::new(test_config());
    rig.boat
        .on_exec("project add", failed(1, "", "no such dir"));
    let (step, _) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "project");
    let ev = rig.events();
    let unlink = ev.iter().position(|e| e == &format!("t3.unlink:{ENV_ID}"));
    let delete = ev.iter().rposition(|e| e == "boat.delete");
    assert!(unlink.is_some() && delete.is_some(), "{ev:?}");
    assert!(unlink < delete, "unlink must come first: {ev:?}");
    assert!(rig.state_ids().is_empty());
}

#[test]
fn rollback_failure_is_appended_and_keeps_the_first_error() {
    let mut rig = Rig::new(test_config());
    rig.t3.unlink_error = Some("unlink broke".into());
    rig.boat
        .on_exec("project add", failed(1, "", "first cause"));
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "project");
    assert!(detail.contains("first cause"), "{detail}");
    assert!(detail.contains("Rollback failed"), "{detail}");
    assert!(detail.contains("unlink broke"), "{detail}");
    assert_eq!(rig.deletes(), [SANDBOX_ID], "the delete still runs");
    assert_eq!(rig.state_ids(), [SANDBOX_ID], "state keeps it for a retry");
}

#[test]
fn boat_error_at_host_rolls_back() {
    let rig = Rig::new(test_config());
    rig.boat.fail("host");
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "host");
    assert!(detail.contains("fake host failure"), "{detail}");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
}

#[test]
fn guard_refusal_makes_zero_boat_calls() {
    for repo in [
        "other-user/other-repo",
        "https://github.com/someone-else/x.git",
        "git@github.com:other-user/thing.git",
    ] {
        let rig = Rig::new(test_config());
        let err = rig.up(repo, None).unwrap_err();
        assert!(matches!(err, Error::Guard(_)), "{repo}: {err}");
        assert_eq!(err.exit_code(), 2);
        assert!(rig.boat.calls().is_empty(), "{repo}");
        assert!(rig.events().is_empty(), "{repo}");
    }
}

#[test]
fn hostile_git_ref_makes_zero_boat_calls() {
    for r in ["-x", "a..b", "$(id)", "a;rm -rf ~", "a b", "a\nb", "a'b"] {
        let rig = Rig::new(test_config());
        let err = rig.up("octo-user/sample-repo", Some(r)).unwrap_err();
        assert!(matches!(err, Error::Usage(_)), "{r:?}: {err}");
        assert!(rig.boat.calls().is_empty(), "{r:?}");
    }
}

#[test]
fn linked_environments_off_is_a_config_error_with_no_boat_call() {
    let mut rig = Rig::new(test_config());
    rig.t3.enabled = false;
    let err = rig.up("octo-user/sample-repo", None).unwrap_err();
    assert!(matches!(err, Error::Config(_)), "{err}");
    assert!(
        err.to_string()
            .contains("Settings > Labs > Linked environments")
    );
    assert!(rig.boat.calls().is_empty());
}

#[test]
fn gh_token_travels_only_in_the_exec_env() {
    let rig = Rig::new(test_config());
    rig.up("octo-user/sample-repo", Some("main")).unwrap();
    let cmds = rig.boat.exec_commands();
    for cmd in &cmds {
        assert!(!cmd.contains(GH_TOKEN), "token in command: {cmd}");
        assert!(!cmd.contains("x-access-token"), "token URL form: {cmd}");
    }
    let calls = rig.boat.calls();
    let with_env: Vec<_> = calls
        .iter()
        .filter_map(|c| match c {
            Call::Exec { req, .. } if !req.env.is_empty() => Some(req),
            _ => None,
        })
        .collect();
    assert_eq!(with_env.len(), 1, "only gh auth login gets an env");
    assert!(with_env[0].command.contains("gh auth login"));
    assert_eq!(
        with_env[0].env.get("KIFUNE_GH_TOKEN").map(String::as_str),
        Some(GH_TOKEN)
    );
    for call in &calls {
        let text = format!("{call:?}");
        let env_only = exec_env(call).is_some_and(|e| !e.is_empty());
        assert!(env_only || !text.contains(GH_TOKEN), "token in {text}");
    }
}

#[test]
fn gh_token_never_appears_in_a_clone_error() {
    let rig = Rig::new(test_config());
    let echo = format!("fatal: https://user:{GH_TOKEN}@github.com/x denied");
    rig.boat.on_exec(
        "git clone",
        failed(128, &echo, &format!("token {GH_TOKEN}")),
    );
    let err = rig.up("octo-user/sample-repo", None).unwrap_err();
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains(GH_TOKEN), "{shown}");
    let (step, _) = step_error(err);
    assert_eq!(step, "clone");
}

#[test]
fn pair_failure_shows_no_stdout() {
    let rig = Rig::new(test_config());
    rig.boat.on_exec(
        "auth pairing create",
        failed(1, &pairing_json(), "pair broke"),
    );
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "pair");
    assert!(detail.contains("pair broke"), "{detail}");
    assert!(!detail.contains(CREDENTIAL), "{detail}");
}

#[test]
fn up_without_an_install_id_refuses_before_create() {
    let cfg = Config {
        install_id: String::new(),
        ..test_config()
    };
    let rig = Rig::new(cfg);
    let err = rig.up("octo-user/sample-repo", None).unwrap_err();
    assert!(err.to_string().contains("kifune init"), "{err}");
    assert!(rig.boat.calls().is_empty(), "{:?}", rig.boat.calls());
}

/// A stderr whose reader has gone, as after `kifune up 2>&1 | head -3`.
/// The first `ok` lines pass, then each write fails with a broken pipe.
struct ClosedAfter {
    ok: usize,
    lines: usize,
}

impl std::io::Write for ClosedAfter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.lines >= self.ok {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.lines += buf.iter().filter(|b| **b == b'\n').count();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_closed_stderr_does_not_stop_a_good_up() {
    let rig = Rig::new(test_config());
    let mut log = ClosedAfter { ok: 3, lines: 0 };
    let out = rig.up_logged("octo-user/sample-repo", &mut log).unwrap();
    assert_eq!(out.sandbox_id, SANDBOX_ID);
    assert_eq!(log.lines, 3);
    assert!(rig.deletes().is_empty());
}

/// The broken pipe hits after `create`, so a later failed step must still
/// roll the sandbox back.
#[test]
fn a_closed_stderr_still_rolls_back_a_failed_up() {
    let rig = Rig::new(test_config());
    rig.boat
        .on_exec("gh auth login", failed(1, "", "bad login"));
    let mut log = ClosedAfter { ok: 3, lines: 0 };
    let err = rig
        .up_logged("octo-user/sample-repo", &mut log)
        .unwrap_err();
    let (step, _) = step_error(err);
    assert_eq!(step, "gh-login");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
}

/// A closed stdout after a good `up` loses the sandbox id. kifune must
/// then delete the sandbox, because no caller can use or delete it.
#[test]
fn a_closed_stdout_rolls_back_a_good_up() {
    let rig = Rig::new(test_config());
    let out = rig.up("octo-user/sample-repo", None).unwrap();
    let deps = kifune::bootstrap::Deps {
        boat: &rig.boat,
        t3: &rig.t3,
        gh: &rig.gh,
        store: &rig.tmp.store,
    };
    let mut closed = ClosedAfter { ok: 0, lines: 0 };
    let err = kifune::bootstrap::print_outcome(&deps, &rig.cfg, &out, &mut closed).unwrap_err();
    assert!(matches!(err, Error::Io(_)), "{err}");
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
    assert!(rig.state_ids().is_empty());
}

#[test]
fn an_open_stdout_keeps_the_sandbox() {
    let rig = Rig::new(test_config());
    let out = rig.up("octo-user/sample-repo", None).unwrap();
    let deps = kifune::bootstrap::Deps {
        boat: &rig.boat,
        t3: &rig.t3,
        gh: &rig.gh,
        store: &rig.tmp.store,
    };
    let mut buf = Vec::new();
    kifune::bootstrap::print_outcome(&deps, &rig.cfg, &out, &mut buf).unwrap();
    let line = String::from_utf8(buf).unwrap();
    assert!(line.contains(SANDBOX_ID) && line.ends_with('\n'), "{line}");
    assert!(rig.deletes().is_empty());
}

/// A sign-in token that no `redact` rule matches, so only the literal
/// scrub can mask it.
const PLAIN_TOKEN: &str = "plain-fake-signin-value-77";

/// Every step error gets the clean step of #57, not only `create` (#71).
#[test]
fn an_invisible_character_cannot_hide_the_token_in_a_wait_ready_error() {
    let mut rig = Rig::new(test_config());
    rig.gh.token = Some(PLAIN_TOKEN.into());
    let (head, tail) = PLAIN_TOKEN.split_at(8);
    rig.boat.fail_with(
        "get",
        FakeError::Boat {
            code: "bad_state".into(),
            message: format!("bad {head}\u{200B}{tail} \u{202E}end"),
        },
    );
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "wait-ready");
    assert!(detail.contains("bad *** end"), "{detail}");
    assert!(!detail.contains(tail), "{detail}");
    assert!(!detail.contains('\u{202E}'), "{detail}");
}

/// The rollback error is boat text too, so it gets the clean step.
#[test]
fn an_invisible_character_cannot_hide_the_token_in_a_rollback_error() {
    let mut rig = Rig::new(test_config());
    rig.gh.token = Some(PLAIN_TOKEN.into());
    let (head, tail) = PLAIN_TOKEN.split_at(8);
    rig.boat
        .on_exec("t3.codes/install.sh", failed(1, "", "boom"));
    rig.boat.fail_with(
        "delete",
        FakeError::Boat {
            code: "busy".into(),
            message: format!("held by {head}\u{200B}{tail} \u{202E}end"),
        },
    );
    let (_, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    let (_, rollback) = detail
        .split_once("Rollback failed: ")
        .expect("rollback half");
    assert!(rollback.contains("held by *** end"), "{rollback}");
    assert!(!detail.contains(tail), "{detail}");
    assert!(!detail.contains('\u{202E}'), "{detail}");
}

/// A huge step error must not push the rollback failure out of the cut.
/// That half says that the sandbox may still be alive.
#[test]
fn a_huge_step_error_keeps_the_rollback_failure() {
    let rig = Rig::new(test_config());
    let huge = format!("{}\nboom at the end", "noise ".repeat(5000));
    rig.boat
        .on_exec("t3.codes/install.sh", failed(1, "", &huge));
    rig.boat.fail("delete");
    let (step, detail) = step_error(rig.up("octo-user/sample-repo", None).unwrap_err());
    assert_eq!(step, "install-t3");
    let (head, rollback) = detail
        .split_once(". Rollback failed: ")
        .expect("both halves");
    assert!(head.ends_with("boom at the end"), "{head}");
    assert!(rollback.starts_with("boat API error"), "{rollback}");
    assert!(detail.chars().count() <= 2 * 1000 + 20, "{}", detail.len());
}
