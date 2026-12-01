# kifune

Offload heavy work from T3 Code to boat.dev sandboxes. Personal repos only.

See `docs/specs/done/kifune-spec.md`.

## Status: v1 in progress

All commands work, and the T9 live run on boat passed. T11 (Windows
install and an end-to-end run through a T3 orchestrator thread) and T12
(the vault rule) remain.

## Build

kifune is one Rust binary crate. It needs stable Rust (edition 2024) and a C
compiler, because the `ring` crate compiles a small amount of C and assembly.
kifune needs no cmake and no nasm.

### Windows (GNU toolchain)

MSVC is not required. Use the GNU host toolchain (`x86_64-pc-windows-gnu`)
and a MinGW `gcc` on `PATH`.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release -j 2
```

The binary lands at `target/release/kifune.exe`.

### Linux

Install `gcc` or `clang`, then build:

```sh
cargo build --release
```

The binary lands at `target/release/kifune`.

### Checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs the same three checks on Ubuntu and Windows.

## GitHub account

kifune uses one GitHub account, `github_user` in `~/.kifune/config.json`.
The default is `Kiriketsuki`. The value must match `[A-Za-z0-9_.-]+`.

- `up` reads the token with `gh auth token --user <github_user>`. It never
  uses the repo owner or the active local `gh` account.
- The `gh-login` step runs after `link` and before `clone`. It pipes the
  token from the exec `env` into `gh auth login --with-token`, then runs
  `gh auth setup-git` and `gh auth status`.
- The same step reads the login and id with `gh api user`. A login that
  differs from `github_user` (case-insensitive) fails the step, and `up`
  rolls back.
- The step sets `git config --global user.name <github_user>` and
  `user.email <id>+<login>@users.noreply.github.com`.
- `clone` uses `https://github.com/<owner>/<repo>.git` through the `gh`
  credential helper. The token never appears in a command string.

Agents on the sandbox can commit, push and open PRs as `github_user`. The
token stays in the sandbox `gh` config until boat deletes the sandbox. The
reaper deletes an idle sandbox within minutes. The user accepted this on
2026-12-01.

`kifune doctor` prints `PASS gh token <github_user>: present` or a FAIL
line. It also prints the active local `gh` account as an INFO line. That
line does not change the exit code.

## Measured behaviour (2026-12-01)

The T9 live run used the release binary on Windows, T3 v0.1.13 on both
ends, boat sandbox type `default`, and repo `Kiriketsuki/kifune`. The
reaper runs used `{"idle_minutes": 1, "ttl_minutes": 10}`.

### `kifune up` step timings

Each value is the step start in seconds since `up` began, from the stderr
progress lines.

| Step | Run 1 | Run 2 | Rollback run |
|---|---|---|---|
| create | 0.3 | 0.3 | 0.3 |
| wait-ready | 1.2 | 1.2 | 1.1 |
| install-t3 | 3.7 | 3.7 | 3.7 |
| settings | 11.4 | 9.3 | 9.0 |
| serve | 11.8 | 9.7 | 9.3 |
| host | 15.5 | 13.4 | 13.0 |
| pair | 16.3 | 14.0 | 13.5 |
| link | 17.8 | 15.2 | 14.6 |
| clone | 21.7 | 18.9 | 18.3 |
| project | 23.0 | 20.4 | (rollback at 19.3) |
| done | 24.4 | 21.7 | exit 1 at about 21 |

The T3 install (5 to 8 s) and the server start (about 4 s) take most of
the time. A base snapshot (spec Nice-to-Have) can remove the install.

### Open question results

| Question | Result |
|---|---|
| Token-gated host URL | Fails. `t3 environment link` drops the `?_token=` query. A `public: true` host works, and T3 pairing auth guards it. |
| Pairing scopes | The default scope set runs delegated threads. A narrower set is not tested. |
| Agent CLIs | `claude` 2.1.333 and `codex` 0.172.0 are at `/usr/local/bin`. boat injects `CLAUDE_CODE_OAUTH_TOKEN` and `OPENAI_API_KEY`. |
| Private clone | Worked in T9 with the local token passed only in the exec `env` and a token URL. Since the GitHub account pinning change, the `gh-login` step signs `gh` in and the clone uses a plain HTTPS URL. See "GitHub account". |
| Thread list shape | See below. |

### `t3 thread list --json --project <path>` shape

The output is a top-level JSON array, newest thread first. A project with
no threads prints `[]`. Fixtures: `tests/fixtures/t3/thread-list-*.json`.

| Field | Meaning |
|---|---|
| `threadId`, `projectId`, `title`, `link` | Identity. `link` holds the environment id, not a credential. |
| `status` | `running` while the agent works, `waiting` while it waits on a background task, `completed` after the run. No other values were seen. |
| `updatedAt`, `createdAt` | RFC 3339 with milliseconds. `updatedAt` froze for 40 s in `waiting`, so it is not a liveness signal. It equals the run end once the thread completes, and it did not change in the next 66 s of polls. |
| `pendingBackgroundTasks` | Array of `{taskId, kind, description, awaited}`. Not empty while the agent waits on a task. |
| `latestRunId`, `providerInstanceId`, `model`, `runtimeMode`, `settled`, `itemCount` | Run metadata. `settled` stayed `false` after `completed`. |

The reaper reads a thread as busy when `status` is a busy value (including
`waiting`) or `pendingBackgroundTasks` is not empty. It reads an unknown
status, such as a future `failed`, as not busy. When no thread is busy, the
latest `updatedAt` or `createdAt` becomes `last_busy_at`, so a run that
starts and ends between two reaper ticks still counts as use.

`t3 thread start` on the sandbox needs `--provider claudeAgent --model
<slug>`, because a new project has no default model.

### Reaper timing

| Binary | Thread end | Reap | Reason | Thread end to reap |
|---|---|---|---|---|
| Before the fix (80b197d) | 03:57:04 | 03:58:30 | `never-used` | 1 min 26 s |
| After the fix | 04:02:31 | 04:03:42 | `idle` | 1 min 11 s |

No reap ran while the thread was busy, so each run tested the sampling
miss. The old binary reaped only because 3 x `idle_minutes` was 3 min. With
the default of 10 min, it waits 30 min from creation. The fixed binary set
`ever_busy` and `last_busy_at` from `updatedAt` on the first tick after the
run, then reaped on the next tick. Both runs meet the target of
`idle_minutes + 2` min. Times are UTC.

### Rollback

`kifune up --repo Kiriketsuki/kifune --ref no-such-branch-xyz` exited 1 with
`step clone failed` and the git error "Remote branch no-such-branch-xyz not
found in upstream origin". Afterwards `state.json` was empty, `boat list
--json` showed no sandbox, and `t3 environment list --json` showed no
`box-node` link.

### Cost

`kifune list --json` reported `{"dollars": 0.0014, "seconds": 140}` for the
reaped sandbox: about $0.036 per hour on the `default` type. One full run
(up, a short delegated thread, idle reap) costs under $0.01.
