# kifune terminal demo

`demo.svg` is the README demo. It shows a real run of kifune v0.1.0 on a
clean boat sandbox. asciinema recorded it and svg-term-cli rendered it. No
one staged or edited the output. The recorder trims only the idle waits.

The demo shows one claim. An agent sends one heavy job to a throwaway
boat.dev sandbox in 20 to 25 s, and the sandbox goes away after.

## Files

| File | What it is |
|---|---|
| `demo.svg` | The output for the README. Animated SVG, 100x28 cells |
| `demo.cast` | The asciinema recording (asciicast v2), with the real timestamps |
| `session.sh` | The typed session that asciinema records. It types each line, then runs it |
| `demo.tape` | The same session for charmbracelet/vhs. Kept for the comparison below |
| `record.sh` | The driver. It sets up the sandbox, records both takes, and cleans up |
| `stats.svg` | The coloured `kifune stats` image in the README Daily use section. Static SVG |

## Record again

The driver needs the clean-room setup from `docs/cleanroom.md`: a boat test
key in the key file, and `bash`, `curl`, `jq`, `base64` and `sha256sum` on
the host.

1. Run `assets/demo/record.sh --only cast` from the repo root.
2. Wait about 2 minutes.
3. Read the step log in `target/demo/logs/`.
4. Check the outputs as in "Checks before a commit".

`record.sh` with no flag records both takes. `--only vhs` records only the
vhs take. `--version vX.Y.Z` installs another kifune release.

On one fresh boat sandbox, the driver:

1. Installs T3 `0.1.13` and starts `t3 serve`, as `scripts/cleanroom.sh` does.
2. Installs kifune from the public installer of the release.
3. Runs `kifune init --non-interactive --accept-risks --github-user octocat --allow-owner octocat --no-gh-signin`.
   Only this step gets the key, through the exec `env` field.
4. Installs asciinema, svg-term-cli, vhs, ttyd and the JetBrains Mono font.
5. Runs `session.sh` inside `asciinema rec --idle-time-limit 2 --cols 100 --rows 28`.
6. Renders `demo.svg` with `svg-term --window --width 100 --height 28 --padding 12`.
7. Changes the SVG font list to fonts that are 0.6 em wide (see below).
8. Copies the outputs back, and checks each SHA-256.
9. Deletes the nested sandbox and the recording sandbox, also on a failure.

If a run dies before its trap runs, run `scripts/cleanroom.sh --sweep`, then
check `boat list --json`.

### The font step

svg-term places each text run on a grid of 0.6 em per cell. It asks for
`Monaco,Consolas,Menlo,...`. Consolas is 0.55 em wide, so on Windows the
words drift apart and leave gaps. `record.sh` replaces the list with
`Menlo,Monaco,'DejaVu Sans Mono','Lucida Console','Courier New',monospace`.
Each of these fonts is 0.6 em wide.

## Tool versions

Recorded on 2026-12-01 on a boat `default` sandbox, Ubuntu 24.04.4 LTS.

| Tool | Version |
|---|---|
| kifune | 0.1.0, public installer |
| T3 | 0.1.13 |
| asciinema | 2.4.0 (apt) |
| svg-term-cli | 2.1.1 (npm) |
| vhs | 0.12.1 |
| ttyd | 1.7.7 |
| ffmpeg | 6.1.1 |
| Google Chrome | 151.0.7922.108 |

## Measured timings, 2026-12-01

From the step log of the cast take and from the cast itself:

| Measure | Value |
|---|---|
| `kifune up`, as the bash `time` line in the demo shows it | 20.8 s |
| `kifune up`, as kifune reports it (`up done`) | 20.9 s |
| Whole session, real time (last cast timestamp) | 40.7 s |
| Idle time that the 2 s limit trims | 7.1 s, over 4 gaps |
| SVG loop | 33.6 s |
| `take-cast` step in the driver log | 42 s |

The biggest real gap is 6.6 s, while `up` installs T3 on the new sandbox.
The cast keeps the real timestamps and stores `idle_time_limit: 2` in its
header. svg-term applies that limit when it renders.

The vhs take ran on its own sandbox the same day. There, `up` took 23.2 s
(`(took 23.2s)`), and the vhs render took about 89 s.

## asciinema and svg-term against vhs

Both takes ran the same session, for real, on 2026-12-01.

| Measure | asciinema and svg-term (`demo.svg`) | vhs (`demo-vhs.gif`) |
|---|---|---|
| Size | 357,782 bytes | 1,035,507 bytes |
| Sharpness at 2x | Sharp. The SVG is vector text | Soft. The GIF is 1010x590 pixels |
| Loop length | 33.6 s | 43.4 s |
| Visible rows | 28 | About 21 at this size |
| Real waits | Trimmed to 2 s each by the cast `idle_time_limit` | Shown in full. vhs has no idle limit |
| Text font | The font of the viewer | JetBrains Mono, fixed in the pixels |

The repo keeps `demo.svg`. It is a third of the size, it stays sharp on a
high-density screen, and it trims the waits with the recorder's own idle
limit. The GIF is not in the repo. Run `record.sh --only vhs` to make it
again from `demo.tape`.

## Checks before a commit

1. Scan every text file in `assets/demo/` with `rg -i -e "<pattern>"`. The
   pattern covers the owner's names, host user paths, boat key shapes
   (`boat_` and 20 or more characters) and GitHub token shapes. The PR that
   added this folder (issue #5) quotes the full pattern. This file does not
   hold it, because the scan would then find it here. It must find nothing.
   In ripgrep, give the pattern with `-e`. The `-E` flag means
   `--encoding`, not "extended regex".
2. Render at least 6 frames of the SVG to PNG, and read each one. Look for a
   key, a token, a user name or a host path.
3. Check that `boat list --json` shows no sandbox of the run.

## Make the stats image again

`stats.svg` shows `kifune stats` on the fixture log in
`tests/fixtures/stats`. The colours are the real escape codes of
`--color always`. `scripts/ansi_svg.py` turns them into SVG, because
GitHub shows no colour in a code block.

1. Copy `tests/fixtures/stats/events.jsonl` into an empty directory.
2. Set `KIFUNE_HOME` to that directory and `COLORTERM` to `truecolor`.
3. Run `kifune stats --offline --color always > stats.ansi`.
4. Run `python3 scripts/ansi_svg.py --sections Totals,Speed,Records,Health < stats.ansi > assets/demo/stats.svg`.
