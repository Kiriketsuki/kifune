# Changelog

All notable changes to kifune are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and kifune uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.5.1] - 2026-12-11

### Fixed

- `doctor` and `up` recognize always-on T3 environments and verify access
  with a read-only list call before provisioning.
- CLI `exec` preserves argument boundaries, piped input and ordinary
  sandbox environment variables. It excludes credential variables before
  running the command and reports timeouts with exit status 124.

## [0.5.0] - 2026-12-04

### Added

- Pair two installations for on-demand cross-machine stats using the
  bundled Tailcat transport. On each machine, run `kifune stats peer invite`,
  then run `kifune stats peer pair <name> --enable-listener` and paste the
  other machine's invitation. Pairing explicitly enables stats sharing
  at user login. `kifune stats` pulls once per peer and `--offline` uses
  the last good result. Existing SSH peer settings still work. See
  [Peers](docs/stats.md#peers) for revocation and listener cleanup.
- `kifune self-update` refreshes a paired listener while preserving its
  identity, allowlist, and cache. After a manual executable replacement,
  run `kifune stats peer refresh` to apply the bundled helper immediately.

## [0.4.2] - 2026-12-04

### Added

- `boat_up` takes an optional `sandbox_type` input, and `kifune up` takes
  `--type <size>`. Each picks `small`, `default`, `large` or `xlarge` for
  one job. The config `sandbox_type` stays the default. kifune refuses a
  size above `max_sandbox_type` before it reads the key or calls boat.
  The stats log records the size that the job used (#80).
- The new config key `max_sandbox_type` caps the sandbox size. Only the
  config file can raise it. An env variable or a `--config-set` flag can
  only lower it. A file with no `max_sandbox_type` gets the larger of
  `large` and its own `sandbox_type`, so an existing config keeps
  working (#80).
- `kifune stats --card <path.svg> --card-theme ocean` writes the card as
  an engraved seascape, with a copper moon, headlands and cut waves. The
  SVG and the HTML page both use the theme. The flag is opt-in, so a
  card with no flag does not change. `--card-theme` needs a local
  `--card` and refuses `--publish` (#83).
- `assets/sound/` holds five synthesised UI cues: start, link, pass,
  fail and reap. Each is a small Ogg Vorbis file under 26 KB.
  `synth.py` builds them again, and the cues are CC0 (#88).
- `docs/sound.md` proposes an opt-in `--sound` flag that plays the UI
  cues. It is off by default, honours `NO_SOUND`, and stays silent for
  `--json`, the MCP server and piped output. No code yet (#90).
- `docs/showcase/` holds an offline voyage atlas. Open `index.html` in a
  browser to see a `kifune stats --export` file as a fleet chart and to
  board one voyage in a WebGL scene. The page loads nothing from the
  network (#84).
- `docs/showcase/audio/` holds Harbour Radio, an offline page that plays
  a `kifune stats --export` file as music. Each sandbox is a boat with
  its own motifs. The page loads nothing from the network (#89).
- `kifune approve <owner>` makes an owner grant. It covers every repo of
  an owner in `explicit_owners`, after you type the owner name at the
  terminal. `kifune approve --revoke <owner>` removes it. An owner grant
  stops counting when the owner leaves `explicit_owners`, and
  `kifune approve --owners` deletes every grant of each owner that it
  confirms. `boat_up` and
  `kifune up` accept a live owner grant or a live repo grant, and still
  need the explicit reason (#95).

### Changed

- `kifune approve --ttl` accepts at most 30 days, up from 8 hours, and
  takes a `d` unit, such as `7d`. The default stays 30 minutes. A grant
  over 8 hours, or an owner grant, prints its scope, its expiry as a
  local date and time, and the revoke command. `approve --list` now shows
  the scope, the expiry date and time, and the time left. An existing
  `grants.json` still reads, and its repo grants still count (#95).

- The README banner now shows an engraved coast with a copper moon,
  cut wave lines and a wake behind the boat. The SVG stops its
  animation when the reader asks for reduced motion (#82).

## [0.4.1] - 2026-12-02

### Upgrade notes

- An owner that leaves `explicit_owners` now stays refused until you
  confirm the change at a terminal. After you remove an explicit owner by
  a config file edit, restart any running kifune MCP server first, then
  run `kifune approve --owners` once in your own terminal. A server that
  still holds the old list puts the owner back in the record (#62).
- `kifune stats` now prints colour codes when stdout is a terminal. A
  pipe stays plain. If a script reads the terminal report through a
  pseudo terminal, pass `--color never` or set `NO_COLOR=1`. `--json`
  never holds colour (#74).

### Added

- `kifune stats` prints the terminal report in colour, in both the
  sectioned and the dense layout. Headings are gold, bars and sparklines
  are blue, and label words are dim. The job time moved, links and
  passes are green. Failures, blocks and failed steps are red. Refused
  runs, idle cost and stale peers are yellow. The colours come from the
  stats card (#74).
- `kifune stats --color auto|always|never`, default `auto`. `auto`
  colours the report only when stdout is a terminal. `NO_COLOR` with any
  non-empty value turns colour off. `CLICOLOR_FORCE` and `FORCE_COLOR`
  turn it on for a pipe. `--json`, `--export`, `--ascii` and the card
  stay plain. On Windows, kifune turns on virtual terminal processing for
  the console, and prints plain text when that fails. Git Bash (mintty)
  is not a console and keeps colour (#74).
- The terminal `kifune stats` report removes each control and invisible
  character from boat and peer text, such as the block reason, the
  account and the peer notes. An escape code from boat can no longer move
  the cursor, hide text or change a colour (#74).
- The README Daily use section shows the coloured report, the `--color`
  flag and how to get the stats card (#74).
- `kifune approve --list` shows each live grant, and `kifune approve
  --revoke <owner/repo|grant-id|all>` removes grants with no terminal (#63).
- `kifune approve --owners` confirms each owner that left
  `explicit_owners`. It asks for each owner name at the terminal (#62).

### Changed

- An owner that leaves `explicit_owners` stays refused until you confirm
  the change. This covers `--config-set`, `KIFUNE_*` variables and config
  file edits. kifune records the confirmed explicit owners in
  `owners.json` in the data dir. Breaking: after you remove an explicit
  owner by a file edit, restart any running kifune MCP server, then run
  `kifune approve --owners` once in your own terminal. A server that still
  holds the old list puts the owner back in the record (#62).

### Fixed

- `boat_exec` masks stdout and stderr before it builds the reply JSON,
  and it no longer masks the JSON text a second time. A JSON-quoted
  `"pairing_code": "..."` in sandbox output is now masked. Before the
  mask, kifune drops ANSI escapes and each control character except
  whitespace and NUL from the output, so neither can split a token. NUL
  still ends a token. A mask key at the end of a line now masks the
  value on the next line. A failed step tail is masked as a whole before
  its cut, so a long line with no line feed or no whitespace still shows
  its end. The tail also loses its colour codes before the mask. An
  unterminated escape sequence no longer hides the rest of the text
  (#77).
- Every step error of `up`, the rollback error, the `down` and `reap`
  error lines, the final error print and each MCP error reply now get
  the clean step of #57. kifune drops each invisible character before
  the scrub, so a character such as U+200B cannot split a secret past
  the mask, and a bidi mark cannot reorder the terminal text. A step
  error is cut to 1000 characters. An exec error keeps its line breaks
  and the end of each output tail. kifune cleans and masks each tail
  before it cuts it, so a cut cannot part a mask key from its value.
  The rollback failure keeps its own room, so a long step error cannot
  hide it. An MCP error reply cleans each error, not the whole reply, so
  a `boat_down` report stays valid JSON and a failed `boat_exec` keeps
  its whole output. The `--explicit` reason is cleaned before the mask
  (#71).
- kifune kills the process group of a hung `gh` on SIGTERM and SIGHUP
  too, not only on SIGINT. It reads each old signal disposition before
  it installs its handler, so a `nohup` run keeps SIGHUP and SIGINT
  ignored at all times. The signals stay blocked from before the `gh`
  spawn until kifune records the group, so a signal in that gap no
  longer skips the group. On a timeout, kifune drops the group id before
  it reaps the child, so a later signal cannot reach a reused id (#59).
- The governor slot count matches bcachefs locks by inode only, as it
  does for btrfs (#59).
- A closed stderr no longer panics `kifune up` or MCP `boat_up`. Before,
  `kifune up 2>&1 | head -3` ended with exit code 101 at the next
  progress line, skipped the rollback and left the sandbox alive. kifune
  now ignores a failed progress or warning write, so the run goes on and
  a failed step still rolls back. The release build aborts on a panic,
  so the MCP server, `kifune reap`, `kifune down` and the config loader
  also ignore a failed write now. When `kifune up` cannot write the
  outcome JSON to stdout, it deletes the new sandbox, because no caller
  holds its id (#66).

## [0.4.0] - 2026-12-02

### Upgrade notes

- A run of an `explicit_owners` repo now needs a live grant as well as
  the reason. Before each burst of runs, run `kifune approve
  <owner/repo>` in your own terminal. On Windows, use PowerShell or
  Windows Terminal, because Git Bash (mintty) is not a console. A script
  or an agent cannot make the grant for you.
- The reaper deletes a sandbox that never ran a T3 thread or a
  `boat_exec` call 10 minutes after `boat_up` returns, not 30 minutes
  after create. An agent that waits longer before it delegates must call
  `boat_up` again.

### Added

- `kifune approve <owner/repo> [--ttl 30m]` makes a short-lived grant for
  one `explicit_owners` repo. It opens the controlling terminal, never
  stdin, and the user must type the repo name. It refuses with no
  terminal. A grant allows many runs and expires after 30 minutes by
  default, at most 8 hours (#19).

### Changed

- The reaper deletes a sandbox that never ran a T3 thread or a
  `boat_exec` call one idle window after `boat_up` returns, not three
  windows after create. With the default config that is 10 minutes, not
  30. A slow `up` does not use up the window. An `up` that never finished
  keeps three windows from create. Idle time made up about 98% of boat
  cost, and each never-used sandbox cost 30 minutes of pure idle time.
  Risk: an agent that waits more than 10 minutes after `boat_up` before
  it delegates loses the sandbox and must call `boat_up` again (#47).
- A `boat_exec` call counts as activity. Before each exec, kifune marks
  the sandbox busy until the exec timeout plus 60 s, so the reaper never
  deletes it mid-run, whatever `idle_minutes` is. After the exec, the
  idle clock starts. `kifune stats` measures idle time from the last
  exec, and the delegate job time still uses only thread activity (#47).
- The reaper reads state again just before each idle teardown, and keeps
  a sandbox that an exec marked after the pass began (#47).
- The MCP instructions and the `boat_down` description tell the agent to
  call `boat_down` as soon as the delegated task ends. The old text told
  the agent to leave the sandbox for the reaper (#47).
- `kifune up --explicit` and MCP `boat_up` with `explicit_reason` now also
  need a live grant for the repo. Without one, they refuse before any
  network call and tell the agent to ask the user to run `kifune
  approve`. The reason stays as an audit field. Each `explicit` line in
  the event log now holds the grant id (#19).
- `kifune uninstall` also removes `grants.json` (#19).
- The README leads with daily use of the basic commands. The setup detail
  moves to `docs/setup.md` and the measured results to `docs/measured.md`
  (#64).

### Fixed

- The release workflow retries the cargo-dist install. curl `--retry 5`
  covers only the fetch of the installer script. The installer then
  downloads the dist archive with no retry of its own. The outer loop
  reruns the whole install, archive download included: 3 tries on Linux
  and macOS, 5 tries on Windows, with a growing wait. A failed install
  now fails the `Install dist` step, not a later `dist: command not
  found` (#45, #49).
- CI fails when `release.yml` lacks the `kifune edit (#45)` install steps,
  so a `dist generate` cannot drop the retry with no warning (#49).
- The create error that `up` returns gets the same clean step as the
  `up` log line. kifune drops each invisible and control character
  before the scrub, so a character such as U+200B cannot split the
  sign-in token past the scrub, and a bidi mark cannot reorder the
  terminal text. The detail is cut to 1000 characters (#57).
- `kifune stats --json` and `kifune doctor --json` mask an email-shaped
  boat login, such as `o***@example.com`. The mask also covers the boat
  plan reasons and warnings. `kifune stats --export` masks email-shaped
  text in the boat error of each `up` line. The terminal output keeps the
  full value (#61).
- The event log cleans the boat error text before it masks secrets. It
  cuts the text to 4096 characters, drops the word at the cut, drops
  Unicode format characters, and turns line separators and control
  characters into spaces. A hidden character can no longer split a
  secret from the mask. A blank error code logs as none (#55).
- The governor slot count in stats matches a lock by device and inode,
  not by inode only. A lock on another file system with the same inode
  no longer shows as a busy slot. On btrfs the count still matches by
  inode only. When no lock matches by device, the count falls back to the
  inode (#56).
- `gh api user` in `kifune init` now stops after 30 s, so a stuck gh call
  cannot hang init. On Unix, Ctrl+C now kills the process group of
  each live child tree before kifune exits (#53).

## [0.3.0] - 2026-12-02

### Upgrade notes

- kifune 0.2.1 and older refuse a config file that holds `peers` or
  `stats_gist_id`, because they reject unknown keys. Update every machine
  that shares the config, and restart each MCP client, before you add
  `peers` or run `kifune stats --publish`.
- `kifune stats --json` now folds each `explicit_owners` repo into
  `private work`. The existing `cost_by_repo`, `habits.top_repos` and
  `records.*.repo` fields no longer name these repos. `--show-private`
  does not change the JSON. Update any script that reads a private repo
  name from these fields.

### Added

- `kifune stats --card <path.svg>` writes a stats card as one SVG and an
  HTML page next to it. The card shows the runs, the hours saved, the
  cost, the link p50, the streak and the plan hours left, in the kifune
  brand. It reads the `--json` report through one allow-list of number
  fields, so it never names a repo, a host, an account, a path or a
  reason (#30).
- `kifune stats --publish` puts the card in one secret gist on the
  `github_user` account and prints the raw SVG URL to embed. kifune reads
  the token with `gh auth token --hostname github.com --user
  <github_user>`, checks its login and the gist owner, and stores the
  gist id in the new `stats_gist_id` config key. Later publishes update
  the same gist. The first publish needs `--yes`. A config with
  `stats_gist_id` does not load in an older kifune, because an unknown key
  is an error (#30).
- When `create` fails, the `up` line records the boat error code and a
  short message. kifune runs `redact` on the message and cuts it to 200
  characters. It never stores a raw response body (#25).
- `kifune stats` shows a live `Plan` section from boat `GET /limits` and
  `GET /me`: the account, the VM hours left, the burn rate, a run-out
  forecast, the starts, the wallet and the kifune share. `--json` gives a
  `plan` object. `--offline` skips the calls (#26).
- `kifune doctor` fails when boat refuses new sandboxes, and names the boat
  account of the key in an INFO line (#25).
- `up` and `down` record the job kind, a short job label, the outcome and
  the local machine load in the stats log. `kifune up --job`,
  `kifune down --outcome`, and the `job` and `outcome` tool inputs set them.
  kifune never stores the job text. The label is a program and a
  subcommand from a fixed list, or `other` (#28).
- `kifune stats` shows three new sections. `Worth it` gives the job time
  that left each machine, the load and governor slots when each job left,
  and the cost per laptop-hour saved. `Money` gives the cost by repo,
  machine, job kind and week, and the idle cost. `Health` gives the
  failure rate and the p50 of each `up` step, the link time by week, and
  the pass, fail and cancel counts. `--json` gives `worth_it`, `money`,
  `health`, `private_folded` and `peers` (#29).
- `--since` takes `7d`, `30d` and `all` as well as a date. `--machine
  <host>` keeps one machine (#29).
- The `peers` config key names other machines, such as `["kiwork"]`.
  `kifune stats` reads each one over SSH with `kifune stats --export`,
  caches the result in the data dir, and marks a peer that is off as
  stale with the age of its cache. A peer with an older kifune gives one
  note line. `--export` prints the private owners and the local events as
  JSON lines with each explicit reason dropped. kifune caps a peer read
  at 64 MiB, strips control characters from peer text, and prints only
  note codes in `--json` (#29).
- Each `explicit_owners` repo shows as `private work` in every per-repo
  line, the records and the JSON. `--show-private` names it in the
  terminal. `--json` always folds it, so the existing `cost_by_repo`,
  `habits.top_repos` and `records.*.repo` fields no longer name it. A
  config that does not load folds every repo outside `allowed_owners`
  (#29).

### Fixed

- `kifune stats --publish` passes the gist body to `gh` on stdin, not
  through a temp file with a fixed name that a symlink could redirect. A
  `gh` that does not start now gives `cannot run gh`, not a missing token.
  The card clamps a far-future `generated_at`, so its date stays four
  digits (#42).
- A full start window no longer fails `doctor` with a billing fix. It gives
  a WARN line with the window and its reset. `stats` names the window too
  (#33).
- `stats` shows the boat login, and the email only when boat sends no
  login. `--json` never prints the email (#33).
- The plan reads the quota and the time left from one source, and a float
  or a numeric string in a number field no longer rejects the reply. A
  blank login falls back to the email (#33).

## [0.2.1] - 2026-12-01

### Fixed

- `doctor`, `up` and `init` no longer hang when `gh` waits on a locked
  keyring. Each local `gh` call stops after 10 s, and kifune kills its
  process tree. `doctor` shows the token lines as WARN and prints every
  line. `up` fails at the `gh-token` step and rolls back (#21).

## [0.2.0] - 2026-12-01

### Added

- `kifune stats` shows run counts, link and job times, records, a punch
  card, streaks, teardown reasons and unit costs. `--json` gives a stable
  schema (#9).
- `events.jsonl` in the data dir logs each `up`, delegated job and delete,
  with the boat cost read just before the delete (#9).
- `explicit_owners` config key. Each entry maps a repo owner to the GitHub
  account that clones its repos. kifune serves such an owner only when
  `kifune up --explicit "<request>"` or `boat_up` `explicit_reason` quotes
  the user's request. kifune logs an `explicit` line to `events.jsonl`
  before it creates the sandbox, never signs gh in for that owner, and
  `doctor` prints one INFO line per entry (#14).

### Fixed (event log)

- A failed roll-over of `events.jsonl` no longer stops the log. kifune
  warns and appends to the current file (#17).
- `kifune stats` reads the log again when a roll-over happens during the
  read, and the header names the oldest kept day once the log has rolled
  over (#17).

### Upgrade notes

- An older kifune that still runs, such as an MCP server started before the
  update, rewrites `state.json` without the new `first_busy_at` field. The
  stats then lose the job start of the sandboxes that live during the
  update. Restart each MCP client after the update.
- `kifune uninstall` from an older release does not know `events.jsonl`
  or `events.jsonl.1`, and leaves them in the data dir. Delete them by hand.
- kifune 0.1.0 refuses a config file that holds `explicit_owners`, because
  it rejects unknown keys. Update every machine that shares the config, and
  restart each MCP client, before you add an entry.

### Fixed

- `init --print-plan` no longer moves a legacy `~/.kifune` folder. It prints
  the move it would make instead (#3).
- `doctor` and `config show` no longer move a legacy `~/.kifune` config or
  upgrade a version 1 config. They read the config in place and report it
  as a `legacy config` WARN line with `fix: kifune init` (#10).
- A command that writes, such as `init`, now removes the legacy `~/.kifune`
  folder when it is empty after the move (#10).
- `init --boat-api-key-stdin` no longer waits with no prompt on a terminal.
  It prints `Paste the boat API key and press Enter:` and reads one line
  with no echo. From a pipe, it reads the first line (#12).
- Plain `kifune init` on a machine without the boat CLI asks for the key
  with a hidden prompt, instead of failing. An empty or refused key exits
  with code 1 and one line (#12).
- The MCP server instructions say that gh on the sandbox is signed in only
  when `gh_signin` is true. Before, they said so for every allowed owner.

## [0.1.0] - 2026-12-01

The first public release. kifune lets T3 Code agents run heavy work on
short-lived boat.dev sandboxes.

### Added

- `kifune up`, `down`, `list`, `exec` and `reap`, and the MCP tools
  `boat_up`, `boat_list`, `boat_down` and `boat_exec` through `kifune mcp`.
- A reaper that deletes idle, never-used, expired and untracked sandboxes.
  It runs every 60 s inside `kifune mcp`.
- `kifune init`: one setup command, interactive or `--non-interactive`. It
  stores the boat key, sets the GitHub identity, checks T3 Code, registers
  `kifune mcp` in Claude Code and Codex, and shows the risks before it
  writes anything. A second run with the same inputs changes nothing.
  `--print-plan` shows the plan and changes nothing.
- A random install id per install. `up` labels each sandbox with it, and
  `list`, the reaper's untracked sweep and `down all` act only on this
  install's sandboxes. Two machines can share one boat account.
- Layered config (flags, `KIFUNE_*` env variables, file, defaults) in the
  platform config directory, with `kifune config show`, a JSON Schema and a
  migration from the version 1 file and the old `~/.kifune` directory.
- The boat key in the OS credential store on Windows and macOS, and in a
  mode-600 file on Linux. Only `init` prints the file store warning.
- `gh` sign-in on the sandbox is opt-in (`gh_signin`). A private repo clones
  with a token that lives in one command only.
- `kifune doctor` with PASS, WARN, FAIL and INFO lines, a `fix:` command on
  each FAIL and WARN line, a key expiry warning and `--json`.
- `kifune self-update` with a SHA-256 check, and `--check` to report a newer
  release only.
- `kifune uninstall` with `--yes` and `--print-plan`.
- A supported T3 Code range (`>=0.1.13, <0.2.0`), checked by `up` and
  `doctor`, with parser fixtures for each tested version.
- Release builds for Windows, Linux and macOS through dist, with shell and
  PowerShell installers.
- A threat model, a clean-room test harness, and contributor docs.
