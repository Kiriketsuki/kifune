# Measured behaviour

These results come from live runs on 2026-12-01 with T3 Code 0.1.13 on both
ends and the boat sandbox type `default`.

## `kifune up` step timings

Each value is the step start, in seconds after `up` began, from the stderr
progress lines. These runs came before the `gh-login` step existed, so a
current run has one more step between `link` and `clone`.

| Step | Run 1 | Run 2 | Rollback run |
|---|---|---|---|
| create | 0.3 | 0.3 | 0.3 |
| wait-ready | 1.2 | 1.2 | 1.1 |
| install-t3 | 3.7 | 3.7 | 3.7 |
| settings | 11.4 | 9.3 | 9.0 |
| serve | 11.8 | 9.7 | 9.3 |
| host | 15.5 | 13.4 | 13.0 |
| pair | 16.3 | 14.0 | 13.5 |
| link | 17.8 | 15.2 | 14.6 |
| clone | 21.7 | 18.9 | 18.3 |
| project | 23.0 | 20.4 | (rollback at 19.3) |
| done | 24.4 | 21.7 | exit 1 at about 21 |

The T3 install (5 to 8 s) and the server start (about 4 s) take most of the
time. A `base_snapshot` with T3 already installed can remove the install.

## End-to-end run

An orchestrator thread in T3 Code on Windows called `boat_up`. It delegated
`cargo test` to the sandbox, then called `boat_down`. `boat_up` took 24 s, the
remote `cargo test` took 18 s, and the whole run took 66 s. It cost $0.0006.
Afterwards, `boat list` showed no kifune sandbox and `t3 environment list`
showed no kifune link.

## Rollback

`kifune up --repo octo-user/sample-repo --ref no-such-branch-xyz` exited 1
with `step clone failed` and the git error "Remote branch no-such-branch-xyz
not found in upstream origin". Afterwards the state file was empty,
`boat list --json` showed no sandbox, and `t3 environment list --json` showed
no link.

## Reaper timing

With `{"idle_minutes": 1, "ttl_minutes": 10}`, a thread ended at 04:02:31 UTC
and the reaper deleted the sandbox at 04:03:42 UTC, with reason `idle`. That
is 1 min 11 s, within the target of `idle_minutes + 2` minutes. No reap ran
while the thread was busy.

## How the reaper reads T3 activity

The reaper runs `t3 thread list --json --project <path>` on the sandbox. The
output is a JSON array, newest thread first, and `[]` when there are no
threads. Fixtures: `tests/fixtures/t3/0.1.13/thread-list-*.json`.

- `status` is `running` while the agent works, `waiting` while it waits on a
  background task, and `completed` after the run.
- `pendingBackgroundTasks` is not empty while the agent waits on a task.
- `updatedAt` does not change during `waiting`, so it is not a liveness
  signal on its own.

The reaper counts a thread as busy when `status` is a busy value (including
`waiting`) or `pendingBackgroundTasks` is not empty. It counts an unknown
status as not busy. When no thread is busy, the latest `updatedAt` or
`createdAt` becomes the last busy time, so a run that starts and ends between
two reaper passes still counts as use.

## Agent CLIs on the sandbox

`claude` 2.1.333 and `codex` 0.172.0 were at `/usr/local/bin`. boat injected
`CLAUDE_CODE_OAUTH_TOKEN` and `OPENAI_API_KEY`. `t3 thread start` on the
sandbox needs `--provider claudeAgent --model <slug>`, because a new project
has no default model.

