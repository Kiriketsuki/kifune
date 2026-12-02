# Sound cues: design note

Status: proposal. kifune has no `--sound` flag yet. This note sets the
rules for one before any code lands. Issue #90 tracks the note.

## Goal

A person who starts `kifune up` and turns to other work hears when the
sandbox links, when the job ends and how it ended. The cues are short and
quiet. They never reach an agent, a pipe or a script.

## The cues

The five files in [`assets/sound/`](../assets/sound/README.md) are the
only sounds. Each one plays at most once for each event.

| Cue | Event |
|---|---|
| `start` | `kifune up` passes the guard and starts to create the sandbox |
| `link` | The `link` step of `kifune up` succeeds |
| `pass` | `kifune down --outcome pass` records a pass |
| `fail` | `kifune up` fails a step, or `kifune down --outcome fail` records a fail |
| `reap` | `kifune down` with no pass or fail outcome deletes a sandbox, or `kifune reap` deletes one or more sandboxes |

A cancel outcome plays `reap`. A rollback after a failed step plays `fail`
only, not `reap` as well.

## When kifune plays a cue

Sound is off by default. kifune plays a cue only when every rule below is
true:

1. The user passes `--sound` on the command line.
2. `NO_SOUND` is not set, or it is set to an empty value. A non-empty
   `NO_SOUND` wins over `--sound`, as `NO_COLOR` wins over colour.
3. The command is not `kifune mcp`. The MCP server never plays sound, so
   an agent cannot make noise on the user's machine.
4. The command has no `--json` and no `--export`. Machine output stays
   silent.
5. stdout and stderr are both terminals. A pipe, a redirect or a CI log
   stays silent.

kifune checks these rules once, before the command starts. If a rule
fails, kifune does not load the cue data.

## Playback

- kifune embeds the five OGG files in the binary. It reads no sound file
  from disk, so a user cannot swap in other audio through a path.
- Playback runs on a separate thread. A cue never delays a step and
  never changes the exit code.
- If the audio device is missing or busy, kifune skips the cue and says
  nothing. A missing cue is not an error.
- At exit, kifune waits for a playing cue for at most 1 s, then stops it.

## Out of scope

- No config key in the first version. `--sound` is a per-run choice.
- No sound for `kifune stats`, `list`, `doctor` or `config`.
- No volume control. The cues come out of `synth.py` at a fixed, quiet
  level.

## Open questions

- Which audio crate? `rodio` with only its Vorbis decoder is the likely
  choice. It adds to the binary size, so measure the release build
  before and after.
- Linux builds today need no system audio library. ALSA support adds a
  build dependency on `libasound2-dev`. A Cargo feature can keep it out
  of the default build.
