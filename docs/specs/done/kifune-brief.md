# kifune brief: reframe and sharpen

This file holds the /reframe and /sharpen output for `kifune-spec.md`. The implementer reads it with the spec.

## Reframe: terms that change the build

Ranked by how much each term changes the build.

1. **Control loop (reconcile).** A loop that compares the wanted state with the real state and acts to close the gap.
   - Names: the reaper. It is a reconcile loop over boat sandboxes and T3 links, not a timer that deletes.
   - Source: [Kubernetes controllers](https://kubernetes.io/docs/concepts/architecture/controller/), "controllers are control loops that watch the state of your cluster".
   - Ask for: "Reconcile state.json, boat's `kifune=1` list, and `t3 environment list` on every tick. Each side can hold an orphan."
2. **Tool execution error.** An MCP tool failure goes back as a result with `isError: true`, so the model can read it and correct itself.
   - Names: the guard refusal and the boat failures in `boat_up`.
   - Source: [MCP tools, 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/server/tools.md).
   - Ask for: "Protocol errors only for bad JSON-RPC. Every domain failure is `isError: true` text."
3. **stdio transport.** Newline-delimited JSON-RPC on stdin and stdout. Nothing else goes to stdout. Logs go to stderr.
   - Names: `kifune mcp`.
   - Source: [MCP stdio transport](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio.md).
   - Ask for: "A test that runs every tool and checks that each stdout line parses as one JSON-RPC message."
4. **Version negotiation.** In 2025-11-25 the server answers `initialize` with a version it supports. In 2026-07-28 there is no handshake: each request carries its version in `_meta`, and an unsupported version gets error `-32022` with `data.supported`.
   - Names: which Claude Code and Codex versions can talk to kifune.
   - Sources: [lifecycle 2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle), [versioning 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning.md).
   - Ask for: "Support both revisions. Test each one."
5. **Idempotency key.** A header that makes a retried create return the first sandbox, not a second billed one.
   - Names: retry of `POST /sandboxes` after a lost response.
   - Source: [boat create sandbox](https://docs.boat.dev/api/reference/sandboxes/create-sandbox.md), "safe to retry after a lost response without creating a second billable sandbox".
   - Ask for: "Send `Idempotency-Key: kifune-<uuid>` on create, and reuse it on retry."
6. **Retry-After.** The server says how long to wait before the next try.
   - Names: boat 429 and 503 replies.
   - Source: [RFC 9110 10.2.3](https://www.rfc-editor.org/rfc/rfc9110#field.retry-after), confirmed for 503. For 429, boat's own docs say the header is always present.
   - Ask for: "Honour `Retry-After`, cap total wait, and never retry a non-idempotent exec."
7. **Command injection.** Untrusted text reaches a shell and runs as a command.
   - Names: the repo name and branch go into `git clone` on the sandbox through boat exec, which runs a shell string.
   - Source: [OWASP command injection](https://community.owasp.org/attacks/Command_Injection).
   - Ask for: "Validate owner and repo against `^[A-Za-z0-9_.-]+$` and single-quote every value placed in a remote shell string. Tests use hostile names."
8. **Atomic replace.** Write a temp file, then rename it over the old one. A reader never sees half a file.
   - Names: `state.json`, which the CLI and the MCP reaper thread both write.
   - Source: [Rust `fs::rename`](https://doc.rust-lang.org/std/fs/fn.rename.html), "replacing the original file if `to` already exists". On Windows it uses `MoveFileExW`.
   - Ask for: "Temp file in the same directory, then rename. Add a lock file so two processes never write at once."
9. **Crypto provider.** The rustls backend for TLS maths. ureq 3 uses `ring` by default because "the `ring` provider has a higher chance of compiling successfully".
   - Names: the Windows GNU build with no MSVC and no cmake.
   - Source: [ureq docs](https://docs.rs/ureq/latest/ureq/).
   - Ask for: "Keep ureq default features. Do not pull in aws-lc-rs."

I opened 12 links, and all of them are cited above. I cut one claim, that aws-lc-rs needs cmake or nasm, because the rustls pages do not say so. RFC 9110 does not cover 429, so I keep it only for 503 and use boat's docs for 429.

### Neighbouring fields

- **Cloud controllers (Kubernetes, Terraform):**
  - Carries over: the wanted state is the source of truth, and the controller deletes in a fixed order.
  - Breaks: kifune has three sources of truth (state file, boat, T3), and none of them is authoritative.
  - Terms that come back: reconcile, finalizer order (unlink before delete).
- **Job runners (CI executors):**
  - Carries over: a fresh machine per job, a hard timeout, and a teardown step that always runs.
  - Breaks: the job here is an interactive agent thread, not a script.
  - Terms that come back: TTL, orphan sweep.

### Not mentioned, but it matters

- Two processes write state: the CLI and the MCP reaper thread. Use a lock.
- Clock skew: boat timestamps are UTC ISO strings. Compute idle time from local monotonic time where possible.
- Cost is visible only in boat. `kifune list` must show it, or nobody notices a leak.

## Sharpen

1. **What a top professional does that the request does not ask for.** They treat teardown as the main feature and test it first. They run one real end-to-end run on boat before trusting the mocks. They measure cold-start time and cost per run.
2. **Rawest material.** The OpenAPI file `https://docs.boat.dev/openapi/boat-v1.yaml`, real boat responses captured during T9, the T3 CLI `--help` text from v0.1.13, and the MCP schema for the chosen revisions. Not blog posts. Not the third-party t3boat code.
3. **Methods and tools.** Trait seams (`BoatApi`, `T3Cli`) with in-memory fakes for unit tests. Golden JSON fixtures from real boat responses. Table tests for the guard with hostile inputs. A stdio harness test that drives `kifune mcp` as a child process. `cargo clippy -D warnings`. A live smoke script that always runs `kifune down all` at the end.
4. **Outside check the agent cannot fake.**
   - `boat list --json` shows zero `kifune=1` sandboxes after the reaper window.
   - `t3 environment list --json` shows no kifune link.
   - Green CI on Linux and Windows.
   - The delegated child thread's test output appears in the orchestrator thread.
   - `boat usage` gives a real cost per run.

### Rewritten prompt

```
Implement kifune v1 from docs/specs/todo/kifune-spec.md in the Kiriketsuki/kifune repo, with this brief as context.

Build teardown first. Write the reaper decision function, `down`, and the up rollback, with tests, before the happy path of `up`.

Use trait seams: `BoatApi` and `T3Cli`. Unit tests use in-memory fakes. Capture real boat JSON responses during the live run (T9) as golden fixtures, with the key and any token redacted.

Guard hostile input. Validate the owner and the repo against `^[A-Za-z0-9_.-]+$`. Single-quote every value placed in a remote shell string. Test with names that hold `;`, `$()`, a space, and a newline.

MCP: support the 2025-11-25 `initialize` handshake and the 2026-07-28 per-request `_meta` version. Domain failures go back as `isError: true` results. A harness test starts `kifune mcp` as a child process and checks that every stdout line is one JSON-RPC message.

Settle the spec's open questions by experiment in T9: token-gated against public host URL, the pairing scope set, and the agent CLIs on the sandbox. Record what you saw in the README. Take the default when an experiment cannot run, and log it.

Done means:
- fmt, clippy -D warnings, and tests pass on Windows and in CI on Linux and Windows.
- One live run through a T3 orchestrator thread returns the delegated test output.
- After the idle window, `boat list --json` shows no kifune=1 sandbox and `t3 environment list --json` shows no kifune link.
- The release binary is under 5 MB.
- No boat key appears anywhere in the repo.
```

Separate ideas, out of scope here: a persistent sleeping box, GitHub `runs-on: boat`, a base snapshot to skip the T3 install.
