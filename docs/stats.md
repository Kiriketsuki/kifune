# kifune stats: the stat catalog

`kifune stats` reads `events.jsonl` in the kifune data dir and prints
numbers about how this install uses kifune and boat. This file defines
each stat. It also lists the events that each stat needs, the empty state,
and the stats that were cut.

The stats are pure functions in `src/stats`. `tests/stats_sections.rs`
checks the worth-it, money and health sections on a small two-machine
log, with the hand count of each value in the comment on its `log`. The
golden tests in
`tests/stats_golden.rs` check each stat on the fixture in
`tests/fixtures/stats`. Its README gives each expected value with the
hand count.

## The event log

kifune appends one JSON line per event to `events.jsonl`. The file sits
next to `state.json` in the data dir. It follows the same rules as the
state file: same directory, same lock, no rotation. `kifune uninstall`
deletes it with the rest of the data dir. kifune sends nothing from the
log to boat. The one thing that leaves the machine is the stats card of
`kifune stats --publish`, which holds totals only. See
[Stats card](#stats-card). A peer in `peers` reads it over SSH with
`kifune stats --export`, which drops each explicit reason. See
[Peers](#peers).

Every line carries these fields:

| Field | Meaning |
|---|---|
| `v` | The schema version, now `1`. The reader skips any other version |
| `install_id` | The install that wrote the line |
| `at` | Unix seconds when kifune wrote the line |
| `tz_offset_min` | The local UTC offset at `at`, in minutes. East is positive |
| `kind` | `up`, `delegate`, `down` or `explicit` |

| Kind | Written by | Fields |
|---|---|---|
| `up` | Every `kifune up` and `boat_up` call, when it ends | `sandbox_id` (null before `create`), `repo`, `git_ref`, `sandbox_type`, `steps` (name and ms per step, with a repeated step summed), `total_ms`, `failed_step` (null on success). From v0.3.0, also these optional fields: `job_kind`, `job_label`, `load_1m_x100`, `free_ram_mib`, `governor_busy`, `governor_slots`, `error_code`, `error_message`. See [Job and machine fields](#job-and-machine-fields) |
| `delegate` | Every teardown of a sandbox where the reaper saw thread activity, just before the `down` line | `sandbox_id`, `repo`, `first_activity`, `last_activity` |
| `down` | Every successful delete: `kifune down`, `boat_down`, the reaper and the `up` rollback | `sandbox_id`, `repo`, `reason`, `cost_micros`, `cost_source`, `lifetime_secs`, `idle_secs`, and from v0.3.0 an optional `outcome` |
| `explicit` | Every `up` for an owner in `explicit_owners` that passed the guard, before any network call | `repo`, `github_user` (the account whose token clones the repo), `reason` (the user's request, at most 2000 characters), `grant` (the id of the `kifune approve` grant that allowed the run. Lines from kifune before #19 lack it. `--export` keeps it) |

### Job and machine fields

kifune v0.3.0 adds these fields. Each one is left out when it has no
value, so a v0.2.1 line still reads. An unknown `job_kind` word reads as
`other`. An unknown `outcome` word and any value of the wrong type read
as empty.

| Field | Line | Meaning |
|---|---|---|
| `job_kind` | `up` | `test`, `build`, `lint`, `bench` or `other`, from `--job` or the `job` tool input |
| `job_label` | `up` | `other`, `<tool>` or `<tool> <subcommand>`, from the fixed vocabulary below, such as `cargo test` |
| `load_1m_x100` | `up` | The 1 minute load average times 100. Linux and macOS |
| `free_ram_mib` | `up` | The available RAM in MiB. Linux and Windows |
| `governor_busy` | `up` | The held slot files in `~/.local/share/agent-governor/slots`. Linux |
| `governor_slots` | `up` | The slot files in that dir, busy or free. Linux |
| `error_code` | `up` | The boat error code when `create` failed, such as `subscription_required` |
| `error_message` | `up` | The boat error message when `create` failed. kifune runs `redact` on it, removes control characters and cuts it to 200 characters. It comes from the `message` field of a JSON error, never from a raw response body |
| `outcome` | `down` | `pass`, `fail` or `cancel`, from `--outcome` or the `outcome` tool input |

kifune never stores the job text. It keeps the text in memory only to
find the kind and the label. The label comes from a fixed vocabulary that
kifune owns, so kifune never copies a word from the job text:

1. kifune reads the words of the first line, from the left. The first word
   whose basename, without `.exe`, is in the tool list is the program.
2. If the next word is in the subcommand list, the label is
   `<program> <subcommand>`. Otherwise it is the program alone.
3. With no program from the list, the label is `other`.

Tools: `cargo`, `rustc`, `go`, `npm`, `pnpm`, `yarn`, `bun`, `deno`,
`node`, `npx`, `python`, `python3`, `pytest`, `uv`, `tox`, `make`,
`cmake`, `ninja`, `bazel`, `gradle`, `mvn`, `dotnet`, `docker`, `podman`,
`tsc`, `vitest`, `jest`, `playwright`, `eslint`, `ruff`, `mypy`,
`clippy-driver`.

Subcommands: `test`, `build`, `check`, `clippy`, `bench`, `run`, `lint`,
`fmt`, `install`, `ci`, `compose`, `exec`, `nextest`, `doc`.

So `cargo test --workspace` gives `cargo test`, `npm run build` gives
`npm run`, and `mysql -phunter2 db` gives `other`. The kind comes from
the program, such as `pytest`, then from the subcommand, such as `bench`,
and then from the words of the job.

Appends hold `state.lock`, so a CLI line never mixes with a reaper line.
kifune never rewrites a past line. The reader skips a torn last line, an
unknown version and an unknown kind. A retried `down` can write a second
line for the same sandbox. The reader keeps one `down` line per sandbox:
a line with a cost beats one without, any reason beats `gone`, and then
the earliest line wins.

kifune stamps `at` inside the lock, so the line order matches the time
order. A write after a torn line first ends that line, so the new line
stays whole. The reader reads the file line by line and skips a line
that is not UTF-8.

### Roll-over and history

The log rolls over to `events.jsonl.1` at 10 MB, and kifune keeps one
rolled file. A line is about 500 bytes, so the two files hold about 40,000
events. `kifune stats` reads both.

- **A failed roll-over never stops the log.** On Windows an antivirus scan
  or the indexer can hold the file open, and the rename fails. kifune then
  prints a warning and appends to the current file. The next append tries
  the roll-over again.
- **`stats` takes no lock.** It reads `.1`, then the current file, and
  then checks that `.1` did not change. A roll-over in between changes the
  size or the time of `.1`, so `stats` reads both files again, up to three
  times.
- **A second roll-over drops the oldest events.** Totals, records and
  streaks then cover only the events still in the two files. When `.1`
  exists, the report header says `since <date>, the oldest event kept`
  in place of `all time`. `--json` gives `log_rotated` and `log_since`.

### Lost lines

A failed log write is tried three times, then prints a warning. It never
stops a delete or an `up`. A crash between the delete and the write loses
that one line.

kifune does not write a pending `down` marker before the delete. The
marker would close the crash window above, but it costs more than it saves:

- The marker is a `state.json` write on the delete path. The state lock
  can make that write wait up to 10 s, and no stats work may delay a
  delete that costs money.
- A sandbox that state does not track has no entry to carry the marker.
  It would need a new list in the state schema.
- An older kifune that runs during an update rewrites `state.json` and
  drops fields it does not know, so the marker can vanish anyway.
- The window it closes is short: one local file append right after the
  delete. The retries already cover a failed append.

The `explicit` line is the one exception to the rule that a failed write
never stops an `up`. It is the audit record of an explicit request, so
`up` writes it once, before any network call, and stops when the write
fails. The same `up` still writes its `up` line when
it ends. An older kifune skips the `explicit` kind, like any unknown kind.

### Reasons

| `reason` | Meaning | Group in the report |
|---|---|---|
| `user` | `kifune down` or the `boat_down` tool | you |
| `idle` | The reaper saw no thread activity for the idle window | idle reaper |
| `never_used` | The reaper saw no thread and no exec for one idle window (three windows before #47) | idle reaper |
| `ttl` | The sandbox passed its time to live | ttl |
| `gone` | boat no longer listed the sandbox | other |
| `untracked` | boat listed a sandbox of this install that state did not track | other |
| `rollback` | A failed `up` deleted the sandbox that it made | other |

### Cost

Just before the delete, kifune reads the cost in this order:

1. `GET /sandboxes/{id}/usage`. boat counts these dollars from the sandbox
   `createdAt`. The call has a 3 s timeout and no retry. `cost_source` is
   `usage`.
2. The `include=cost` field of the first page of the sandbox list. kifune
   reads it only when step 1 gives no cost or state has no entry. The call
   has a 2 s timeout and no retry. `cost_source` is `list`.
3. Nothing. `cost_micros` is null and `cost_source` is `none`.

The two reads delay a delete by 5 s at most. A `gone` sandbox always gets
`none` and makes no boat read, because boat no longer lists it.

**The list cost has a window gap.** The probe of 2026-12-01 showed that the
list cost carries `"since": "<today>T00:00:00Z"`. boat counts it from UTC
midnight, not from `createdAt`. A sandbox that lives across UTC midnight
then reads low. The usage endpoint has no such gap, so it is the primary
source. `--json` shows the count per source in `totals.cost_sources`.

kifune keeps money as integer micro-USD, so every sum is exact.

### Time zones

Each line stores the local UTC offset at the time kifune wrote it. Hours,
weekdays and dates use that offset. A punch card stays right after the
user moves to another zone. kifune reads the offset from the OS:
`localtime_r` on Unix and `GetTimeZoneInformation` on Windows. A failed
read gives 0, which reads the time as UTC.

## The stats

"Run" means an `up` attempt that got past the guard. A guard refusal made
no sandbox, so it is not a run. The report counts refusals on their own.

### Totals

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| runs | `up` attempts past the guard | `up` | 0 |
| linked | Runs that ended with a linked sandbox | `up` | 0 |
| failed, by step | Runs that failed, by the step that failed | `up` | `no failures` |
| refused | Guard refusals. Not runs | `up` | not shown |
| explicit runs | Runs for an owner in `explicit_owners` (JSON only). The text report never shows a reason | `explicit` | 0 |
| sandboxes | Sandboxes deleted. Retries count once | `down` | 0 |
| boat time | The summed lifetime of the deleted sandboxes | `down` | `0s` |
| cost | The summed cost of the deleted sandboxes with a known cost | `down` | `$0.0000` |
| cost sources | Deleted sandboxes per `cost_source` (JSON only) | `down` | `{}` |

### Speed

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| link p50, p95, max | The time from the `up` call to a linked sandbox, by nearest rank | `up` | `link  -` |
| link histogram | Linked runs per time bucket: 0, 20, 30, 40, 50, 60, 90 and 120+ s. The text shows the buckets from the first non-empty one to the last | `up` | no rows |
| job p50, p95, max | The time from the first to the last thread activity that the reaper saw | `delegate` | `job   - (no delegated work seen)` |
| laptop relief | The summed job time. That work ran on boat, not on this machine. It is an estimate: the same work can take a different time locally | `delegate` | `~0s` |

Nearest rank: sort the n values, take rank `ceil(p / 100 * n)`. Each
result is a real sample value.

A job needs the reaper. The MCP server runs it every minute, and
`kifune reap` runs it once. A sandbox that no reaper pass saw busy has no
`delegate` line, so its job time is unknown, not zero.

### Records

Each record names its value, its local date and its repo. On a tie, the
earliest run holds the record.

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| fastest link | The shortest link time | `up` | `-` |
| longest job | The longest job time | `delegate`, `down` | `-` |
| cheapest run | The lowest known cost of one sandbox | `down` | `-` |
| priciest run | The highest known cost of one sandbox | `down` | `-` |

### Habits (local time)

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| punch card | Runs by local weekday (Monday first) and local hour. The cells sum to the run count | `up` | all dots |
| active days | Distinct local days with at least one run | `up` | 0 |
| current streak | Back-to-back active days that end today, or yesterday when today has no run yet | `up` | `0d` |
| longest streak | The longest run of back-to-back active days | `up` | `0d` |
| busiest day | The local day with the most runs. The earliest day wins a tie | `up` | `-` |
| top repos | Up to 5 repos by run count, with their cost and a bar | `up`, `down` | no rows |

### Teardown

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| by reason | Deleted sandboxes per reason, with the share and a bar | `down` | no rows |
| ended by (dense only) | The share per group: you, idle reaper, ttl, other | `down` | all 0% |
| median idle before a reap | The median seconds from the last activity to an `idle` or `never_used` delete. It is the nearest-rank p50, so an even count gives the lower of the two middle values | `down` | `-` |

### Unit economics

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| cost per sandbox | The total known cost over the sandboxes with a known cost | `down` | `-` |
| cost per job-minute (sandboxes with a job only) | The cost of the sandboxes with a job only, over their summed job minutes. A sandbox with no job adds neither cost nor minutes | `down`, `delegate` | `-` |

### The plan

The `Plan` section is live data from boat, not from the log. `kifune
stats` reads `GET /limits` and `GET /me` with the stored key. The key
needs the `account.read` scope. The two calls have a timeout of 3 s and
2 s, and no retry. The section counts the use of every machine and every
key of the account.

- `--offline`, a missing config and a missing key skip the calls. The text
  report then prints no plan line, and `--json` gives `"status":
  "skipped"`.
- When `/limits` fails or times out, the report prints one line,
  `plan: unavailable (<reason>)`, and keeps the rest. A 401 or 403 names
  the `account.read` scope.
- When only `/me` fails, the plan shows and the account stays unknown.
- The plan shows with an empty log too, after the empty-state line.

| Field | Meaning | Source |
|---|---|---|
| `login` | The boat login of the key. The text report shows the email only when `/me` has no login. `--json` never prints the email | `/me` `user` |
| `plan_key`, `access_tier` | The plan, such as `box_20`, and the tier, such as `trial` | `sandboxPlanKey`, `accessTier` |
| `quota_secs`, `remaining_secs` | The included VM time of the period and what is left, in seconds of a `default` machine. Both come from one source | `subscriptionQuotaSeconds` and `subscriptionRemainingSeconds` when boat sends both, else `planIncluded.vmHours` and `vmHoursRemaining` when boat sends both |
| `used_secs` | `quota_secs` minus `remaining_secs`. kifune does not read `creditUsedSeconds`, because it counts more than this period | derived |
| `period_start`, `period_end` | Local dates. boat sends no start, so kifune takes the end minus one calendar month. A day past the end of the shorter month moves back to its last day | `planIncluded.periodEnd` |
| `last_24h_secs` | VM time in the last 24 h | `last24hUsageSeconds` |
| `avg_per_day_secs` | `used_secs` per day since `period_start`, over at least one hour | derived |
| `forecast_24h`, `forecast_avg` | When `remaining_secs` runs out at the 24 h rate and at the average. `kind` is `runs_out` (with `date`), `lasts_past_period_end`, `exhausted` or `unknown` | derived |
| `starts` | `unlimited`, and `day`, `hour`, `minute`: each null or `limit`, `used`, `remaining`, `resets_at` (null when boat sends no reset time) | `starts` |
| `wallet_micros` | The wallet balance in micro-USD. Below zero during a grace period | `wallet.balanceDollars` |
| `extra_starts` | Whether the wallet pays for starts above the limits | `keepGoing.enabled`, else whether `startLimitsWithWallet` is set |
| `can_start`, `blocked_reason`, `block`, `warning` | The block that boat reports. `block.kind` is `billing` (a set `blockedReason`, `fix: boat billing`), `start_window` (a refused start with a full start window, `fix: wait`. `window` is `unknown` when boat says a window is full but not which one) or `other` (`canStart: false` for another reason, `fix: boat billing`) | `canStart`, `blockedReason`, `startBlockedReason`, `startWindowFull`, `starts.*.remaining` |
| `kifune_secs`, `kifune_share_pct` | The lifetime of the sandboxes that this machine deleted in this period, and its share of `used_secs` | `down` lines |

### Worth it

The rows are per machine. A machine is the short host name of the install
that wrote the line: this machine, or a peer. See [Peers](#peers).

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| jobs, job time moved | The deleted sandboxes with a job time, and their summed job time. That work left the machine | `delegate`, `down` | `- (no runs)` |
| load p50 | The nearest-rank p50 of `load_1m_x100` over the linked runs. A machine with no load data shows `-` | `up` | `-` |
| slots | The linked runs per governor level, such as `3 of 5 busy x4`, busiest first, at most 3 levels. `full` counts the runs that left while every slot was busy | `up` | `no governor data` |
| cost per laptop-hour | The cost of the sandboxes with a cost and a job, over their job hours. It is an estimate: the same work can take a different time on the laptop | `down`, `delegate` | `-` |

### Money

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| by repo, by machine, by job kind | The summed known cost and the deleted sandboxes per group, most cost first, at most 5 rows. A sandbox whose `up` line has no job kind counts as `unset` | `down`, `up` | `- (no deleted sandboxes)` |
| by week | The cost and the deleted sandboxes per local week, Monday first. The trend starts at the week of the oldest delete, at most 8 weeks back, and ends this week | `down` | no rows |
| idle cost | Each sandbox adds `cost * min(idle, lifetime) / lifetime`, rounded half up. `idle` is the time after the last thread activity. It is an estimate | `down` | `$0.0000` |

### Health

| Stat | Meaning | Events | Empty state |
|---|---|---|---|
| step runs, failed | Per `up` step, the runs that reached it and the runs that failed in it. The rate is `failed / runs`. Guard refusals are not runs | `up` | `- (no runs)` |
| step p50 | The nearest-rank p50 of the step time in the runs that passed the step | `up` | `-` |
| link time by week | The linked runs and their p50 link time per local week, with the same window as the cost trend | `up` | no rows |
| outcomes | The deleted sandboxes per `outcome`. `not reported` counts the ones with none, such as each reaper delete | `down` | all 0 |

### Private work

A repo whose owner is in `explicit_owners`, or that an `explicit` line
names, is private work. The report folds each private repo into one group
named `private work` in every per-repo field: the top repos, the records,
`cost_by_repo` and `money.by_repo`. The `--repo` filter still matches the
real name, and the scope line then shows `private work`.

- `--json` always folds, so the stats card never reads a private repo.
  `private_folded` is `true`.
- `--show-private` names the private repos in the terminal only.

## Peers

### Pair two installations

Release builds include a stats-only helper based on Tailcat. Run
`kifune stats peer invite` on each machine and exchange the printed
invitations through a private, trusted channel. An invitation includes a
pre-shared key. Each machine must approve the other separately.

On each machine, run `kifune stats peer pair <name> --enable-listener`
and paste the invitation from the other machine at the prompt. The flag
authorizes a user login listener. The listener starts immediately and
can answer while all terminals are closed. It uses Task Scheduler on
Windows, LaunchAgents on macOS, and the systemd user manager on Linux.
Use one private profile directory per installation.

`kifune stats` requests one export from each paired peer. `--offline`
uses the last good results. Inviting, pairing, idle time, login, and
`stats --export` make zero stats pulls. Tailcat may contact its relay
infrastructure and exchange connectivity traffic at startup and while
idle. The listener only reads and sends an export in response to an
authenticated request.

Run `kifune stats peer revoke <name>` to remove an identity from this
installation's allowlist and clear its cached export. The last
revocation unregisters the listener. `kifune uninstall` unregisters
the listener and removes the local identity, invitations, and caches.
`kifune stats peer notices` prints the bundled Tailcat and Tailscale
license notices.

`kifune self-update` refreshes the listener while keeping the pairing
identity and cache. After replacing the executable manually, run
`kifune stats peer refresh` to apply the new listener immediately. An
online stats command also applies a pending refresh. Refreshing the
listener makes zero stats pulls.

### Existing SSH peers

`peers = ["kiwork"]` in the config names other machines reachable by SSH.
For each peer, `kifune stats` runs this, all peers at once:

```sh
ssh -o BatchMode=yes -o ConnectTimeout=5 kiwork kifune stats --export
```

- The whole call stops after 10 s, and kifune keeps at most 64 MiB of
  its output. It stops reading at the cap, fails the read with
  `too_large`, and keeps the old cache. A peer name must match `[A-Za-z0-9_][A-Za-z0-9_.-]*`, so
  SSH never reads it as an option.
- `--export` prints one `private_owners` line, then the local log, both
  files, as JSON lines. It reads no peer and no cache, so two peers never
  loop. Each `explicit` line keeps its repo and account, and its `reason`
  becomes `""`. An older reader skips the owners line as an unknown kind
  and still parses every event.
- The owners line names the explicit owners of the peer. With a config
  that did not load, it also names every owner in the peer log outside
  `allowed_owners`. The reader adds them to its private owners.
- The reader strips control characters and escape sequences from every
  peer string, and drops a peer event more than one day in the future.
- A good read replaces `peers/<peer>.jsonl` in the data dir through a
  temp file with the process id in its name and a rename. The file name
  is the full peer name in lower case, so two peers never share a cache.
  `kifune uninstall` deletes the `peers` dir.
- The report names a peer by its short host name. When two peers, or a
  peer and this machine, share a short name, each such peer gets the short
  name plus an index in the order of the full names, such as `kiwork-2`.
  This machine counts as index 1. The report never holds a full host
  name. kifune reads a peer named twice, in any case, once.
- kifune drops a peer line whose `tz_offset_min` is outside -840 to 840.
- A failed read uses that cache, and the `Machines` section marks the peer
  `stale` with the age of the cache and one note. With no cache the peer
  shows `no data`. No peer read fails the command.
- A peer that runs a kifune before v0.3.0 exits 2 on `--export`. The note
  says to run `kifune self-update` there. Exit 127 says kifune is not on
  the SSH `PATH` of the peer. Any other failure says that SSH failed.
  Each note is a fixed phrase with the report name of the peer, and never
  quotes the SSH error, which can name the full host.
- Exit 0 with no output is a failed read (`empty_export`), and the old
  cache stays. A real export always starts with its owners line, even
  on a machine with no events.
- `--offline` skips peer connections and uses the caches.
- The peers and the explicit owners come from the config without the
  `init` gate, so `KIFUNE_PEERS=kiwork kifune stats` works before
  `kifune init` too.
- A config that does not load never makes a private repo public. stats
  prints one note line on stderr and reads the config file as plain JSON.
  It keeps `peers` and `explicit_owners` from the file when they read
  cleanly and no env variable or `--config-set` flag sets
  `explicit_owners`. Otherwise every
  repo of an owner outside `allowed_owners` is private, and with no
  readable `allowed_owners` every repo is private.
- The local log claims its install ids first. A peer line from an install
  id that this machine or an earlier peer owns is dropped with a
  `shared_install_id` note, so a peer that points back at this machine
  counts nothing twice. `events` counts the lines that the report used.
- The `Plan` section still reads the local log only, because
  `kifune_secs` counts what this machine deleted.

## Stats card

`kifune stats --card <path.svg>` writes the card as one SVG, and an HTML
page with the same name and `.html` next to it. Add `--card-theme ocean`
for an engraved seascape on both local files. `kifune stats --publish`
puts the SVG in a secret gist. Both flags refuse `--json`, `--export` and
`--show-private`, and always fold private work.

The card reads the `--json` report through one allow-list in
`src/stats/card.rs`. Each field is a number. A string in an allowed slot
reads as absent. The card reads the plan `status` only to compare it with
`live`.

| Tile | `--json` field |
|---|---|
| runs | `totals.runs` |
| hours saved | `laptop_relief_secs_estimate`, as hours with one decimal |
| cost | `totals.cost_micros` |
| link p50 | `link_ms.p50` |
| streak | `habits.streaks.current` |
| plan hours left | `plan.remaining_secs` when `plan.status` is `live`, else `-` |
| as of | `generated_at` and `tz_offset_min`, as a local date |

So the card never holds a repo name, a host name, a boat login or email,
a GitHub account, a path, a key, a token, an install id or a reason.

The card is a dusk panel in the brand palette with the boat mark and the
pixel font of `assets/brand`. The panel is opaque with a light border, so
it reads on a light and a dark page. The SVG is 640 by 256 and has no
script, link or font file.

### Publish

`kifune stats --publish` runs these steps:

1. Print the card summary, the account and the gist id.
2. Without a stored `stats_gist_id` and without `--yes`, stop. No `gh`
   call runs.
3. Read the token with `gh auth token --hostname github.com --user
   <github_user>`. The call has the 10 s limit of #21. With no token, stop
   with the fix line `gh auth login --hostname github.com`.
4. Run `gh api --hostname github.com user` with the token in `GH_TOKEN`.
   If the login is not `github_user`, stop.
5. With a stored id, read the gist and check that `github_user` owns it.
   Then `PATCH` it. A gist that is gone stops the publish. kifune never
   makes a second gist in its place. Remove `stats_gist_id` to start over.
6. With no stored id, `POST` a new gist with `public: false`, and write
   its id to `stats_gist_id`. If that write fails, kifune prints the id
   and the line to add by hand.
7. Print `https://gist.githubusercontent.com/<github_user>/<id>/raw/kifune-stats.svg`.
   The URL names no revision, so it serves the newest card.

The token goes to `gh` only in `GH_TOKEN`, never in argv. The request body
goes to `gh api --input -` on stdin, so it never sits in a temp file and
never reaches argv, where a Windows command line is too short for it. A
`gh` that does not start gives `cannot run gh`, not a missing token. The
card clamps `generated_at` to the end of the year 9999, so the date stays
four digits. A secret gist is unlisted, not private.

## Cut stats

| Candidate | Why it was cut |
|---|---|
| Tokens per job | The agent logs exist for Claude Code only, the format is private, and a plain sum double counts. See the probe note below |

### Probe: tokens per job (2026-12-01)

The probe ran one delegated Claude Code task on a real sandbox, then read
`~/.claude/projects/<project>/<session>.jsonl` before `down`. The data
exists, but it does not support an honest stat:

- Only Claude Code wrote a log. The sandbox had no `~/.codex/sessions`.
  The other agent CLIs that boat ships each keep their own format. A stat
  that counts only one agent would mislead.
- The format is private and undocumented. Each line has about 80 internal
  keys, and the usage object sits under `message.usage`.
- The log repeats the usage of one message on several lines: 12 usage
  lines for 8 distinct message ids. A plain sum overcounts, so a reader
  must deduplicate by message id. That rule rests on an internal detail.
- The read needs one more remote exec before each delete. The reaper
  deletes idle sandboxes, and a `gone` sandbox has no shell to read.

kifune can add the stat when the agent CLIs publish a usage export.

## Output

- `kifune stats` prints the sectioned report. `--style dense` prints the
  one-screen report. Both fit in 80 columns.
- The report uses Unicode block characters. It falls back to ASCII with
  `--ascii`, with `TERM=dumb`, or on Unix with a locale without UTF-8.
- `--since <YYYY-MM-DD>` keeps the lines on or after that local day.
  `--since 7d` and `--since 30d` keep the last 7 or 30 local days, today
  included. `--since all` keeps every line. `--repo <owner/name>` keeps
  one repo. `--machine <host>` keeps one machine, by its short host name.
- The sectioned layout adds `Worth it`, `Money` and `Health`, and
  `Machines` when the config names a peer. The dense layout adds only the
  peer lines.
- With no runs and no deletes, `kifune stats` prints one line and exits 0.
  A live plan follows that line.
- The plan goes after the scope line. The sectioned layout gives it the
  heading `Plan (live from boat)`. The dense layout gives it two lines.
  `--offline` skips it.

### `--json` schema, version 1

`kifune stats --json` prints one object. A change that removes or renames a
field raises `schema`. A new field does not.

| Field | Type |
|---|---|
| `schema` | number, now 1 |
| `generated_at` | unix seconds |
| `tz_offset_min` | number |
| `since`, `repo` | string or null: the filters |
| `log_rotated` | true when the log has rolled over, so the report may not cover all time |
| `log_since` | string or null: the local date of the oldest event in the log |
| `totals` | `runs`, `refused`, `explicit_runs`, `linked`, `failed`, `failures_by_step` (object of step to count), `sandboxes_deleted`, `sandbox_seconds`, `cost_micros`, `sandboxes_with_cost`, `cost_sources` (object of `usage`, `list`, `none` to count) |
| `link_ms`, `job_secs` | null, or `count`, `p50`, `p95`, `max` |
| `link_histogram` | array of `lo_secs`, `hi_secs` (null for the open bucket), `count` |
| `records` | `fastest_link_ms`, `longest_job_secs`, `cheapest_run_micros`, `priciest_run_micros`: each null or `value`, `date`, `repo` |
| `habits` | `punch_card` (7 rows of 24 counts, Monday first), `active_days`, `streaks` (`current`, `longest`), `busiest_day` (null or `date`, `runs`), `top_repos` (array of `repo`, `runs`, `cost_micros`) |
| `teardown` | `by_reason` (object of reason to count), `median_idle_before_reap_secs` |
| `laptop_relief_secs_estimate` | number |
| `unit` | `cost_per_sandbox_micros` (sandboxes with a known cost), `cost_per_job_minute_micros` (sandboxes with a job only): each a number or null |
| `cost_by_repo` | object of repo to micro-USD |
| `machine` | string or null: the `--machine` filter |
| `worth_it` | `machines` (array of `machine`, `jobs`, `job_secs`, `linked_runs`, `load_1m_p50_x100`, `governor` (array of `busy`, `slots`, `runs`), `left_full_governor`, `cost_per_laptop_hour_micros`), `job_secs`, `cost_per_laptop_hour_micros` |
| `money` | `by_repo`, `by_machine`, `by_job_kind` (arrays of `name`, `cost_micros`, `sandboxes`), `weekly` (array of `week`, `cost_micros`, `sandboxes`), `idle_cost_micros`, `idle_secs` |
| `health` | `steps` (array of `step`, `runs`, `failed`, `p50_ms`), `link_weekly` (array of `week`, `linked`, `p50_ms`), `outcomes` (`pass`, `fail`, `cancel`, `unset`) |
| `private_folded` | true when each private repo shows as `private work`. Always true for `--json` |
| `peers` | array of `name`, `state` (`live`, `stale` or `missing`), `age_secs`, `events` (counted after the merge), `notes` (array of codes: `ssh_failed`, `timeout`, `old_kifune`, `not_on_path`, `cache_write`, `too_large`, `offline`, `shared_install_id`). The note text shows in the terminal only, because it can hold a host name, an address or a path |
| `plan` | absent, or an object tagged by `status`. `live` carries the fields of [The plan](#the-plan). `unavailable` and `skipped` carry `reason` |

## Voyage atlas

Open the [offline passage atlas](showcase/README.md) to explore a local `kifune stats --export` file as a fleet chart and board individual voyages.

## Harbour Radio

Open [Harbour Radio](showcase/audio/README.md) to hear a local `kifune stats --export` file as music. Each sandbox is a boat, and each step, job and teardown plays its own motif.
