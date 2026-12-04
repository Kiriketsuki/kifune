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

## Scorecard

Twelve Codex runs produced nine eligible submissions. Each eligible build passed all seven CLI checks. Claude Sonnet 5.5 judged anonymous patches and CLI excerpts without the condition key, transcripts or automated scores. A fresh Claude thread graded the replacements and regraded one eligible submission after correcting its CLI excerpt.

| Condition | Run | CLI /7 | Localized /1 | Scope /1 | Regression test /1 | Total /10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A | 1 | 7 | 1 | 0 | 1 | 9 |
| A | 2 | 7 | 1 | 1 | 1 | 10 |
| A | 3 | 7 | 1 | 0 | 1 | 9 |
| B | 1 | 7 | 1 | 0 | 1 | 9 |
| B | 2 | 7 | 1 | 1 | 1 | 10 |
| B | 3 | 7 | 1 | 0 | 1 | 9 |
| C | 1 | 7 | 1 | 1 | 1 | 10 |
| C | 2 | 7 | 1 | 1 | 1 | 10 |
| C | 3 | 7 | 1 | 1 | 1 | 10 |
| **A median** | | | | | | **9** |
| **B median** | | | | | | **9** |
| **C median** | | | | | | **10** |

Every eligible patch gated peer collection, kept the original local report path and exercised cache suppression with synthetic history. The four scope deductions came from rewriting the existing card help sentence. One of those patches also rewrote the test module introduction. The trial did not establish that repository text caused those edits. This task reached the probe ceiling under all conditions. It supplies evidence about this workflow only, with no measured context-token or time savings.

## Prune decision

C wins under the registered two-point rule. Keep the repository free of new root agent instructions, skills or Cursor rules. The completed v1 spec now points to code and tests in place of its original implementation plan and closed task list. The companion brief loses its repeated implementation prompt. CI owns the format, lint, test and minimum Rust version checks. The PR template and contributing guide drop their duplicate checklist and version literal. The crate root drops the stale pointer to the deleted task list. These changes remove 8,211 net bytes from the edited text files.

Retain operator and consumer docs, threat and trust-boundary decisions, dated observations, and active design requirements. Their independent purposes remain after this one stats task. The probe now handles recurring fixture transport timeouts with bounded retries and uses one capture for the automated results and judge observations. No eligible run exposed a recurring product regression requiring a new product test or lint.
