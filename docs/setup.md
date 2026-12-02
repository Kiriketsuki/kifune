# Setup

This page holds the setup detail. The [README](../README.md) covers daily use.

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
  [Install id](../README.md#install-id).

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
