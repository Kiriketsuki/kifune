# Clean-room run

`scripts/cleanroom.sh` proves that a stranger can install and use kifune. It
runs the whole first-use path on a fresh boat sandbox that has no Rust and no
kifune, then deletes every sandbox it made. The release gate is 3 passes out
of 3 against the public installer (see `docs/specs/todo/kifune-selfserve-spec.md`,
Success Condition).

## What one run does

On the host:

1. Create a fresh boat sandbox (type `default`, label `kifune-cleanroom=1`,
   environment `kifune`). It stands in for the stranger's machine: Ubuntu
   24.04, user `user`.
2. Run each step below on it with the boat exec API.
3. Delete the clean-room sandbox and any nested sandbox of the run, also on
   a failure or on Ctrl+C.
4. Print `cleanroom: PASS <seconds>s` or `cleanroom: FAIL <step>`.

On the clean-room sandbox:

| Step | What it checks |
|---|---|
| `no-rust` | Builds the mirror of `/usr/local/bin` without the Rust tools, and logs each tool it hides |
| `clean-check` | `cargo`, `rustc`, `rustup` and `kifune` are not on PATH |
| `t3-install`, `t3-serve`, `t3-wait` | T3 `0.1.13` installs, linked environments are on, and `t3 serve` answers on `127.0.0.1:3773`. This stands in for the T3 desktop app |
| `kifune-install` | The installer (or the uploaded binary) gives a working `kifune --version` |
| `init` | `kifune init --non-interactive --accept-risks --github-user octocat --allow-owner octocat --no-gh-signin` exits 0, stores the key from `KIFUNE_BOAT_API_KEY`, and does not use the boat CLI |
| `doctor` | `kifune doctor` exits 0 |
| `up` | `kifune up --repo octocat/Hello-World` exits 0 and prints JSON with a `sandboxId` |
| `exec` | `kifune exec <id> -- 'ls ~/work/Hello-World'` shows the README |
| `down`, `list` | `kifune down <id>` exits 0, and `kifune list --json` is empty |

The time to first success runs from the start of the kifune install to the
end of the first `up`. It excludes the T3 install, because a real user has T3
already. The run log has the time of each step.

### No Rust on the machine

The boat image ships Rust at `/usr/local/cargo/bin`, and links `cargo` into
`/usr/local/bin` too. Every remote step starts with a preamble that removes
the cargo dir from `PATH`, swaps `/usr/local/bin` for a mirror without the
Rust tools (`~/.cleanroom/usr-local-bin`), and unsets `CARGO_HOME` and
`RUSTUP_HOME`. The other tools in `/usr/local/bin`, such as `claude` and
`codex`, stay visible.

- `--binary` mode also removes `~/.cargo/bin`, and puts kifune in
  `~/.local/bin`.
- Installer mode keeps `~/.cargo/bin`, because the dist installer writes
  kifune there (`install-path = "CARGO_HOME"` in `dist-workspace.toml`).
  `clean-check` proves that the dir is empty before the install, and
  `cargo-bin-check` proves that it holds only kifune after it.

### The key

Only `init` gets the key, through the `env` field of one exec call. The steps
after `init` get no key, so they prove that kifune reads it back from its
own store, as it does for a stranger. The key never appears in a command
line, a file in the repo or a log:

- curl reads the `Authorization` header from a mode-600 file in a private
  temp dir.
- jq reads the key from the key file into the exec env JSON.
- All remote output passes through a filter that replaces the key and any
  `boat_...` key shape with `<redacted>`.

## Before the first run

1. Sign the boat CLI in on the host.
2. Find the id of the `kifune` environment with `boat env list --json`.
3. Create a test key for that environment only:

   ```sh
   boat api-key create kifune-cleanroom --preset ci --ttl 7d --env <environment id> --json
   ```

4. Save only the `secret` field of the reply to the key file. Restrict the
   file to your user (`chmod 600` on Linux, `icacls` on Windows). The
   default path is `%LOCALAPPDATA%\kifune-cleanroom\boat-key` on Windows,
   and `$XDG_STATE_HOME/kifune-cleanroom/boat-key` elsewhere. Set
   `KIFUNE_CLEANROOM_KEY_FILE` to use another path.

The `ci` preset can create sandboxes and delete the ones it created. The
nested `kifune up` inside the clean room uses the same key.

The host needs `bash`, `curl`, `jq`, `base64`, `sha256sum` and `git`. Git
Bash on Windows has them all once `jq` is installed.

## Run it

Release gate, after the repo is public:

```sh
scripts/cleanroom.sh --runs 3
scripts/cleanroom.sh --runs 3 --installer-version v0.2.0
```

Pre-flight, while the repo is private:

```sh
scripts/cleanroom/build-linux.sh            # writes target/cleanroom/kifune-linux-x86_64
scripts/cleanroom.sh --runs 1 --binary target/cleanroom/kifune-linux-x86_64
```

`build-linux.sh` builds `git archive HEAD` (or `--ref <commit>`) on a `large`
boat sandbox with `cargo build --release --locked`, copies the binary back,
and deletes the builder. It builds a commit, not the working tree, so an
edit in progress never reaches the binary. `<out>.meta` records the commit
and the SHA-256.

Other flags of `cleanroom.sh`:

| Flag | Default | Meaning |
|---|---|---|
| `--runs N` | 1 | Run N times in a row. Prints `cleanroom: <passed>/<N> passed, median time-to-first-success <s>s` |
| `--repo owner/name` | `octocat/Hello-World` | A public repo with a README. `--allow-owner` gets its owner |
| `--github-user <login>` | `octocat` | The `--github-user` value for `init` |
| `--t3-version X.Y.Z` | `0.1.13` | The T3 version for the stand-in server |

Environment variables: `KIFUNE_CLEANROOM_KEY_FILE`, `KIFUNE_CLEANROOM_LOG_DIR`
(default `target/cleanroom/logs`), `KIFUNE_CLEANROOM_BOX_TYPE` (default
`default`), `KIFUNE_CLEANROOM_LEDGER`. `KIFUNE_CLEANROOM_FAIL_AFTER=up` is a
test hook: the run fails after `up`, which proves that the cleanup finds and
deletes the nested sandbox.

The exit code is 0 only when every run passed.

If the scripts lost their exec bit (for example after a checkout on
Windows), run them with `bash scripts/cleanroom.sh`.

### Precondition: no sandbox of an older kifune

`kifune list` inside the clean room shows the sandboxes of its own install,
and every `kifune=1` sandbox with no `kifune-install` label. An older kifune
made such a sandbox. If one is live, the `list` step fails. The run prints a
warning at its start when it sees one. A sandbox of a current kifune on your
machines has its own install label, so the clean room does not list it.
Delete each old sandbox with `kifune down <id>` before the release gate.

## Cleanup

Each script writes the id of each sandbox it creates to a ledger next to the
key file, and removes the id after a confirmed delete. Cleanup deletes ids
from the ledger and from the run itself. It never deletes by the `kifune=1`
label alone, because your own kifune sandboxes carry that label in the same
environment. For a nested sandbox, the run reads the id from the `up` reply,
from the kifune state file on the clean-room sandbox, and from the boat list
filtered by the repo label and the run start time. The test key can delete
only the sandboxes it created, which guards your own sandboxes.

If a script dies before its trap runs, delete what is left with:

```sh
scripts/cleanroom.sh --sweep
```

Then check `boat list --json` for any sandbox with the label
`kifune-cleanroom`.

## Why the API and not the boat CLI

The harness calls the boat HTTP API with the test key, not `boat new` and
`boat exec`. The boat CLI has no flag for the `env` field of an exec, and the
key must reach the sandbox only through that field. The API also lets one
scoped key do all the work, so the run does not depend on the CLI login of
the host.

## Reading a failure

`cleanroom: FAIL <step>` names the first step that failed. The run log in
`target/cleanroom/logs/` has the redacted stdout, stderr, exit code and time
of every step. The terminal shows the last 15 lines of the failed step.
