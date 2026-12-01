# kifune

kifune lets T3 Code agents run heavy work, such as test suites and builds, on
short-lived boat.dev sandboxes.

Not affiliated with or endorsed by T3 Code or boat.

## What it does

An agent in T3 Code calls the kifune MCP tool `boat_up`. kifune then does this:

1. It checks that the repo owner is in your `allowed_owners` list.
2. It creates a sandbox in your boat environment `kifune`.
3. It installs the same T3 Code version as your local T3 on the sandbox, and
   starts the T3 server there.
4. It hosts the T3 port, pairs with the server, and links the sandbox to your
   local T3 app as a linked environment.
5. It clones the repo from GitHub on the sandbox and adds it as a T3 project.
6. It returns `{sandboxId, environmentId, projectId, projectPath, url}`.

The agent passes `environmentId` and `projectId` as the `delegate_task` target.
The delegated thread runs on the sandbox, so your laptop keeps its RAM. When
the work stops, the reaper unlinks and deletes the sandbox. `boat_down` deletes
it at once.

If any step fails, kifune unlinks the sandbox, deletes it, and exits with the
name of the failed step.

The sandbox clones from GitHub, not from your disk. Push your changes first.

## Requirements

- The T3 Code desktop app, with Settings > Labs > Linked environments on.
- A boat.dev account on a paid plan or a trial.
- The GitHub CLI `gh`, signed in to the account that owns your repos.
- The boat CLI `boat`. Only `kifune init` uses it, to sign in and to create
  the boat environment and the API key.

## Install

Linux and macOS:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Kiriketsuki/kifune/releases/latest/download/kifune-installer.sh | sh
```

Windows (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Kiriketsuki/kifune/releases/latest/download/kifune-installer.ps1 | iex"
```

Release builds exist for `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`
and `aarch64-apple-darwin`.

Update an installed copy with `kifune self-update`. It downloads the newest
release for your platform, checks its SHA-256, and replaces the binary. On
Windows it renames the running binary to `kifune.old.exe` first, and deletes
that file on the next start.

### Build from source

kifune is one Rust binary crate. It needs stable Rust (edition 2024) and a C
compiler, because the `ring` crate compiles a small amount of C and assembly.
It needs no cmake and no nasm.

Linux and macOS: install `gcc` or `clang`, then run:

```sh
cargo build --release
```

The binary is at `target/release/kifune`.

Windows: MSVC is not required. Use the GNU host toolchain
(`x86_64-pc-windows-gnu`) and a MinGW `gcc` on `PATH`:

```sh
cargo build --release -j 2
```

The binary is at `target/release/kifune.exe`.

Checks:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Quickstart

1. Run `kifune init`.
2. Run `kifune doctor`.
3. Ask your agent to run the work on a boat sandbox.

`kifune init` asks a few questions and does the setup:

- boat: it signs you in with `boat login` if needed. It creates or reuses a
  boat environment named `kifune`. That environment has GitHub off, agent
  logins on, secrets off, boat credentials off, and inbound set to boat-only.
  Then it creates an API key with the `ci` preset, limited to that
  environment, with a 90-day TTL.
- GitHub: it sets `github_user` to your `gh` login, and `allowed_owners` to
  that login.
- T3: it finds the T3 CLI, checks its version, and checks that linked
  environments are on. If they are off, it prints the setting path and stops.
- MCP: it registers `kifune mcp` at user scope in Claude Code and in Codex,
  for each one it finds on `PATH`.
- Safety: it lists the risky defaults (a public T3 port and a full-access
  link) and asks before it writes them. It asks whether to sign `gh` in on
  the sandbox. The default is no.

Run `kifune init` again at any time. With the same inputs, it changes nothing,
creates no new key, and adds no second MCP entry.

For scripts, use `kifune init --non-interactive`. It takes the boat key from
`KIFUNE_BOAT_API_KEY` or from `--boat-api-key-stdin`, the GitHub account from
`--github-user`, and the owners from `--allow-owner` (repeat the flag for more
than one owner).

`kifune doctor` prints one line per check: PASS or FAIL. Each FAIL line ends
with `fix: <command>`, the exact command that fixes it. `kifune doctor --json`
prints `{"checks": [{"name", "status", "detail", "fix"}]}`.

### The agent flow

The agent sees four MCP tools: `boat_up`, `boat_list`, `boat_down` and
`boat_exec`.

```text
agent -> boat_up {"repo": "octo-user/sample-repo", "ref": "feature/1-faster-tests"}
      <- {"sandboxId": "bx_...", "environmentId": "...", "projectId": "...",
          "projectPath": "/home/user/work/sample-repo", "url": "https://..."}

agent -> delegate_task {target: {environmentId, projectId}, task: "Run cargo test"}
      <- the test output from the sandbox

agent -> boat_down {"sandbox_id": "bx_..."}    (or leave it to the reaper)
```

The same steps work from a shell:

```sh
kifune up --repo octo-user/sample-repo --ref feature/1-faster-tests
kifune list
kifune exec bx_... -- cargo test
kifune down bx_...
kifune down all
```

## Commands

| Command | What it does |
|---|---|
| `kifune init` | Set up boat, GitHub, T3 and the MCP entries |
| `kifune doctor [--json]` | Check the local setup |
| `kifune config show` | Print each config key, its value and its layer |
| `kifune up --repo <repo> [--ref <branch>]` | Start a sandbox and link it to T3 |
| `kifune down <id\|all>` | Unlink and delete one sandbox, or all of them |
| `kifune list [--json]` | Show the managed sandboxes with state, age, idle time and cost |
| `kifune reap` | Run one reaper pass |
| `kifune exec <id> -- <cmd...>` | Run a command on a sandbox |
| `kifune mcp` | Serve MCP over stdio, with the reaper every 60 s |
| `kifune self-update` | Replace the binary with the newest release |
| `kifune uninstall [--yes]` | Remove kifune setup from this machine |

`up`, `down`, `exec`, `list` and `mcp` refuse to run before `kifune init`.
The error message names `kifune init`.

A repo can be `owner/name`, `https://github.com/owner/name(.git)`, or
`git@github.com:owner/name.git`.

## Configuration

kifune reads each setting from four layers. The first layer that sets a key
wins:

1. Command-line flags.
2. `KIFUNE_*` environment variables, such as `KIFUNE_IDLE_MINUTES`.
3. The config file.
4. Built-in defaults.

`kifune config show` prints every key, its value, and the layer it came from.

### Config file location

| OS | Path |
|---|---|
| Linux | `$XDG_CONFIG_HOME/kifune/config.json`, default `~/.config/kifune/config.json` |
| macOS | `~/Library/Application Support/kifune/config.json` |
| Windows | `%APPDATA%\kifune\config.json` |

`KIFUNE_HOME` replaces the config directory. The state file goes to the
platform data directory, and `KIFUNE_HOME` replaces that directory too.

If an old `~/.kifune` directory exists, kifune moves it once to the new
location and prints the move. kifune also migrates a version 1 config file
to version 2.

`kifune init` writes `"$schema"` into the file. It points at
`config.schema.json` from this repo, so an editor can check the keys and
values as you type.

### Keys

| Key | Default | Allowed values |
|---|---|---|
| `version` | `2` | `2` |
| `allowed_owners` | none, set by `init` | A non-empty list of GitHub owners. Each matches `[A-Za-z0-9_.-]+` |
| `github_user` | none, set by `init` | One GitHub login that matches `[A-Za-z0-9_.-]+` |
| `gh_signin` | `false` | `true` signs `gh` in on the sandbox as `github_user` |
| `idle_minutes` | `10` | 1 to 1440 |
| `ttl_minutes` | `60` | 5 to 10080, and greater than `idle_minutes` |
| `sandbox_type` | `"default"` | `small`, `default`, `large`, `xlarge` |
| `environment` | `"kifune"` | A boat environment name. The API key from `init` works only for this environment |
| `t3_access` | `"full-access"` | `read-only`, `approval-required`, `auto-accept-edits`, `auto`, `full-access` |
| `base_snapshot` | `null` | A boat snapshot name to start each sandbox from |
| `api_base` | `"https://boat.dev/api/v1"` | An `https://` URL. Plain `http://` only for a loopback host |

An unknown key is an error, so a typo fails at once.

Example:

```json
{
  "version": 2,
  "allowed_owners": ["octo-user"],
  "github_user": "octo-user",
  "gh_signin": false,
  "idle_minutes": 10,
  "ttl_minutes": 60,
  "sandbox_type": "default",
  "environment": "kifune",
  "t3_access": "full-access",
  "base_snapshot": null,
  "api_base": "https://boat.dev/api/v1"
}
```

### The boat API key

kifune keeps the boat API key in the OS credential store, under service
`kifune` and account `boat-api-key`. If no store works, it writes the key to
a file with mode 600 in the config directory, and prints a warning.
`KIFUNE_BOAT_API_KEY` always wins over the store. `BOAT_API_KEY` is a
fallback.

### GitHub

kifune reads a GitHub token only for `github_user`, with
`gh auth token --user <github_user>`. It never uses the repo owner or the
active local `gh` account.

- With `gh_signin` false (the default), `gh` on the sandbox stays signed out.
  A public repo clones with no token. A private repo clones with the token in
  the env of one boat exec only, and no token stays in `.git/config`. During
  that clone, the token is also in the `git` process arguments.
- With `gh_signin` true, kifune signs `gh` in on the sandbox as
  `github_user` and sets the git identity to the GitHub noreply address.
  Agents on the sandbox can then commit, push and open PRs. kifune rolls back
  if `gh` signs in as a different account.

## Supported T3 versions

kifune supports T3 Code `>=0.1.13, <0.2.0`. Nightly builds of a version in
that range work too, for example `0.1.14-nightly.20261201.5530`. Two edge
rules apply:

- `0.1.13-nightly.*` is refused, because it comes before the tested stable
  build.
- `0.2.0-nightly.*` is refused. The upper limit compares only
  `major.minor.patch`.

The fixtures in `tests/fixtures/t3/` come from 0.1.13 and
0.1.14-nightly.20261201.5530. Their help text and JSON shapes match.

Version skew policy: kifune holds a supported T3 range in code. `kifune up`
and `kifune doctor` refuse a local T3 version outside that range, and the
message names the range. `up` installs the same T3 version on the sandbox as
the local T3. CI runs the T3 output parsers against fixtures from each
supported version.

## Security

kifune makes some trade-offs so that a delegated thread can run without a
human at the sandbox:

- The T3 port on the sandbox is public. A token-gated boat URL breaks T3
  linking. A 5-minute T3 pairing credential and T3 session auth protect the
  port.
- The link uses full access. A narrower mode stalls on approval prompts that
  no one sees.
- boat injects your Claude and Codex logins into the sandbox as real tokens.
  The paid boat credentials proxy avoids this. kifune does not turn it on.
- `gh` sign-in on the sandbox is off by default.
- The boat API key from `init` works only in one boat environment and expires
  after 90 days. kifune never sends it to the sandbox.
- The repo guard and one shell quoting helper stop command injection through
  repo names, refs and sandbox ids.
- One redaction helper masks boat keys, GitHub tokens, `_token=` values and
  pairing codes in errors, log lines, `kifune exec` output and MCP tool
  results.

`kifune init` lists the risky defaults and asks before it writes them. Read
[docs/threat-model.md](docs/threat-model.md) for the full threat model.

## Costs

boat bills each sandbox per second while it runs. Check the boat pricing page
for the current rates. On 2026-12-01, the `default` sandbox type cost about
$0.036 per hour.

Three limits stop a forgotten sandbox:

- The reaper deletes a sandbox after `idle_minutes` of no T3 thread activity
  (default 10). It deletes a sandbox that never ran a thread after 3 x
  `idle_minutes`.
- The reaper deletes any sandbox past `ttl_minutes` (default 60). It also
  deletes a sandbox with the label `kifune=1` that kifune does not track,
  after a 10-minute grace period.
- kifune creates each sandbox with a boat TTL of `ttl_minutes`, so boat stops
  it even when no reaper runs.

The reaper runs every 60 s inside `kifune mcp`, and once on each `kifune reap`.
It does not run when no MCP session is open. `kifune list` shows the cost of
each sandbox.

## Uninstall

```sh
kifune uninstall
```

After you confirm, it does this:

1. It removes the MCP entries that `kifune init` added.
2. If you are signed in to the boat CLI, it revokes the boat API key.
3. It deletes the key from the credential store.
4. It deletes the kifune config and state.

`kifune uninstall --yes` skips the confirmation. Delete the binary after that.

## Measured behaviour

These results come from live runs on 2026-12-01 with T3 Code 0.1.13 on both
ends and the boat sandbox type `default`.

### `kifune up` step timings

Each value is the step start, in seconds after `up` began, from the stderr
progress lines. These runs came before the `gh-login` step existed, so a
current run has one more step between `link` and `clone`.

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

The T3 install (5 to 8 s) and the server start (about 4 s) take most of the
time. A `base_snapshot` with T3 already installed can remove the install.

### End-to-end run

An orchestrator thread in T3 Code on Windows called `boat_up`. It delegated
`cargo test` to the sandbox, then called `boat_down`. `boat_up` took 24 s, the
remote `cargo test` took 18 s, and the whole run took 66 s. It cost $0.0006.
Afterwards, `boat list` showed no kifune sandbox and `t3 environment list`
showed no kifune link.

### Rollback

`kifune up --repo octo-user/sample-repo --ref no-such-branch-xyz` exited 1
with `step clone failed` and the git error "Remote branch no-such-branch-xyz
not found in upstream origin". Afterwards the state file was empty,
`boat list --json` showed no sandbox, and `t3 environment list --json` showed
no link.

### Reaper timing

With `{"idle_minutes": 1, "ttl_minutes": 10}`, a thread ended at 04:02:31 UTC
and the reaper deleted the sandbox at 04:03:42 UTC, with reason `idle`. That
is 1 min 11 s, within the target of `idle_minutes + 2` minutes. No reap ran
while the thread was busy.

### How the reaper reads T3 activity

The reaper runs `t3 thread list --json --project <path>` on the sandbox. The
output is a JSON array, newest thread first, and `[]` when there are no
threads. Fixtures: `tests/fixtures/t3/0.1.13/thread-list-*.json`.

- `status` is `running` while the agent works, `waiting` while it waits on a
  background task, and `completed` after the run.
- `pendingBackgroundTasks` is not empty while the agent waits on a task.
- `updatedAt` does not change during `waiting`, so it is not a liveness
  signal on its own.

The reaper counts a thread as busy when `status` is a busy value (including
`waiting`) or `pendingBackgroundTasks` is not empty. It counts an unknown
status as not busy. When no thread is busy, the latest `updatedAt` or
`createdAt` becomes the last busy time, so a run that starts and ends between
two reaper passes still counts as use.

### Agent CLIs on the sandbox

`claude` 2.1.333 and `codex` 0.172.0 were at `/usr/local/bin`. boat injected
`CLAUDE_CODE_OAUTH_TOKEN` and `OPENAI_API_KEY`. `t3 thread start` on the
sandbox needs `--provider claudeAgent --model <slug>`, because a new project
has no default model.

## License

MIT. See [LICENSE](LICENSE).
