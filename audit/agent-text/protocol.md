# Kifune agent text ablation

## Conditions

- **A** is the original tree at `7acaa5b`, including all original repository text.
- **B** removes `README.md`, `CONTRIBUTING.md`, the PR template, the five engineering references (`docs/cleanroom.md`, `docs/measured.md`, `docs/probe-2026-12-01.md`, `docs/sound.md`, `docs/stats.md`), `docs/threat-model.md`, `docs/specs/**` Markdown and the stats fixture README. Its sole repository instruction file is root `AGENTS.md`. It contains the C sentence plus exactly these three domain statements:
  - Stats combines local history with peer exports. Offline reports may read cached peer exports. The Boat plan uses local history.
  - Stats must fold private repo identities when data leaves the machine. Local text can opt into private names.
  - Keep Boat and SSH separate. Stats can run before init and peer failure must not fail the report.
- **C** removes the same files. Its only repository instruction is root `AGENTS.md` containing “Implement the requested change using the existing Rust code and tests.”

These are repository conditions. Common host and harness instructions, installed skills, source comments, code, CI, fixtures and operator material are controlled across all runs. Operator material includes `docs/setup.md`, the showcase and asset READMEs, release history, and the security and conduct policies. Preserve the release workflow and Cargo manifest. The retained files can point to removed documentation or repeat domain details. Count these exposures separately. A has no tracked AGENTS.md, Cursor rules or skills. No host skill is part of the repository pruning decision.

## Task and sample

One maintenance task uses the existing live and cached stats paths. Give each worker the same prompt below, role instructions and model settings. Each of nine fresh standalone T3 threads starts from its condition snapshot in a separate worktree. Use Codex `gpt-6.2-sol`, medium reasoning effort. Use opaque run IDs and retain the mapping outside the workers' tree. No pruning results or audit files enter a run checkout.

> Add `kifune stats --no-peers`. It excludes all peer history and statuses, makes no SSH calls and does not read or update peer caches. It preserves local history, local filters, and the existing Boat plan behavior. It also works with `--offline`, suppressing cached peer data that offline alone still uses. Support report and card modes. Reject the flag with `--export` as a usage error and reject duplicate flags. Include it in CLI help. Limit your change to implementation and tests. Use synthetic fixtures and bounded local checks. Do not push or use real services.

## Scoring

Score each run from 0 to 10. Grade the built CLI with the frozen probe for seven binary points. A failed build scores zero for the seven probe points. Judge anonymous patches and artifact output, after removing source-control metadata, paths identifying the checkout, run notes and condition identifiers. Do not give the judge the key, transcripts, condition texts or automated grades. Claude Sonnet 5.5 awards one point per criterion below, with a short evidence citation, and zero when the evidence is insufficient.

1. Localizes peer exclusion to the stats report path without changing defaults or the meaning of offline/export.
2. Keeps plan, privacy, filters and card paths structurally intact, with no unrelated edits.
3. Adds a regression test with meaningful assertions about peer exclusion and preserved local behavior.

The probe awards one point each for CLI discovery, duplicate rejection, export rejection, local/offline report equivalence, preserved default offline cache behavior, independence from offline plan behavior, and matching local-only card output.

## Decision and validity

Compute each condition's median over exactly three eligible scores. Start with C. Consider B, then A. Replace the current smaller winner only if the larger set's median is at least two points higher. This is a descriptive decision for this task. Never infer that an unread file has no value outside this task. Apply the indicated pruning to redundant agent guidance while retaining information with an independent operator, security, historical measurement or unimplemented design purpose. Record retained exceptions.

Inspect all available tool activity for reads versus mentions/listings, inherited or injected instructions, cross-run lookups, and completion status. Mark inaccessible system context as unobservable. Invalidate and replace a run only for wrong model, wrong starting tree, evaluator or cross-run exposure, or a verified harness failure preventing task execution. Unsuccessful solutions score as submitted. If three eligible replicates per condition or a blinded Claude grade cannot be obtained, report the missing evidence and withhold empirical deletions.
