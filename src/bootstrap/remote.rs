//! Pure builders for the remote shell strings, and parsers for their output.
//!
//! boat exec runs each string in a POSIX shell. The probe did not show which
//! shell, so no builder uses a bash-only feature such as `PIPESTATUS`. Every
//! value that comes from outside this file goes through `shell::quote`.

use crate::guard::{self, RepoRef};
use crate::shell::quote;

/// The remote T3 binary. The install script puts it here.
pub const T3_BIN: &str = "~/.local/bin/t3";

/// The port that the remote T3 server listens on.
pub const T3_PORT: u16 = 3773;

/// The settings file, relative to the sandbox home, and its content.
pub const SETTINGS_PATH: &str = ".t3/userdata/settings.json";
pub const SETTINGS_JSON: &str = "{\"linkedEnvironmentsEnabled\": true}\n";

/// The exec env name that carries the GitHub token. With `gh_signin` true,
/// the `gh-login` step reads it. With `gh_signin` false, the credential
/// helper of a private-repo clone reads it.
pub const TOKEN_ENV: &str = "KIFUNE_GH_TOKEN";

/// The git credential helper of a private-repo clone. `quote` puts it in
/// single quotes, so the remote shell passes `$KIFUNE_GH_TOKEN` to git
/// unexpanded. git runs the helper in its own shell, which expands the
/// variable from the env. `echo` is a shell builtin, so the token never
/// becomes a process argument.
pub const TOKEN_HELPER: &str =
    "!f() { echo username=x-access-token; echo \"password=$KIFUNE_GH_TOKEN\"; }; f";

/// The longest wait for the T3 server, in seconds.
const SERVE_WAIT_SECONDS: u32 = 90;

/// Installs T3 at `version`, unless the binary already reports it. The
/// last line is always `t3 --version`, so the caller can check the result.
pub fn install_cmd(version: &str) -> String {
    let want = quote(&format!("t3 v{version}"));
    let v = quote(version);
    format!(
        "if [ \"$({T3_BIN} --version 2>/dev/null)\" = {want} ]; then echo 'kifune: t3 already installed'; \
         else curl -fsSL https://t3.codes/install.sh | T3CODE_VERSION={v} sh || exit 1; fi; \
         {T3_BIN} --version"
    )
}

/// Starts the T3 server in the background. The log file keeps its output,
/// so the exec returns and the server keeps its process.
pub fn serve_start_cmd() -> String {
    format!("nohup {T3_BIN} serve --host 127.0.0.1 --port {T3_PORT} > ~/t3-serve.log 2>&1 &")
}

/// Polls the server until it answers with a code other than 000 (no answer)
/// and 503 (migrations still run). On a timeout it prints the log tail.
pub fn serve_wait_cmd() -> String {
    format!(
        "i=0; code=000; while [ $i -lt {SERVE_WAIT_SECONDS} ]; do \
         code=$(curl -s -o /dev/null -w '%{{http_code}}' http://127.0.0.1:{T3_PORT}/); \
         case $code in 000|503) ;; *) echo \"http=$code after ${{i}}s\"; exit 0;; esac; \
         sleep 1; i=$((i+1)); done; \
         echo \"http=$code after ${{i}}s\"; tail -n 20 ~/t3-serve.log; exit 1"
    )
}

pub fn pair_cmd() -> String {
    format!("{T3_BIN} auth pairing create --json --ttl 5m --label kifune")
}

/// Signs `gh` in with the token from the exec env, makes `gh` the git
/// credential helper, and prints the login status.
///
/// The token never appears in this string. The shell expands it from the
/// env and pipes it to `gh`, so it never becomes a process argument.
pub fn gh_login_cmd() -> String {
    format!(
        "printf '%s' \"${TOKEN_ENV}\" | gh auth login --hostname github.com --with-token \
         && gh auth setup-git && gh auth status --hostname github.com"
    )
}

/// Prints one marker line with the login and the numeric id of the signed-in
/// account. A marker line is safe to find among other output lines.
pub fn gh_user_cmd() -> String {
    format!(
        "u=$(gh api user --jq '.login + \" \" + (.id | tostring)') && printf '{GH_USER_MARKER} %s\\n' \"$u\""
    )
}

/// The prefix of the line that `gh_user_cmd` prints.
pub const GH_USER_MARKER: &str = "kifune-gh-user";

/// Sets the global git identity to the GitHub noreply address of the
/// account. The caller checks `login` and `id` first, and both pass through
/// `quote` here.
pub fn git_identity_cmd(name: &str, login: &str, id: u64) -> String {
    let email = quote(&format!("{id}+{login}@users.noreply.github.com"));
    format!(
        "git config --global user.name {} && git config --global user.email {email}",
        quote(name)
    )
}

/// Returns the login and the id from the `gh_user_cmd` marker line. The
/// login must match the GitHub name rule and the id must be all digits, so
/// both are safe to place in a later command.
pub fn parse_gh_user(stdout: &str) -> Option<(String, u64)> {
    let line = stdout.lines().find_map(|l| {
        l.trim()
            .strip_prefix(GH_USER_MARKER)
            .and_then(|rest| rest.strip_prefix(' '))
    })?;
    let (login, id) = line.trim().split_once(' ')?;
    let id_ok = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    if !id_ok || !guard::is_valid_name(login) {
        return None;
    }
    Some((login.to_string(), id.parse().ok()?))
}

/// Clones the repo over plain HTTPS with no credential option. With
/// `gh_signin` true, the `gh` credential helper from the `gh-login` step
/// supplies the token. For a public repo with `gh_signin` false, git needs
/// no token. No token appears in this string, in the URL, or in
/// `.git/config`.
pub fn clone_cmd(repo: &RepoRef, git_ref: Option<&str>) -> String {
    clone_with("git", repo, git_ref)
}

/// Clones a private repo with `gh_signin` false. The first `-c` clears
/// every other credential helper, and the second adds `TOKEN_HELPER`. Both
/// `-c` options come before `clone`, so they apply to this one command and
/// git does not write them into `.git/config`. The token stays in the exec
/// env.
pub fn clone_with_token_cmd(repo: &RepoRef, git_ref: Option<&str>) -> String {
    let git = format!(
        "GIT_TERMINAL_PROMPT=0 git -c credential.helper= -c credential.helper={}",
        quote(TOKEN_HELPER)
    );
    clone_with(&git, repo, git_ref)
}

fn clone_with(git: &str, repo: &RepoRef, git_ref: Option<&str>) -> String {
    let branch = git_ref.map_or(String::new(), |r| format!("--branch {} ", quote(r)));
    format!(
        "mkdir -p ~/work && {git} clone --depth 50 {branch}-- {} ~/work/{}",
        repo_url(repo),
        quote(&repo.name)
    )
}

/// Asks GitHub for `HEAD` of the repo with no credentials. The command
/// exits 0 only when anyone can read the repo. `-c credential.helper=`
/// clears every helper, so a helper on the sandbox cannot answer for a
/// private repo. `GIT_TERMINAL_PROMPT=0` stops git from asking for a
/// password, so a private repo fails at once.
pub fn probe_public_cmd(repo: &RepoRef) -> String {
    format!(
        "GIT_TERMINAL_PROMPT=0 git -c credential.helper= ls-remote -- {} HEAD > /dev/null",
        repo_url(repo)
    )
}

/// The quoted HTTPS URL of the repo, with no credentials in it.
fn repo_url(repo: &RepoRef) -> String {
    quote(&format!(
        "https://github.com/{}/{}.git",
        repo.owner, repo.name
    ))
}

pub fn project_cmd(name: &str) -> String {
    let n = quote(name);
    format!("{T3_BIN} project add ~/work/{n} --title {n}")
}

/// Returns the `credential` field of `t3 auth pairing create --json`.
pub fn parse_credential(stdout: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
    let credential = value.get("credential")?.as_str()?.trim();
    (!credential.is_empty()).then(|| credential.to_string())
}

/// Parses `Added project <uuid> (<name>) at <path>.` and returns the uuid
/// and the path. The parser skips every other line.
pub fn parse_project(stdout: &str) -> Option<(String, String)> {
    let line = stdout
        .lines()
        .find_map(|l| l.trim().strip_prefix("Added project "))?;
    let (id, rest) = line.split_once(' ')?;
    let id_ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let (_, path) = rest.rsplit_once(" at ")?;
    let path = path.trim().strip_suffix('.').unwrap_or(path.trim());
    (id_ok && !path.is_empty()).then(|| (id.to_string(), path.to_string()))
}

/// True when the last non-empty line of the install output is `t3 v<want>`.
pub fn installed_version_matches(stdout: &str, want: &str) -> bool {
    stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.trim() == format!("t3 v{want}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(owner: &str, name: &str) -> RepoRef {
        RepoRef {
            owner: owner.into(),
            name: name.into(),
        }
    }

    #[test]
    fn clone_cmd_exact_without_ref() {
        let got = clone_cmd(&repo("octo-user", "sample-repo"), None);
        let want = "mkdir -p ~/work && git clone --depth 50 -- \
            'https://github.com/octo-user/sample-repo.git' ~/work/'sample-repo'";
        assert_eq!(got, want);
    }

    #[test]
    fn clone_with_token_cmd_exact() {
        let got = clone_with_token_cmd(&repo("octo-user", "sample-repo"), Some("main"));
        let want = "mkdir -p ~/work && GIT_TERMINAL_PROMPT=0 git -c credential.helper= \
            -c credential.helper='!f() { echo username=x-access-token; \
            echo \"password=$KIFUNE_GH_TOKEN\"; }; f' clone --depth 50 --branch 'main' -- \
            'https://github.com/octo-user/sample-repo.git' ~/work/'sample-repo'";
        assert_eq!(got, want);
    }

    #[test]
    fn token_helper_reads_the_token_env_inside_single_quotes() {
        assert!(TOKEN_HELPER.contains(&format!("\"password=${TOKEN_ENV}\"")));
        assert!(!TOKEN_HELPER.contains('\''));
        let got = clone_with_token_cmd(&repo("o", "r"), None);
        let marker = "credential.helper='";
        let open = got.find(marker).unwrap() + marker.len();
        let close = got[open..].find('\'').unwrap() + open;
        let var = got.find("$KIFUNE_GH_TOKEN").unwrap();
        assert!(open < var && var < close, "{got}");
        assert!(
            got.find(" clone ").unwrap() > close,
            "-c comes before clone"
        );
    }

    #[test]
    fn probe_public_cmd_exact() {
        assert_eq!(
            probe_public_cmd(&repo("octo-user", "sample-repo")),
            "GIT_TERMINAL_PROMPT=0 git -c credential.helper= ls-remote -- \
             'https://github.com/octo-user/sample-repo.git' HEAD > /dev/null"
        );
    }

    #[test]
    fn gh_login_cmd_reads_the_token_from_the_env() {
        let got = gh_login_cmd();
        assert!(
            got.starts_with("printf '%s' \"$KIFUNE_GH_TOKEN\" | gh auth login --hostname github.com --with-token"),
            "{got}"
        );
        assert!(got.contains("&& gh auth setup-git && gh auth status --hostname github.com"));
    }

    #[test]
    fn gh_user_cmd_prints_the_marker() {
        let got = gh_user_cmd();
        assert!(
            got.contains("gh api user --jq '.login + \" \" + (.id | tostring)'"),
            "{got}"
        );
        assert!(
            got.contains("printf 'kifune-gh-user %s\\n' \"$u\""),
            "{got}"
        );
        assert!(!got.contains('\n'), "{got}");
    }

    #[test]
    fn git_identity_cmd_uses_the_noreply_address() {
        assert_eq!(
            git_identity_cmd("octo-user", "octo-user", 42),
            "git config --global user.name 'octo-user' && \
             git config --global user.email '42+octo-user@users.noreply.github.com'"
        );
    }

    #[test]
    fn parses_gh_user_marker_among_other_lines() {
        let out = "warning: x\nkifune-gh-user octo-user 12345\nPATH=/x\n";
        assert_eq!(parse_gh_user(out), Some(("octo-user".into(), 12345)));
    }

    #[test]
    fn refuses_odd_gh_user_lines() {
        for out in [
            "",
            "octo-user 12345",
            "kifune-gh-user octo-user",
            "kifune-gh-user octo-user abc",
            "kifune-gh-user $(id) 1",
            "kifune-gh-user -x 1",
            "kifune-gh-userX octo-user 1",
        ] {
            assert_eq!(parse_gh_user(out), None, "{out:?}");
        }
    }

    #[test]
    fn clone_cmd_quotes_the_ref() {
        let got = clone_cmd(&repo("o", "r"), Some("feature/1-x"));
        assert!(
            got.contains("--depth 50 --branch 'feature/1-x' -- "),
            "{got}"
        );
    }

    #[test]
    fn install_cmd_pins_the_version() {
        let got = install_cmd("0.1.13");
        assert!(got.contains("T3CODE_VERSION='0.1.13' sh"), "{got}");
        assert!(got.contains("= 't3 v0.1.13' ]"), "{got}");
        assert!(got.ends_with("~/.local/bin/t3 --version"), "{got}");
    }

    #[test]
    fn serve_wait_cmd_polls_for_90_seconds() {
        let got = serve_wait_cmd();
        assert!(got.contains("while [ $i -lt 90 ]"), "{got}");
        assert!(
            got.contains("-w '%{http_code}' http://127.0.0.1:3773/"),
            "{got}"
        );
        assert!(got.contains("000|503) ;;"), "{got}");
    }

    #[test]
    fn project_cmd_quotes_the_name() {
        assert_eq!(
            project_cmd("sample-repo"),
            "~/.local/bin/t3 project add ~/work/'sample-repo' --title 'sample-repo'"
        );
    }

    #[test]
    fn parses_credential() {
        let out = r#"{"id":"p1","credential":"ABC-123","label":"kifune","scopes":[]}"#;
        assert_eq!(parse_credential(out).as_deref(), Some("ABC-123"));
        assert_eq!(parse_credential("not json"), None);
        assert_eq!(parse_credential(r#"{"credential":""}"#), None);
    }

    #[test]
    fn parses_project_line_from_the_probe_fixture() {
        let out = "Added project 79a4c413-0177-4715-8418-3b249c70ccc0 (sample-repo) at /home/user/work/sample-repo.\n\nPATH=/x\n";
        let (id, path) = parse_project(out).unwrap();
        assert_eq!(id, "79a4c413-0177-4715-8418-3b249c70ccc0");
        assert_eq!(path, "/home/user/work/sample-repo");
    }

    #[test]
    fn refuses_odd_project_lines() {
        assert_eq!(parse_project("nothing here"), None);
        assert_eq!(parse_project("Added project $(id) (x) at /p."), None);
    }

    #[test]
    fn version_check_reads_the_last_line() {
        assert!(installed_version_matches(
            "Installed\n\nt3 v0.1.13\n",
            "0.1.13"
        ));
        assert!(!installed_version_matches("t3 v0.1.12\n", "0.1.13"));
        assert!(!installed_version_matches("", "0.1.13"));
    }
}
