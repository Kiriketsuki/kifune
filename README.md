<picture>
  <source srcset="assets/brand/banner.svg" type="image/svg+xml">
  <img src="assets/brand/banner.gif" width="100%" alt="A pixel-art wooden boat links to a sandbox cloud, runs one job, and the cloud dissolves.">
</picture>

<h1 align="center"><img src="assets/brand/mark.svg" width="48" height="48" alt=""> kifune</h1>

<p align="center">
  <b>Send one heavy job from a T3 Code agent to a throwaway boat.dev sandbox.</b><br>
  The sandbox links in about 20 s and deletes itself when the work stops.
</p>

<p align="center">
  <a href="https://github.com/Kiriketsuki/kifune/releases/latest"><img src="https://img.shields.io/github/v/release/Kiriketsuki/kifune" alt="Latest release"></a>
  <a href="https://github.com/Kiriketsuki/kifune/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Kiriketsuki/kifune/ci.yml?branch=main&label=CI" alt="CI status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-555" alt="Windows, Linux and macOS">
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#quickstart">Quickstart</a> · <a href="#how-it-works">How it works</a> · <a href="docs/threat-model.md">Threat model</a>
</p>

## Install

You need the [T3 Code](https://t3.codes) desktop app with Linked environments
on, and a [boat.dev](https://boat.dev) account on a paid plan or a trial. See
[Requirements](#requirements).

Linux and macOS:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Kiriketsuki/kifune/releases/latest/download/kifune-installer.sh | sh
```

Windows (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Kiriketsuki/kifune/releases/latest/download/kifune-installer.ps1 | iex"
```

## Quickstart

```sh
kifune init     # set up the boat key, GitHub, T3 and the MCP entries
kifune doctor   # one line per check, with the fix command for each problem
```

Then ask your agent: *"Run `cargo test` on a boat sandbox."*

On a machine without the boat CLI, such as a headless or remote one, run
plain `kifune init` too. It asks for the boat API key with a hidden prompt.
Paste the key and press Enter.

kifune works only on repos whose owner is in `allowed_owners`. The default is
your own GitHub login. An owner in `explicit_owners` works only when you ask
for it in that request. See [Explicit owners](#explicit-owners).

## See it run

<p align="center">
  <img src="assets/demo/demo.svg" width="800" alt="Terminal demo: kifune up starts a boat.dev sandbox for octocat/Hello-World in 20.8 s, kifune exec lists the README on it, kifune down deletes it, and kifune list shows no sandboxes.">
</p>
<p align="center"><sub>A real run of kifune v0.1.0 on 2026-12-01. Waits over 2 s are trimmed to 2 s. The real <code>kifune up</code> took 20.8 s.</sub></p>

Measured on 2026-12-01: six `kifune up` runs linked a sandbox in 15.9 to
24.4 s. One full agent run, with `cargo test` on the sandbox, took 66 s and
cost $0.0006. See [Measured behaviour](#measured-behaviour).

## How it works

```mermaid
sequenceDiagram
    participant A as Agent in T3 Code
    participant K as kifune
    participant B as boat.dev sandbox
    participant T as Local T3 app
    A->>K: boat_up {repo, ref}
    K->>B: create sandbox, install T3, start the server
    K->>T: pair and link the sandbox
    K->>B: clone the repo, add a T3 project
    K-->>A: {environmentId, projectId}
    A->>T: delegate_task {target: environmentId, projectId}
    T->>B: the thread runs on the sandbox
    B-->>A: the result
    loop every 60 s
        K->>B: the reaper reads thread activity
    end
    K->>T: unlink after 10 idle minutes
    K->>B: delete the sandbox
```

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

## Features

<table>
  <tr>
    <td width="48"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/icons/build/dark/sandbox.svg"><img src="assets/icons/build/light/sandbox.svg" width="32" height="32" alt=""></picture></td>
    <td><b>One sandbox per job.</b> <code>boat_up</code> creates a new boat.dev sandbox with the same T3 version as yours.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="assets/icons/build/dark/link.svg"><img src="assets/icons/build/light/link.svg" width="32" height="32" alt=""></picture></td>
    <td><b>Linked to T3.</b> The sandbox shows up as a linked environment, so <code>delegate_task</code> runs a thread there.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="assets/icons/build/dark/idle-timer.svg"><img src="assets/icons/build/light/idle-timer.svg" width="32" height="32" alt=""></picture></td>
    <td><b>Deletes itself.</b> The reaper deletes a sandbox after 10 idle minutes. boat stops it at the TTL even when no reaper runs.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="assets/icons/build/dark/allowlist.svg"><img src="assets/icons/build/light/allowlist.svg" width="32" height="32" alt=""></picture></td>
    <td><b>Owner allowlist.</b> kifune refuses a repo whose owner is not in <code>allowed_owners</code>. The default is your GitHub login.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="assets/icons/build/dark/install.svg"><img src="assets/icons/build/light/install.svg" width="32" height="32" alt=""></picture></td>
    <td><b>One-line install.</b> Release builds for Windows, Linux and macOS. <code>kifune self-update</code> checks the SHA-256 of each new release.</td>
  </tr>
  <tr>
    <td><picture><source media="(prefers-color-scheme: dark)" srcset="assets/icons/build/dark/doctor.svg"><img src="assets/icons/build/light/doctor.svg" width="32" height="32" alt=""></picture></td>
    <td><b>A doctor that names the fix.</b> <code>kifune doctor</code> prints one line per check. Each failure ends with the exact command that fixes it.</td>
  </tr>
</table>

## Compared with t3boat

Two other projects connect T3 Code to boat.dev. Each row uses only what that
project's README states on 2026-12-01.

| Project | What it is | Machine life | Install |
|---|---|---|---|
| kifune | A Rust CLI and MCP server for agents | One sandbox per job. Deleted after 10 idle minutes or at the TTL | Prebuilt binary for Windows, Linux and macOS |
| [paukraft/t3boat](https://github.com/paukraft/t3boat) | A menu bar app for "Auto-sleeping T3 Code remote machines" | Long-lived machines that sleep when idle and wake on a message | "No prebuilt download yet." Build from source with Rust and Bun |
| [trevize-dev/t3boat](https://github.com/trevize-dev/t3boat) | A Node MCP server and CLI. Its README says "This is a proof of concept." | Deleted after `idleMinutes` (default 10) or at a TTL (default 120 min). Create takes "1–4 min" | `npx t3code-boat` (Node 22.16 or later) |

Pick paukraft/t3boat for a machine that you keep and reuse. Pick kifune or
trevize-dev/t3boat for a throwaway sandbox per job.

## Requirements

You need two things:

- The T3 Code desktop app, with Settings > Labs > Linked environments on.
- A boat API key. Create one in the boat dashboard, or let `kifune init`
  create one with the boat CLI. The key needs a boat.dev account on a paid
  plan or a trial.

Two tools are optional:

- The boat CLI `boat`. `kifune init` uses it to create the boat environment
  and an API key when you give no key. `kifune doctor` uses it to read the
  key expiry. `kifune uninstall` uses it to revoke the key. Without it,
  plain `kifune init` asks for the key with a hidden prompt. A script
  passes the key with `KIFUNE_BOAT_API_KEY` or `--boat-api-key-stdin`.
- The GitHub CLI `gh`. kifune needs it only to clone a private repo, or when
  `gh_signin` is true. A public repo needs no `gh` and no GitHub login.

With your own key, `kifune init` does not create or configure the boat
environment. The environment that the `environment` key names (default
`kifune`) must exist, with the settings that [Setup in detail](#setup-in-detail)
lists. A scoped key works only for its own environment.

## Setup in detail

`kifune init` asks a few questions and does the setup:

- boat key: with `KIFUNE_BOAT_API_KEY` or `--boat-api-key-stdin`, it checks
  that key with one boat API call and stores it. `--boat-api-key-stdin`
  reads the first line of stdin. On a terminal, it first prints
  `Paste the boat API key and press Enter:`, and Enter ends the key.
  Without a key and without the boat CLI, it asks for the key with a hidden
  prompt. An empty or refused key stops init with exit code 1. Without a
  key, it uses the boat CLI. It signs you in with `boat login` if needed. It creates or
  reuses a boat environment named `kifune`. That environment has GitHub off,
  agent logins on, secrets off, boat credentials off, and inbound set to
  boat-only. Then it creates an API key with the `ci` preset, limited to
  that environment, with a 90-day TTL.
- GitHub: it sets `github_user` from `--github-user`, the config, the active
  `gh` login, or a question, in that order. It sets `allowed_owners` to that
  login, unless you pass `--allow-owner`.
- T3: it finds the T3 CLI, checks its version, and checks that linked
  environments are on. If they are off, it prints the setting path and stops.
- MCP: it registers `kifune mcp` at user scope in Claude Code and in Codex,
  for each one it finds on `PATH`.
- Safety: it lists the risky defaults (a public T3 port and a full-access
  link) and asks before it writes them. It asks whether to sign `gh` in on
  the sandbox. The default is no.
- Install id: it writes a random `install_id` to the config. See
  [Install id](#install-id).

Run `kifune init` again at any time. With the same inputs, it changes nothing,
creates no new key, adds no second MCP entry, and keeps the same install id.
`kifune init --print-plan` prints what it would do and changes nothing.

For scripts, use `kifune init --non-interactive`. It takes the boat key from
`KIFUNE_BOAT_API_KEY` or from `--boat-api-key-stdin`, the GitHub account from
`--github-user`, and the owners from `--allow-owner` (repeat the flag for more
than one owner).

`kifune doctor` prints one line per check, with the status PASS, WARN, FAIL
or INFO:

- A FAIL line ends with `fix: <command>`, the exact command that fixes it.
  Any FAIL line makes doctor exit with code 1.
- A WARN line also ends with `fix: <command>`. It does not change the exit
  code. For example, doctor warns when the boat key expires within 14 days.
- The `boat plan` line reads `GET /limits`. It fails when boat refuses new
  sandboxes, for example after a trial ends, and names the boat account.
  It warns when a start window is full, because the window resets on its
  own. It also warns when the key cannot read the plan.
- An INFO line only reports a fact. It has no fix and does not change the
  exit code. The INFO lines name the active local `gh` account, the boat
  account of the key, whether a private repo can get a GitHub token, and
  the secret store, for example
  `INFO secret store: file /home/user/.config/kifune/secrets`.

`kifune doctor --json` prints
`{"checks": [{"name", "status", "detail", "fix"}], "ok": true}`. The
`checks` list holds the INFO entries too, with `"fix": null`. `ok` is false
when any check fails.

### The agent flow

The agent sees four MCP tools: `boat_up`, `boat_list`, `boat_down` and
`boat_exec`.

```text
agent -> boat_up {"repo": "octo-user/sample-repo", "ref": "feature/1-faster-tests",
                   "job": "cargo test"}
      <- {"sandboxId": "bx_...", "environmentId": "...", "projectId": "...",
          "projectPath": "/home/user/work/sample-repo", "url": "https://..."}

agent -> delegate_task {target: {environmentId, projectId}, task: "Run cargo test"}
      <- the test output from the sandbox

agent -> boat_down {"sandbox_id": "bx_...", "outcome": "pass"}    (or leave it to the reaper)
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
| `kifune approve <owner/repo> [--ttl 30m]` | Allow runs of one `explicit_owners` repo for a short time. You type the repo name at the terminal to confirm |
| `kifune up --repo <repo> [--ref <branch>] [--explicit <request>] [--job <cmd>]` | Start a sandbox and link it to T3. `--explicit` is for an owner in `explicit_owners`. `--job` names the work for stats. kifune keeps only its kind and a label from a fixed list, never the text. Prefer the MCP `job` input, because a CLI argument shows in `ps` and the shell history |
| `kifune down <id\|all> [--outcome pass\|fail\|cancel]` | Unlink and delete one sandbox, or all of them. `--outcome` records how the work ended |
| `kifune list [--json]` | Show the managed sandboxes with state, age, idle time and cost |
| `kifune reap` | Run one reaper pass |
| `kifune stats [--json] [--since 7d\|30d\|all\|<date>] [--repo <repo>] [--machine <host>] [--offline] [--show-private]` | Show stats from the kifune history of this machine and its peers, and the live boat plan. See [Stats](#stats) |
| `kifune stats --export` | Print this machine's events as JSON lines, for a peer to read |
| `kifune stats --card <path.svg>` | Write the stats card as SVG, with an HTML page next to it |
| `kifune stats --publish [--yes]` | Put the stats card in one secret gist of `github_user` and print its raw URL. The first publish needs `--yes` |
| `kifune exec <id> -- <cmd...>` | Run a command on a sandbox |
| `kifune mcp` | Serve MCP over stdio, with the reaper every 60 s |
| `kifune self-update [--check]` | Replace the binary with the newest release, or only check for one |
| `kifune uninstall [--yes] [--print-plan]` | Remove kifune setup from this machine |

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
| `explicit_owners` | `[]` | A list of `{"owner", "github_user"}` objects. See [Explicit owners](#explicit-owners). `init` never adds an entry |
| `gh_signin` | `false` | `true` signs `gh` in on the sandbox as `github_user` |
| `idle_minutes` | `10` | 1 to 1440 |
| `ttl_minutes` | `60` | 5 to 10080, and greater than `idle_minutes` |
| `sandbox_type` | `"default"` | `small`, `default`, `large`, `xlarge` |
| `environment` | `"kifune"` | A boat environment name. The API key from `init` works only for this environment |
| `t3_access` | `"full-access"` | `read-only`, `approval-required`, `auto-accept-edits`, `auto`, `full-access` |
| `base_snapshot` | `null` | A boat snapshot name to start each sandbox from |
| `api_base` | `"https://boat.dev/api/v1"` | An `https://` URL. Plain `http://` only for a loopback host |
| `install_id` | none, set by `init` | 16 lowercase hex characters. See [Install id](#install-id) |
| `peers` | `[]` | SSH host names of your other machines, such as `["kiwork"]`. `kifune stats` adds their events. See [Stats](#stats) |
| `stats_gist_id` | `null` | The secret gist of the stats card. The first `kifune stats --publish` writes it. See [Stats card](#stats-card) |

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
  "api_base": "https://boat.dev/api/v1",
  "install_id": "0123456789abcdef"
}
```

### The boat API key

kifune keeps the boat API key in the OS credential store, under service
`kifune` and account `boat-api-key`. If no store works, it writes the key to
a file with mode 600 in the `secrets` directory of the config directory.
Linux always uses this file. `kifune init` prints a warning when it uses the
file, and `kifune doctor` shows the store as an INFO line. Other commands
print nothing about the store. `KIFUNE_BOAT_API_KEY` always wins over the
store. `BOAT_API_KEY` is a fallback.

### Install id

`kifune init` writes a random `install_id` of 16 hex characters to the
config, once. A later `init` keeps it. `kifune up` puts it on each new
sandbox as the boat label `kifune-install=<id>`.

`kifune list`, the reaper, `kifune down all` and the MCP tools act on the
sandboxes in the local state file, whatever their labels. Of the other
`kifune=1` sandboxes on the boat account, they act only on those with this
install's label. Two machines can then share one boat account, and neither
deletes or lists the sandboxes of the other. `kifune down <id>` still deletes any one sandbox
that you name.

A config from an older kifune has no `install_id`. The first `up`, `down`,
`list`, `reap`, `exec` or `mcp` run adds one to the file and prints the id.
`kifune doctor` and `kifune config show` do not add the install id. If kifune
cannot write the file, it prints the error, and `up` refuses until
`kifune init` adds the id.

A sandbox from an older kifune has no install label. `kifune list` shows it
under a note, and the reaper leaves it alone. Delete it with
`kifune down <id>`.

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

### Explicit owners

Some repos belong to an owner that you want to offload only when you ask for
it, such as an employer org. A permanent entry in `allowed_owners` lets an
agent offload that owner's code without asking. Put the owner in
`explicit_owners` instead, with the GitHub account that can clone its repos:

```json
"explicit_owners": [{"owner": "example-org", "github_user": "example-user"}]
```

You can also set it for one run with
`--config-set explicit_owners=example-org:example-user`, or with
`KIFUNE_EXPLICIT_OWNERS`. A comma separates two entries.

For an owner in this list:

- The guard refuses the repo unless the request carries a reason that is not
  blank: `kifune up --explicit "<request>"`, or `explicit_reason` in the MCP
  tool `boat_up`. The reason must quote your own words from the current
  request. The MCP tool description tells the agent never to infer it.
- The guard also refuses the repo unless it has a live grant. Make one at
  your own terminal with `kifune approve <owner/repo> [--ttl 30m]`. kifune
  asks you to type the repo name. A grant covers one repo, allows any
  number of runs, and expires after `--ttl` (default 30m, at most 8h).
  `kifune approve` refuses when stdin is not a terminal, and reads the
  answer from the terminal device, never stdin. A pipe or an agent shell
  cannot answer it. On Windows, run it in PowerShell or Windows Terminal.
  Git Bash (mintty) is not a console, so the command refuses there. See [SECURITY.md](SECURITY.md) for its
  limit.
- kifune writes one `explicit` line to the event log `events.jsonl` in the
  data directory, before it creates the sandbox. The line holds the time,
  the repo, the token account, the install id, the reason and the grant id.
  If kifune cannot write the line, `up` stops. See
  [docs/stats.md](docs/stats.md).
- kifune clones with the token of the entry's `github_user`, from
  `gh auth token --user <github_user>`. It never uses the active `gh`
  account.
- `gh_signin` is always off, whatever the config says. Agents on the sandbox
  can then not push to that owner.
- `kifune doctor` prints one INFO line per entry, and says whether `gh` holds
  a token for its `github_user`.

An owner cannot be in both `allowed_owners` and `explicit_owners`.

`kifune up` refuses a request with no reason, or one with no visible text, with exit code
2. The MCP tool result holds the same text without the `kifune: ` prefix.

```text
kifune: refused: repo owner "example-org" needs an explicit request. Pass the user's own words from this request with kifune up --explicit "<request>" or boat_up explicit_reason
```

With a reason but no live grant, it refuses with:

```text
kifune: refused: repo "example-org/sample-repo" has no live approval. Ask the user to run `kifune approve example-org/sample-repo` in their own terminal, then try again
```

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
- `gh` sign-in on the sandbox is off by default, and always off for an
  owner in `explicit_owners`.
- An owner in `explicit_owners` needs an explicit request each time, and
  kifune logs each use to the event log.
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

- The reaper deletes a sandbox after `idle_minutes` of no T3 thread
  activity and no `boat_exec` call (default 10). It deletes a sandbox that
  never ran a thread or an exec `idle_minutes` after `up` returns. A
  running `boat_exec` call holds the sandbox until the exec timeout ends.
- The reaper deletes any sandbox past `ttl_minutes` (default 60). It also
  deletes a sandbox with this install's `kifune-install` label that kifune
  does not track, after a 10-minute grace period. It never deletes an
  untracked sandbox of another install or one with no install label.
- kifune creates each sandbox with a boat TTL of `ttl_minutes`, so boat stops
  it even when no reaper runs.

The reaper runs every 60 s inside `kifune mcp`, and once on each `kifune reap`.
It does not run when no MCP session is open. `kifune list` shows the cost of
each sandbox.

## Stats

`kifune stats` prints numbers about how you use kifune and boat: run
counts, link and job times, records, a weekday-by-hour punch card,
streaks, teardown reasons and unit costs. It reads `events.jsonl`, an
append-only log next to `state.json`. Every `up`, `down`, reaper delete
and rollback writes one line. The log leaves the machine only when a peer
reads it with `kifune stats --export`.

This sample comes from three real `kifune up` and `kifune down` cycles on
`octocat/Hello-World` on 2026-12-01. One cycle ran a delegated job:

```text
kifune stats: all time (UTC+08:00)
── Totals ──────────────────────────────────────────────────────────────────────
  runs 3  linked 3  no failures
  sandboxes 3  boat time 4m10s  cost $0.0024
  unit  $0.0008 per sandbox  $0.0009 per job-minute (sandboxes with a job only)
── Speed ───────────────────────────────────────────────────────────────────────
  link  p50 29.0s  p95 33.4s  max 33.4s
    20-30s    2 ████████████████████████████████████████
    30-40s    1 ████████████████████
  job   p50 1m34s  p95 1m34s  max 1m34s
  laptop relief  ~1m34s of job time ran on boat (estimate)
── Records ─────────────────────────────────────────────────────────────────────
  fastest link   25.9s     2026-12-01 octocat/Hello-World
  longest job    1m34s     2026-12-01 octocat/Hello-World
  cheapest run   $0.0005   2026-12-01 octocat/Hello-World
  priciest run   $0.0014   2026-12-01 octocat/Hello-World
── Habits (local time, one column per hour) ────────────────────────────────────
      0           6           12          18
  Mon · · · · · · · · · · · · · · · · · · · · · · · ·
  Tue · · · · · · · · · · · · · · · · · █ · · · · · ·
  Wed · · · · · · · · · · · · · · · · · · · · · · · ·
  Thu · · · · · · · · · · · · · · · · · · · · · · · ·
  Fri · · · · · · · · · · · · · · · · · · · · · · · ·
  Sat · · · · · · · · · · · · · · · · · · · · · · · ·
  Sun · · · · · · · · · · · · · · · · · · · · · · · ·
  streak 1d (longest 1d)  active days 1  busiest 2026-12-01 (3 runs)
  octocat/Hello-World                   3 runs   $0.0024 ████████████████████
── Teardown ────────────────────────────────────────────────────────────────────
  user          3  100% ██████████████████████████████
  median idle before a reap  -
```

- `--style dense` prints a shorter one-screen layout.
- `--json` prints the same numbers with a stable schema.
- `--since 7d`, `--since 30d`, `--since all` or `--since <YYYY-MM-DD>`,
  `--repo <owner/name>` and `--machine <host>` filter the log.
- The `Worth it`, `Money` and `Health` sections show the job time that
  left each machine with its load and governor slots, the cost by repo,
  machine, job kind and week, the idle cost, the failure rate and the p50
  of each `up` step, the link time by week, and the outcomes.
- With `peers = ["kiwork"]` in the config, `kifune stats` runs
  `kifune stats --export` on each peer over SSH (`BatchMode=yes`, a 5 s
  connect timeout, 10 s in all) and caches the result in the data dir. A
  peer that is off shows as stale with the age of its cache. A peer with
  an older kifune gives one note line. `--offline` uses the caches.
- An `explicit_owners` repo shows only as `private work`. `--show-private`
  names it in the terminal. `--json` always shows `private work`.
- `--ascii` replaces the block characters. kifune also falls back to ASCII
  with `TERM=dumb` or a non-UTF-8 Unix locale.
- The `Plan` section reads the boat plan live with the stored key: the
  account, the VM hours left, the burn rate, a run-out forecast, the starts,
  the wallet and the kifune share. It counts every machine of the account.
  The key needs the `account.read` scope. `--offline` skips the boat calls.
  A failed call prints one `plan: unavailable (<reason>)` line.

Costs come from the boat usage endpoint just before each delete. Job times
need the reaper, which runs inside `kifune mcp`. See
[docs/stats.md](docs/stats.md) for the definition of each stat.

### Stats card

`kifune stats --card kifune-stats.svg` writes a small card with the runs,
the hours saved, the cost, the link p50, the streak and the plan hours
left. It also writes `kifune-stats.html` next to it. The card reads well
on the GitHub light and dark themes.

`kifune stats --publish --yes` puts the card in one secret gist on your
`github_user` account and prints the raw URL. Run it again to update the
card. The URL stays the same. Embed it in a README:

```markdown
![kifune stats](https://gist.githubusercontent.com/<github_user>/<gist_id>/raw/kifune-stats.svg)
```

- kifune uses the `gh` token of `github_user`, never the active `gh`
  account, and checks the login before any write.
- The card holds numbers only. It never names a repo, a host, an account,
  a path or a reason.
- A secret gist is unlisted, not private. Anyone with the URL can read it.

## Uninstall

```sh
kifune uninstall
```

After you confirm, it does this:

1. It removes the MCP entries that `kifune init` added.
2. If you are signed in to the boat CLI, it revokes the boat API key.
3. It deletes the key from the credential store.
4. It deletes the kifune config and state.

`kifune uninstall --yes` skips the confirmation. `kifune uninstall
--print-plan` prints what it would do and changes nothing. Uninstall does not
delete any sandbox, so run `kifune down all` first. Delete the binary after
that.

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

## Update and build from source

Release builds exist for `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`
and `aarch64-apple-darwin`.

Update an installed copy with `kifune self-update`. It downloads the newest
release for your platform, checks its SHA-256, and replaces the binary. On
Windows it renames the running binary to `kifune.old.exe` first, and deletes
that file on the next start. `kifune self-update --check` only reports
whether a newer release exists, and changes nothing.

`KIFUNE_UPDATE_BASE` replaces the GitHub API URL of this repo that
`self-update` reads releases from. The default is
`https://api.github.com/repos/Kiriketsuki/kifune`. Tests set it to a local
server.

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

## License

MIT. See [LICENSE](LICENSE).

Not affiliated with or endorsed by T3 Code or boat.
