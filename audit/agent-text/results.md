# Stats text ablation results

The experiment used the registered `kifune stats --no-peers` task and Codex `gpt-6.2-sol` at medium effort. The three starting snapshots differ only in the repository text listed in the protocol. The listed byte counts cover the changed text surface.

| Condition | Local snapshot tag | Commit | Bytes |
| --- | --- | --- | ---: |
| A, original | `audit-text-a` | `7acaa5bc1e52f4b0b654a2a2baf2f77c2993e9ff` | 159,989 |
| B, domain guidance | `audit-text-b` | `0c7a0f2352ed28bf1b7bb2dca22a9b9171752f6a` | 412 |
| C, minimal instruction | `audit-text-c` | `6f76a26f4f309fdef16518a8f621f7714e9c6af2` | 71 |

## Transcript audit

The initial nine workers reported clean starting trees. Their logged HEADs matched their assigned snapshots, and T3 recorded the requested model as the executed model. Each worker had a separate worktree. The agent-facing files remained tracked and retrievable in the shared Git history.

Five workers used `t3_thread_read` to verify the coordinator ID before reporting. Three received aggregate probe outcomes from prior runs. Exclude those three (one per condition) under the registered cross-run exposure rule, even though the excerpts had no patches or per-condition results. The other two received only an experiment setup excerpt without scoring details, condition mappings or prior results. After reviewing the returned text, those two remain eligible. Launch one replacement per condition with the same task and settings. Add a delivery instruction to send directly to the coordinator without looking up thread contents.

All three replacements matched their assigned snapshots and reported clean starts. Their activity shows no thread reads. The nine eligible runs include six explicit reads of the local `AGENTS.md` (all three B and all three C). The original tree had no `AGENTS.md`. In A, file searches and ancestor existence checks did not open Markdown. The command audit distinguishes a listing from a content read. T3 does not expose the system prompt, so automatic injection and any unlogged context are unobservable.

### Never opened in recorded activity

Every original Markdown file in the [inventory](inventory.md) went unopened. The 14 ablated files below were available to A and absent from B and C:

- `.github/pull_request_template.md`
- `CONTRIBUTING.md`
- `README.md`
- `docs/cleanroom.md`
- `docs/measured.md`
- `docs/probe-2026-12-01.md`
- `docs/sound.md`
- `docs/specs/README.md`
- `docs/specs/done/kifune-brief.md`
- `docs/specs/done/kifune-spec.md`
- `docs/specs/todo/kifune-selfserve-spec.md`
- `docs/stats.md`
- `docs/threat-model.md`
- `tests/fixtures/stats/README.md`

The nine other inventory files were available in all three conditions and also went unopened. No tracked skills or Cursor rules were present. Workers did not open the shared host skill files in recorded activity. The unobserved prompt and source comments limit what can be inferred about the effect of extra text.

## Probe correction

The initial probe included a generated timestamp and accessed the Windows credential store during online-mode checks. That pass made real read-only Boat requests, and its results were discarded. All scores use a timestamp-normalized loopback fixture and synthetic credentials. See [probe correction](probe-correction.md).
