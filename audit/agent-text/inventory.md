# Repository text inventory

Byte counts are Git blob sizes at `audit-text-a`. There were no tracked agent instruction files, skill definitions or Cursor rules. The PR template is guidance for both contributors and agents. The YAML issue template is a structured form. CI and Dependabot YAML are executable configuration.

| File | Bytes | Claims and disposition |
| --- | ---: | --- |
| `.github/pull_request_template.md` | 473 | **Restates** Cargo checks, which CI runs. **Judgment** summary, testing evidence and use of synthetic fixtures. |
| `CHANGELOG.md` | 23,018 | Release history for users and maintainers. Preserve the dates, release descriptions and upgrade context. |
| `CODE_OF_CONDUCT.md` | 535 | Community policy and reporting. Preserve. |
| `CONTRIBUTING.md` | 2,163 | **Restates** manifest package/MSRV, conventional commands, target toolchains and ignored live tests. **Enforce** MSRV in CI. CI already runs fmt, clippy and tests. **Judgment** regression coverage, recognizing account data in live fixtures, PR scope, plain prose and security reporting. |
| `README.md` | 39,428 | **Restates** command/flag list, config fields, defaults and rendering options in CLI help and schema. **Enforce** lifecycle, guard decisions, config precedence, stats privacy and output behavior in existing integration tests. **Judgment** workflow selection, when to size or tear down a sandbox, cost expectations, identity setup, interpreting stats and recovery. User-facing instructions need their own editing decision. |
| `SECURITY.md` | 5,200 | Reporting and supported releases, credential handling and deployment choices. Preserve as public policy. |
| `assets/README.md` | 2,153 | Maintainer guide for source assets, integration and regeneration. Build commands overlap the asset script. Preserve usage and provenance. |
| `assets/demo/README.md` | 5,888 | Recording and editing guidance. Preserve artistic choices and reproduction instructions. |
| `assets/sound/README.md` | 1,520 | Cue provenance and renderer usage. Preserve. |
| `docs/cleanroom.md` | 7,759 | **Restates** the script's phase sequence and cleanup implementation. **Enforce** clean PATH, installed binary, isolated config and cleanup through existing script assertions. **Judgment** prerequisite account/host selection, API-key handling, deciding when to stop on cost or cleanup failure, diagnosis. |
| `docs/measured.md` | 3,068 | **Restates** status interpretation in reaper code and fixtures. **Judgment/evidence** latency timings, rollback and reaper observations, compatibility research and host-specific caveats. Preserve dated measurements. |
| `docs/probe-2026-12-01.md` | 4,421 | **Restates** findings implemented in fixtures and compatibility code. **Judgment/evidence** historical live probe setup, outputs, limits and unresolved assumptions. Preserve evidence or trim duplicated policy independently. |
| `docs/setup.md` | 4,420 | Operator requirements, account initialization and troubleshooting. Some commands and defaults repeat help. Preserve the public setup path and manual account decisions. |
| `docs/showcase/README.md` | 2,925 | Atlas usage, fixture provenance and dataset interpretation. Preserve. |
| `docs/showcase/audio/README.md` | 4,172 | Harbour Radio usage, score interpretation and attribution. Preserve. |
| `docs/sound.md` | 2,756 | **Restates** cue catalog in assets. **Enforce on implementation** opt-in, output-channel and playback lifecycle requirements. **Judgment** intended sound moments, exclusions and open questions. The proposed playback feature has not been implemented. |
| `docs/specs/README.md` | 268 | **Judgment** navigation and status of active versus historical design notes. Revisit alongside the linked documents. |
| `docs/specs/done/kifune-brief.md` | 8,299 | **Restates** initial workflow and component design now visible in code or tests. **Judgment/evidence** candidate alternatives and original product goals. Candidate to remove redundant passages or preserve as historical context. |
| `docs/specs/done/kifune-spec.md` | 19,623 | **Restates** implemented scope, scaffold and completed checklist. **Enforce** guard, rollback, MCP and reaper behavior in existing CI coverage. **Judgment/evidence** open questions, dependency rationale, deployment assumptions, live acceptance evidence and account-isolation design. |
| `docs/specs/todo/kifune-selfserve-spec.md` | 15,528 | **Restates** discovered config values and implementation already in tree. **Enforce on implementation** planned setup and release acceptance criteria not yet covered. **Judgment** user decisions, remaining choices, scope and release tradeoffs. Preserve active requirements. |
| `docs/stats.md` | 31,762 | **Restates** event and output fields in Rust types. **Enforce** computations, age/overflow boundaries, privacy and stable output in stats tests, golden files and fixture oracles. **Judgment** denominator and metric intent, how to interpret sparse data, ownership of private information, schema compatibility and consumer integration. |
| `docs/threat-model.md` | 19,474 | **Restates** current component and auth flows. **Enforce** input guards, fail-closed decisions, peer privacy, and credential redaction through existing code/tests. **Judgment** trust boundaries, residual risks, operator choices, provider guarantees and incident response. Preserve independent security rationale. |
| `tests/fixtures/stats/README.md` | 4,967 | **Restates** generated input and computed expectation details in the generator and oracle. **Enforce** fixture and report drift with golden tests and the oracle. **Judgment** fixture design, provenance and expected update process. |

## Enforcement trace

| Topic | Executable owner |
| --- | --- |
| Rust edition and minimum version | `Cargo.toml` and the audit branch's minimum-version CI job |
| Formatting, warnings and normal tests | `.github/workflows/ci.yml` |
| Config shape, precedence and migrations | `config.schema.json`, `src/config*`, `tests/config_*.rs` |
| Sandbox lifecycle, owner scope and teardown | `tests/bootstrap_*.rs`, `tests/reaper_*.rs`, `tests/approve.rs`, `tests/guard*.rs` |
| T3 compatibility and MCP framing | `tests/t3_fixtures.rs`, `tests/t3_parse.rs`, `tests/mcp_server.rs` |
| Event schema, stats contracts and privacy | `src/events/`, `src/stats/`, `tests/events_log.rs`, `tests/stats_*.rs` |
| Clean-room preconditions and cleanup | `scripts/cleanroom.sh`, `scripts/cleanroom/lib.sh` |

The list groups related claims by subject. Before removing prose, check that the named executable owner covers the exact claim. A system test can exercise a privacy decision. It cannot record why an operator accepted a residual risk or guarantee that a boat.dev deployment still matches the documented assumptions.
