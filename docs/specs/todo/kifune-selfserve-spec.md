# Feature: kifune self-serve release

## Overview

**User Story**: As a developer who uses T3 Code and has a boat.dev account, I want to install kifune with one command and set it up with `kifune init`, so that my agents can offload heavy work to my own boat sandboxes without me reading the source.

**Problem**: kifune v1 works for one person only. The defaults name one GitHub account. Setup was manual: a hand-made boat environment, a hand-made scoped key in a plain file, and a hand-run `claude mcp add`. The repo is private, has no license, and ships no binaries. A stranger cannot install or configure it.

**Out of Scope**:
- A hosted or team kifune (multi-tenancy).
- "Sign in with boat" OAuth for other products.
- Persistent sleeping dev boxes. GitHub `runs-on: boat` CI.
- New offload features. This release changes setup, config, packaging and safety only.

---

## Success Condition

> This feature is complete when a scripted clean-room run inside a fresh boat sandbox (clean Ubuntu, no Rust, no kifune) installs kifune from the public release installer, runs `kifune init --non-interactive`, `kifune doctor`, `kifune up --repo <public test repo>` and `kifune down`, and passes 3 out of 3 times.

---

## User decisions (2026-12-01)

| Decision | Value |
|---|---|
| Merge PR #2 | Done, squash `e7ccdb0`. Merges in this repo are the agent's call on green CI |
| License | MIT |
| Repo visibility | Private while building. Public at the release, after the clean-room run and the open-source audit pass |
| gh sign-in on the sandbox | Off by default for new users (opt-in during `init`) |
| Open source | The repo must be open-sourceable: no personal data in files or in reachable git history |

---

## Built-in identity found before any change (2026-12-01, `main` at `e7ccdb0`)

Production code:
- `src/config.rs:50-51`: defaults `allowed_owners: ["Kiriketsuki"]` and `github_user: "Kiriketsuki"`.

Test data and docs (not behaviour, but must be neutral before the repo goes public):
- `src/**` test modules use `Kiriketsuki/kifune` as sample input (`config.rs`, `doctor.rs`, `bootstrap/remote.rs`, `github.rs`, `list.rs`, `guard.rs`, `main.rs`, `state.rs`). `doctor.rs:258,275` names a second, work GitHub account.
- `tests/*.rs`: about 90 sample uses (guard 42, bootstrap_up 34, t3_parse 7, others 1 to 2).
- `tests/fixtures/boat/get-ready.json`, `exec-clone-token.json`: account name, account id and creator name from a real boat reply.
- `tests/t3_parse.rs` and docs: `C:\Users\<user>` paths from a real `t3.cmd`.
- `docs/probe-2026-12-01.md`, `docs/specs/done/*.md`: account names, a boat environment id, Windows paths.
- Git history: the squash commit `e7ccdb0` and PR #2's commits contain the same data.

---

## Open Questions

| # | Question | Raised By | Resolved |
|:--|:---------|:----------|:---------|
| 1 | Credential store: does the `keyring` crate build on the Windows GNU toolchain and on Linux without a C library such as libdbus, and is it reliable in a headless sandbox? | spec | [x] T4: keyring-core with the native Windows and macOS stores. Linux uses a mode-600 file, with no C library |
| 2 | JSON Schema: hand-written file or generated with `schemars`? | spec | [x] T2: hand-written `config.schema.json`, with a test that checks it matches the struct |
| 3 | Self-update on Windows while an MCP session holds the exe: does rename-then-replace work? | spec | [x] T8: yes. Rename to `kifune.old.exe`, then replace. A test holds the old exe in a second process |
| 4 | Which T3 versions does kifune support? Only 0.1.13 stable exists now, and 0.1.14 nightlies exist | spec | [x] T6: `>=0.1.13, <0.2.0`, nightlies included, with fixtures for 0.1.13 and 0.1.14-nightly.20261201.5530 |
| 5 | Git history holds personal data. Rewrite `main` history, or publish a fresh squashed history? | spec | [x] T11: the user chose a fresh repo with the same name. The old repo was renamed and archived, and the history was rewritten with `git filter-repo` |

---

## Scope

### Must-Have
- **No built-in identity**: a case-insensitive search of `src/` for the maintainer handle, user names and boat environment id finds nothing. `up`, `down`, `exec`, `list` and `mcp` refuse to run without a config written by `init`, and the message names `kifune init`.
- **`kifune init`**: interactive by default, `--non-interactive` for scripts.
  - boat: use the API key from `KIFUNE_BOAT_API_KEY` or `--boat-api-key-stdin` when given. Otherwise drive the boat CLI: `boat login` (browser) if not signed in, `boat env new/set` to create or reuse an environment named `kifune` with GitHub off, agent logins on, secrets off, boat credentials off, inbound boat-only, then `boat api-key create kifune-<host> --preset ci --ttl 90d --env <id> --json`.
  - GitHub: `github_user` from `--github-user`, else `gh api user --jq .login`. `allowed_owners` from `--allow-owner` (repeatable), else `[github_user]`.
  - T3: find the CLI, check the version is in the supported range, check linked environments are on. If off, print the exact setting path and stop.
  - MCP: register `kifune mcp` at user scope in each client found on PATH: Claude Code (`claude mcp add kifune --scope user -- <exe> mcp`) and Codex (`codex mcp add kifune -- <exe> mcp`). Skip a client that already has the same entry.
  - Safety: print a plain summary of the risky defaults (public T3 port, full-access link) and ask before it writes them. Ask for the gh sign-in opt-in (default no).
  - Idempotent: a second run with the same inputs leaves the config file byte-for-byte the same, mints no new key, and adds no MCP entry.
- **Layered config**: precedence is flags, then `KIFUNE_*` env vars, then the config file, then defaults. File at the platform config dir: `$XDG_CONFIG_HOME/kifune/config.json` (default `~/.config/kifune`) on Linux, `~/Library/Application Support/kifune/` on macOS, `%APPDATA%\kifune\` on Windows. `KIFUNE_HOME` overrides the dir. A legacy `~/.kifune` is migrated once, and the move is printed. The state file goes to the platform data dir, and the same override and migration apply. `kifune config show` prints each key, its value and its layer. `config.schema.json` ships in the repo, and `init` writes `"$schema"` into the file. The file holds `"version": 2`, and version 1 files are migrated.
- **Secrets**: the boat key goes into the OS credential store under service `kifune`, account `boat-api-key`. If no store works, it goes into a mode-600 file in the config dir, with a warning. `KIFUNE_BOAT_API_KEY` always wins. `BOAT_API_KEY` stays as a fallback.
- **gh sign-in opt-in**: config `gh_signin: bool`, default false. When false, the clone uses the v1 forwarded-token method (token in exec env only) for private repos, and no token for public repos, and `gh` on the sandbox stays signed out.
- **Threat model**: `docs/threat-model.md` covers the public T3 port, pairing, the full-access link, the gh token on the sandbox, the boat key scope, and what a compromised sandbox can reach.
- **Version skew policy**: a supported T3 range in code and in the README. `doctor` and `up` refuse a version outside it, and the message names the range. CI runs the parsers against fixtures from each supported version.
- **doctor**: every FAIL line ends with `fix: <exact command>`. `doctor --json` prints `{checks:[{name,status,detail,fix}]}`.
- **Self-update and uninstall**: `kifune self-update` downloads the newest release for this platform, checks its SHA-256, and replaces the exe. On Windows it renames the running exe to `kifune.old.exe` first and deletes it on the next start. `kifune uninstall` removes the MCP entries it added, revokes the boat key (boat CLI, if signed in) and deletes it from the store, and deletes config and state, after a confirmation (`--yes` skips it).
- **Distribution**: dist releases for `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`, with shell and powershell installers, on a `v*` tag. CI adds `macos-latest`.
- **Open source**: `LICENSE` (MIT), and the README carries the line "Not affiliated with or endorsed by T3 Code or boat", plus install, quickstart, config, security and uninstall sections. All test data, fixtures and docs use neutral sample names (`octo-user/sample-repo` and similar).

### Should-Have
- `kifune init --print-plan` shows what it would do without doing it.
- `doctor` warns 14 days before the boat key expires.

### Nice-to-Have
- A Homebrew tap.

---

## Technical Plan

**Affected Components**: `src/config.rs` (layers, version 2, migration), new `src/paths.rs` (platform dirs), new `src/secrets.rs`, new `src/commands/{init,config_show,self_update,uninstall}.rs`, new `src/clients.rs` (MCP client registration), `src/commands/doctor.rs`, `src/t3/*` (version range), `src/bootstrap/*` (gh opt-in), `src/main.rs`, `Cargo.toml` (dist metadata, any new deps), `.github/workflows/{ci,release}.yml`, `docs/threat-model.md`, `README.md`, `LICENSE`, `config.schema.json`, `scripts/cleanroom.sh`.

**Data Model Changes**:
- Config v2: `{ "$schema", version: 2, allowed_owners, github_user, gh_signin, idle_minutes, ttl_minutes, sandbox_type, environment, t3_access, base_snapshot, api_base }`. `allowed_owners` and `github_user` have no defaults. `init` writes them.
- The key leaves the config dir unless the store fails.

**Dependencies**: any new crate must build on the Windows GNU toolchain with no MSVC and no cmake, and the release binary stays under 5 MB. Candidates: `keyring` (T4 decides). `directories` is not needed: the three platform rules are short enough to hand-write.

**Risks**:
| Risk | Likelihood | Mitigation |
|:-----|:-----------|:-----------|
| The keyring crate pulls in libdbus or fails headless on Linux | Medium | T4 prototypes it. File fallback |
| Self-update on Windows fails while the exe is locked | Medium | Rename-then-replace. Live test in T8 |
| Personal data stays reachable in git history after going public | Medium | T11 audit. A history rewrite needs the user's go |
| The clean-room run needs a T3 server in the sandbox | Certain | The harness installs T3 and runs `t3 serve` there, then turns on linked environments |
| The release installer needs public assets | Certain | Pre-flight the harness with a locally built binary while private. The final 3 of 3 runs after the release goes public |

---

## Acceptance Scenarios

```gherkin
Feature: kifune self-serve release

  Rule: No built-in identity

    Scenario: up without init
      Given no kifune config exists
      When I run "kifune up --repo octo-user/sample-repo"
      Then the exit code is 2
      And stderr contains "kifune init"
      And no boat request is made

  Rule: init is idempotent

    Scenario: second init changes nothing
      Given "kifune init --non-interactive" succeeded once
      When I run it again with the same inputs
      Then the config file is byte-for-byte the same
      And no new boat key is created
      And no second MCP entry is added

  Rule: Layered config

    Scenario Outline: precedence
      Given the file sets idle_minutes to 10
      And KIFUNE_IDLE_MINUTES is <env>
      When I run "kifune config show" with flag <flag>
      Then idle_minutes is <value> from layer <layer>

      Examples:
        | env | flag | value | layer   |
        |     |      | 10    | file    |
        | 20  |      | 20    | env     |
        | 20  | 30   | 30    | flag    |

  Rule: gh sign-in is opt-in

    Scenario: default up leaves gh signed out
      Given gh_signin is false
      When up runs for a private repo
      Then no exec runs "gh auth login"
      And the clone gets the token only through the exec env

  Rule: Version skew

    Scenario: unsupported T3 version
      Given the local t3 reports version 0.0.9
      When I run "kifune up --repo octo-user/sample-repo"
      Then the exit code is 1
      And stderr names the supported T3 range

  Rule: doctor tells the fix

    Scenario: missing key
      Given no boat key in any layer or store
      When I run "kifune doctor --json"
      Then the "api key" check has status FAIL and fix "kifune init"

  Rule: uninstall cleans up

    Scenario: uninstall
      When I run "kifune uninstall --yes"
      Then "claude mcp get kifune" fails
      And the boat key is revoked
      And the config dir does not exist
```

---

## Task Breakdown

| ID  | Task | Priority | Dependencies | Status |
|:----|:-----|:---------|:-------------|:-------|
| T1  | Neutral test data: replace every personal name, account, id and path in `src` test modules, `tests/*.rs` and `tests/fixtures/**` with neutral samples. Scrub `docs/probe-2026-12-01.md` and `docs/specs/done/*`. No behaviour change | High | None | done |
| T2  | Config v2: `paths.rs` platform dirs, `KIFUNE_HOME`, legacy `~/.kifune` migration, layered loading with source tracking, no identity defaults, `config show`, `config.schema.json` (prototype hand-written vs `schemars`), v1 to v2 migration, `up`/`down`/`exec`/`list`/`mcp` refuse without init | High | T1 | done |
| T3  | gh sign-in opt-in in bootstrap (`gh_signin`), with the v1 token-in-env clone path when off | High | T2 | done |
| T4  | `secrets.rs`: prototype `keyring` on Windows GNU and Linux, then implement store plus file fallback plus env override | High | T1 | done |
| T5  | `docs/threat-model.md`, `LICENSE` (MIT), README rewrite (install, quickstart, config, security, uninstall, disclaimer, version skew) | High | None | done |
| T6  | Version skew: capture T3 fixtures from 0.1.13 and the newest 0.1.14 nightly on a boat sandbox, set the range, enforce it in `doctor` and `up`, parser tests per version | High | T1 | done |
| T7  | `init` and `clients.rs` (MCP registration for Claude Code and Codex), interactive and `--non-interactive`, idempotency test | High | T2, T3, T4, T6 | done |
| T8  | doctor `fix:` lines and `--json`. `self-update` (rename on Windows, SHA-256 check), `uninstall` | High | T7 | done |
| T9  | dist setup and release workflow, CI adds macOS | High | T2 | done |
| T10 | `scripts/cleanroom.sh`: fresh boat sandbox, install from an installer URL or a local binary, init non-interactive, doctor, up, down, timing. Pre-flight with a local Linux binary | High | T7, T8 | done |
| T11 | Open-source audit of files and reachable history. Propose the history plan to the user | High | T1, T5 | done |
| T12 | Release: tag, public flip (after T10 pre-flight and T11 pass), clean-room 3 of 3 against the public installer, reinstall on the maintainer Windows and Linux machines, uninstall check | High | T9, T10, T11 | pending |

---

## Exit Criteria

- [ ] The clean-room run passes 3 out of 3, with the time to first success recorded
- [ ] A case-insensitive search of `src/` for the maintainer handle, user names and boat environment id finds nothing
- [ ] CI is green on ubuntu-latest, windows-latest and macos-latest
- [ ] A second `init` leaves the config file byte-for-byte the same
- [ ] After `uninstall`, `claude mcp get kifune` fails and the key is gone from `boat api-key list`
- [ ] No key or token in the repo, logs or test output: grep for `boat_`, `gho_`, `ghp_`, `github_pat_` with real-length tails finds nothing
- [ ] Every Must-Have scenario has a test or a recorded live check

---

## References

- Prior spec: `docs/specs/done/kifune-spec.md`
- Terms and sources: this session's /reframe (12factor config, Cargo hierarchical config, XDG basedir, gh credential store, boat key scopes, dist installers, brew doctor, version skew, JSON Schema, Claude Code MCP scopes)
