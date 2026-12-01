# Feature: kifune v1, offload heavy work from T3 Code to boat.dev

## Overview

**User Story**: As the owner of personal repos who runs T3 Code agents on a laptop, I want an orchestrator thread to start a boat.dev sandbox, link it as a T3 environment, and delegate heavy test runs to it, so that heavy work stops using local RAM and I pay only for the minutes it runs.

**Problem**: Local test suites and builds use most of the laptop RAM. One `go test -race ./...` left 2 GB free of 31. The current fix is a local governor that queues heavy jobs, which makes agents wait. T3 Code has no built-in boat.dev support.

**Out of Scope**:
- Any repo outside the allowed owners (default `octo-user`). No employer repos.
- Persistent dev boxes that sleep and wake. A later version can add them.
- GitHub Actions `runs-on: boat` CI.
- The T3 SSH remote-environment flow.
- Reuse of third-party integration code (trevize-dev/t3boat, paukraft/t3boat). These are reading material only.

---

## Success Condition

> This feature is complete when an orchestrator thread in T3 Code, on Windows, calls the kifune MCP tool `boat_up` for an `octo-user` repo, delegates a test run to the returned environment with `delegate_task`, gets the result back, and the sandbox and its T3 link are gone within `idle_minutes + 2` minutes with no manual step.

---

## Open Questions

| # | Question | Raised By | Resolved |
|:--|:---------|:----------|:---------|
| 1 | Does `t3 environment link` work through a token-gated `boat host` URL, or does it need a public URL? | spec author | [x] Probe 2026-12-01: token-gated FAILS. T3 drops the `?_token=` query and reports "answered, but not as a T3 Code environment this version understands". `public: true` works. kifune hosts port 3773 with `public: true, localhost: true`. T3 pairing auth and the short sandbox life protect it. |
| 2 | Which pairing scopes are enough for a linked environment that runs delegated threads? | spec author | [x] The default scope set works. A narrower set is not tested. v1 keeps the default set, and kifune links with `--access full-access` by default. A live run on 2026-12-01 showed that `auto-accept-edits` stalls a delegated thread on its first shell command, because the approval prompt has no viewer. The sandbox is disposable and holds no local secrets, so full access is safe there. |
| 3 | Are the Claude Code and Codex CLIs on the sandbox PATH by default, and does the boat credentials proxy sign them in? | spec author | [x] `claude` 2.1.333 and `codex` 0.172.0 are at `/usr/local/bin`. The boat env injects `CLAUDE_CODE_OAUTH_TOKEN` and `OPENAI_API_KEY` without the proxy. The proxy costs $1/day plus $1 per 1000 requests, so it stays off until the user decides. |
| 4 | How does the sandbox clone a private repo? | probe | [x] No GitHub account is connected to boat, and `gh` on the sandbox is not logged in. kifune reads the local token with `gh auth token --user <owner>`, passes it only in the exec `env` field, clones with `https://x-access-token:${KIFUNE_GH_TOKEN}@github.com/<o>/<r>.git`, then resets the remote URL. The probe found no token left in `.git`. |
| 5 | What JSON does `t3 thread list --json --project <id>` print on the sandbox? | probe | [x] T9 2026-12-01: a top-level array, `[]` for no threads. Each thread has `status` (`running`, `waiting` during a background task, `completed`), `updatedAt` and `createdAt` (RFC 3339), and `pendingBackgroundTasks`. `updatedAt` freezes during `waiting`, so busy comes from `status` and the task array. The latest `updatedAt` sets `last_busy_at` when no thread is busy. Fixtures: `tests/fixtures/t3/0.1.13/thread-list-*.json`. |

Probe facts and redacted boat responses: `tests/fixtures/boat/*.json`.

---

## Scope

### Must-Have
- **Repo guard**: `kifune up` refuses any repo whose GitHub owner is not in `allowed_owners`, before any boat or network call. Owner match is case-insensitive. Accepts `owner/name`, `https://github.com/owner/name(.git)`, and `git@github.com:owner/name.git`.
- **Up**: `kifune up --repo <repo> [--ref <branch>]` creates a sandbox, installs the same T3 version as the local CLI, starts the T3 server, exposes it, pairs, links it locally, clones the repo at `--ref` (default: the default branch), adds it as a T3 project, and prints one JSON object `{sandboxId, environmentId, projectId, projectPath, url}`. Exit code 0. The agent passes `environmentId` and `projectId` as `delegate_task` `target`. The sandbox clones from GitHub, so local changes must be pushed first.
- **Rollback**: if any `up` step fails, kifune unlinks (if linked) and deletes the sandbox, then exits non-zero with the failing step name and its stderr.
- **Down**: `kifune down <sandboxId|all>` unlinks the T3 environment, then deletes the sandbox, then removes it from state.
- **List**: `kifune list` prints the managed sandboxes with state, age, idle time, and cost.
- **Reaper**: `kifune reap` deletes sandboxes idle longer than `idle_minutes`, never-used sandboxes older than `3 x idle_minutes`, any sandbox past `ttl_minutes`, and sandboxes labelled `kifune=1` that state does not track. Order is always unlink, then delete.
- **MCP**: `kifune mcp` serves stdio MCP with tools `boat_up`, `boat_list`, `boat_down`, `boat_exec`. It runs the reaper every 60 s in a background thread.
- **Doctor**: `kifune doctor` checks the t3 CLI, its version, linked environments on, the boat key, and the boat account, and prints one line per check with PASS or FAIL.
- **Both OSes**: the same binary source builds and runs on Windows (GNU toolchain) and Linux. On Windows it finds `~/.t3/bin/t3.cmd`.

### Should-Have
- `boat_exec` and `kifune exec <id> -- <cmd>` run a command on a sandbox for debugging.
- An Agent rule file in the vault that tells agents when and how to offload.
- A CI workflow that runs fmt, clippy, and tests on Linux and Windows.

### Nice-to-Have
- A base snapshot name in config, to skip the T3 install on each start.
- Cost per sandbox in `kifune list` from the boat `include=cost` list option.

---

## Technical Plan

**Affected Components**: new repo `octo-user/kifune`, one Rust binary crate.

| Module | Job |
|---|---|
| `src/main.rs` | Argument parsing with `lexopt`, dispatch to commands |
| `src/config.rs` | Load `~/.kifune/config.json`, apply defaults |
| `src/guard.rs` | Parse a repo reference, check the owner against `allowed_owners` |
| `src/state.rs` | `~/.kifune/state.json`, atomic write (temp file, then rename) |
| `src/boat.rs` | `BoatApi` trait plus the `ureq` client for boat REST v1 |
| `src/t3.rs` | `T3Cli` trait plus the process wrapper for the local `t3` CLI |
| `src/bootstrap.rs` | The remote steps, run through `BoatApi::exec` and `write_file` |
| `src/commands/{up,down,list,reap,doctor,exec}.rs` | One file per command |
| `src/reaper.rs` | Pure decision function: which sandboxes to reap, and why |
| `src/mcp.rs` | Stdio JSON-RPC 2.0 MCP server, no async runtime |

**Data Model Changes**:
- `~/.kifune/config.json`: `{ allowed_owners: ["octo-user"], idle_minutes: 10, ttl_minutes: 60, sandbox_type: "default", environment: "kifune", t3_access: "full-access", base_snapshot: null, api_base: "https://boat.dev/api/v1" }`. Every field is optional. Missing fields take these defaults. `environment` must be `kifune`, because the scoped API key works only for that boat environment. `public_host` is removed, because the probe showed that only a public host works.
- `~/.kifune/state.json`: `{ version: 1, sandboxes: [{ sandbox_id, environment_id, repo, url, created_at, last_busy_at, ever_busy }] }`.
- boat labels on each sandbox: `kifune=1`, `kifune.repo=<owner>.<name>`.
- The boat API key comes from `BOAT_API_KEY`, else the file `~/.kifune/api-key`. It never goes in the repo, the vault, or logs.

**API Contracts** (boat REST v1, base `https://boat.dev/api/v1`, `Authorization: Bearer boat_...`):
- `POST /sandboxes`: `{type, ttlSeconds, labels, environment, hostedPorts?, from?}`. Returns 202 with `sandbox.state: provisioning`.
- `GET /sandboxes/{id}`: poll until `state` is `ready`, `idle` or `running`. `error` and `cancelled` are failures.
- `GET /sandboxes?label=kifune%3D1&include=cost`: list, paginate with `pageInfo.nextCursor`.
- `DELETE /sandboxes/{id}` with header `X-Ascii-Confirm-Delete: <id>`. Returns 202, asynchronous.
- `POST /sandboxes/{id}/commands`: `{command, cwd?, env?, timeoutSeconds (max 600), detached?}`. Sync reply has `exitCode`, `stdout`, `stderr`, `timedOut`.
- `PUT /sandboxes/{id}/files`: `{path, content, encoding}`. Path under `/home/user` or `/tmp`.
- `POST /sandboxes/{id}/host`: `{port, public, localhost}`. Returns `url` (with `?_token=` when private).
- Errors use `{ok:false, code, message, status}`. 429 carries `Retry-After`. 409 `sandbox_starting` is retryable.

Local T3 CLI (v0.1.13):
- `t3 --version` prints `t3 vX.Y.Z`.
- `t3 environment link <url> --pairing-code <code> --access <mode>`, `t3 environment list --json`, `t3 environment unlink <id>`.

Remote T3 on the sandbox:
- Install: `curl -fsSL https://t3.codes/install.sh | T3CODE_VERSION=<x.y.z> sh`. The binary lands at `~/.local/bin/t3`.
- Turn on links: write `{"linkedEnvironmentsEnabled": true}` to `~/.t3/userdata/settings.json`.
- Serve: `t3 serve --host 127.0.0.1 --port 3773`, detached.
- Pair: `t3 auth pairing create --json --ttl 5m --label kifune [--scope ...]`.
- Project: `t3 project add <path> --title <name>`.
- Activity: `t3 thread list --json`, run by the reaper through exec.

MCP: stdio transport, newline-delimited JSON-RPC 2.0. Nothing but MCP messages goes to stdout. Logs go to stderr. Two protocol revisions are supported:
- `2025-11-25`: `initialize` handshake, then `notifications/initialized`, `tools/list`, `tools/call`, `ping`. If the client asks for an unsupported version, the server answers with its latest supported version.
- `2026-07-28`: no handshake. Each request carries its version in `_meta`. An unsupported version gets error `-32022` with `data: {supported, requested}`. The T8 worker reads the 2026-07-28 spec for the discovery method and the exact `_meta` key.
Domain failures return a tool result with `isError: true`. JSON-RPC errors are only for protocol faults (bad JSON, unknown method, unknown tool).

Remote shell safety: boat exec runs a shell string. Owner and repo names must match `^[A-Za-z0-9_.-]+$`, and every value placed in a remote shell string is single-quoted by one helper.

Create safety: `POST /sandboxes` sends `Idempotency-Key`, and a retry reuses the same key. Exec is never retried after a response that may mean it ran.

State safety: the CLI and the MCP reaper thread both write `state.json`. A lock file (`state.lock`, created with create-new semantics, stale after 60 s) serialises writers.

**Dependencies**: `ureq` (rustls with the `ring` provider, no cmake), `serde`, `serde_json`, `lexopt`. Dev only: a mock `BoatApi` and `T3Cli`. No tokio. No `toml` (config is JSON).

**Risks**:
| Risk | Likelihood | Mitigation |
|:-----|:-----------|:-----------|
| The token-gated host URL breaks T3 link traffic | Medium | T9 tests it. Fallback to `public: true`, guarded by T3 pairing auth and a short TTL |
| A crash leaves a paid sandbox running | Medium | boat `ttlSeconds` auto-stop is the backstop. The reaper deletes untracked `kifune=1` sandboxes |
| T3 versions differ between ends | Medium | Install pins `T3CODE_VERSION` to the local version. Doctor reports a mismatch |
| Windows `.cmd` launch quirks | Low | Rust `Command` runs `.cmd` through cmd.exe. A test covers CLI discovery |
| The API key leaks into logs or MCP output | Low | One redaction helper for every error string. A test checks that `boat_` keys never print |
| An agent offloads an employer repo | Low | The guard refuses before any call. The boat env repo allowlist is a second layer |

---

## Acceptance Scenarios

```gherkin
Feature: kifune v1
  As the owner of personal repos
  I want T3 orchestrator threads to offload heavy work to boat sandboxes
  So that local RAM stays free and I pay per minute

  Background:
    Given a valid boat API key
    And the local t3 CLI with linked environments on
    And allowed_owners is ["octo-user"]

  Rule: Only allowed owners reach boat

    Scenario: Allowed repo starts a sandbox
      When I run "kifune up --repo octo-user/sample-repo"
      Then the exit code is 0
      And stdout is one JSON object with sandboxId, environmentId, projectPath and url
      And "t3 environment list --json" contains environmentId

    Scenario Outline: Refused repo makes no boat call
      When I run "kifune up --repo <repo>"
      Then the exit code is 2
      And stderr names the owner and the allowed owners
      And the mock boat API received 0 requests

      Examples:
        | repo                                             |
        | other-user/other-repo                            |
        | https://github.com/someone-else/x.git            |
        | git@github.com:other-user/thing.git              |

    Scenario Outline: Owner match ignores case and URL form
      When the guard checks "<repo>"
      Then it allows it

      Examples:
        | repo                                          |
        | Octo-User/sample-repo                         |
        | https://github.com/OCTO-USER/sample-repo.git  |
        | git@github.com:octo-user/sample-repo.git      |

  Rule: A failed up leaves nothing behind

    Scenario: Bootstrap step fails
      Given the T3 install command exits 1 with stderr "boom"
      When I run "kifune up --repo octo-user/sample-repo"
      Then the exit code is 1
      And stderr names the step "install-t3" and contains "boom"
      And the sandbox received a DELETE with the confirm header
      And state.json has no entry for it

  Rule: Idle sandboxes die without a human

    Scenario: Idle sandbox is reaped
      Given a tracked sandbox whose last busy time is idle_minutes + 1 ago
      When the reaper runs
      Then it unlinks the environment first
      And then it deletes the sandbox
      And state.json has no entry for it

    Scenario: Busy sandbox is kept
      Given a tracked sandbox with a thread in state "running"
      When the reaper runs
      Then it keeps the sandbox
      And it sets last_busy_at to now

    Scenario: Orphan sandbox is reaped
      Given boat lists a sandbox labelled kifune=1 that state does not track
      When the reaper runs
      Then it deletes that sandbox

  Rule: MCP exposes the same operations

    Scenario: Tool list
      When an MCP client sends initialize, then tools/list
      Then the reply lists boat_up, boat_list, boat_down and boat_exec with JSON input schemas

    Scenario: Tool error is a result, not a protocol error
      When an MCP client calls boat_up with repo "other-user/x"
      Then the reply is a result with isError true and the guard message

  Rule: Secrets stay secret

    Scenario: API key never prints
      Given BOAT_API_KEY is a fake key of 32 characters after the "boat_" prefix
      When any command fails with an HTTP error
      Then no output stream contains the fake key
      And the tool names boat_up, boat_list, boat_down and boat_exec still print unmasked
```

---

## Task Breakdown

| ID  | Task | Priority | Dependencies | Status |
|:----|:-----|:---------|:-------------|:-------|
| T1  | Scaffold the crate: Cargo.toml (pinned deps, release profile for size), module stubs, README, .gitignore, CI workflow (fmt, clippy, test on ubuntu and windows) | High | None | done |
| T2  | `config.rs` and `guard.rs` with unit tests (the guard scenario outlines) | High | T1 | done |
| T3  | `state.rs` with atomic write and unit tests | High | T1 | done |
| T4  | `boat.rs`: `BoatApi` trait, ureq client, error envelope, retry on 429 and `sandbox_starting`, key redaction, unit tests with a mock HTTP layer | High | T1 | done |
| T5  | `t3.rs`: `T3Cli` trait, CLI discovery (Windows `.cmd`, Linux PATH and `~/.t3/bin`), version, link, list, unlink, unit tests | High | T1 | done |
| T6  | `bootstrap.rs` and `commands/up.rs`, `down.rs`, `exec.rs` with rollback, tests against the mocks | High | T2, T3, T4, T5 | done |
| T7  | `reaper.rs` decision function, `commands/reap.rs`, `list.rs`, `doctor.rs`, tests | High | T6 | done |
| T8  | `mcp.rs` stdio server, background reaper thread, framing tests | High | T7 | done |
| T9  | Live run on boat: settle Open Questions 1 to 3, fix what breaks, record the results in the README | High | T8 | done |
| T10 | boat account guard: dedicated `kifune` boat environment (GitHub and agent logins in, secrets and boat credentials out, inbound boat-only), scoped `ci` API key for that environment at `~/.kifune/api-key`. The credentials proxy stays off (cost, user decision) | High | None | done |
| T11 | Install on Windows, register the MCP with Claude Code user scope, end-to-end run through a T3 orchestrator thread | High | T9, T10 | done |
| T12 | Vault rule `boat-offload.md` and one pointer line in `arch-linux.md` | Med | T11 | done |

---

## Exit Criteria

- [x] `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` pass on Windows and in CI on Linux and Windows
- [x] Every Gherkin scenario above has a matching test, or a recorded live check for the live-only ones
- [x] One live end-to-end run through a T3 orchestrator thread on Windows passed, with the delegated test output returned. Passed 2026-12-01: boat_up 24 s, remote `cargo test` 18 s, boat_down, total 66 s, cost $0.0006.
- [x] After that run, `boat list` shows no kifune sandbox and `t3 environment list` shows no kifune link. Verified 2026-12-01 after the run.
- [x] The release binary is under 5 MB. It is 1.8 MB.
- [x] `rg -n "boat_[A-Za-z0-9]{8,}"` over the repo finds no key

---

## References

- Research and design: this session's /reframe and /brainstorm output, and `docs/specs/done/kifune-brief.md`
- boat API: https://docs.boat.dev/api/v1.md, https://docs.boat.dev/hosting.md
- T3 Code: https://raw.githubusercontent.com/pingdotgg/t3code/main/docs/user/remote-access.md, https://t3.codes/install.sh
- MCP: https://modelcontextprotocol.io/specification

---

## Addendum 2026-12-01: GitHub account pinning

**Decision**: kifune uses one GitHub account, the config field `github_user` (default `octo-user`, same name rule as `allowed_owners`). Every token read uses it, never the repo owner and never the active local `gh` account. kifune signs `gh` in on the sandbox, so agents there can commit, push and open PRs as that account. The token stays on the sandbox until boat deletes it, which happens within minutes. The user accepted this.

**Step**: `gh-login` runs after `link` and before `clone`.

1. It pipes `KIFUNE_GH_TOKEN` from the exec `env` into `gh auth login --hostname github.com --with-token`, then runs `gh auth setup-git` and `gh auth status`.
2. It reads the login and id with `gh api user`. A login that differs from `github_user` (case-insensitive) fails the step, and `up` rolls back.
3. It sets `git config --global user.name <github_user>` and `user.email <id>+<login>@users.noreply.github.com`.

`clone` now uses `https://github.com/<o>/<r>.git` through the `gh` credential helper. The `x-access-token` URL and the remote URL reset are gone. No command string holds the token. `redact` also masks GitHub tokens (`gho_`, `ghp_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_` plus at least 20 characters of `[A-Za-z0-9_]`). `doctor` checks the token of `github_user` and prints the active local `gh` account as information only. The MCP server instructions tell agents that `gh` and git on the sandbox are signed in as `github_user`.
