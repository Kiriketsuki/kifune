# Security policy

## Report a problem

Report a security problem through GitHub private vulnerability reporting:

1. Open https://github.com/Kiriketsuki/kifune/security/advisories/new.
2. Describe the problem, the affected version and the steps to reproduce it.
3. Send the report.

Do not open a public issue for a security problem. Do not put a real API
key, token or pairing code in the report. Replace each one with a sample
value.

## What to expect

The maintainer reads each report and answers in the advisory. When a fix is
ready, the maintainer publishes a release and the advisory together.

## Supported versions

Only the newest release gets security fixes. Update with
`kifune self-update`.

## Scope

The threat model in [docs/threat-model.md](docs/threat-model.md) lists the
known risks and the trade-offs that kifune makes on purpose, such as the
public T3 port on each sandbox. A report that shows a way around one of the
stated protections is in scope.

## Known limit: explicit owner approval

`kifune approve` makes a short-lived grant that an `explicit_owners` repo
needs before it runs on boat. The command opens the controlling terminal
and asks the user to type the repo name. It refuses with no terminal.

The grant is not a security boundary against an agent that runs as the
same OS user as kifune:

- The agent can write `grants.json` in the kifune data directory itself.
- The agent can start `kifune approve` under a pseudo terminal that it
  controls, and type the answer.
- The agent can move the owner out of `explicit_owners` for one run, for
  example with `--config-set explicit_owners= --config-set
  allowed_owners=<owner>`, or by editing the config file. The guard then
  treats the owner as allowed and asks for no reason and no grant. This
  gap is older than the grant. Issue #62 tracks a fix:
  https://github.com/Kiriketsuki/kifune/issues/62

The grant gates only the start of a sandbox. A sandbox that started under
a grant keeps working after the grant expires: `boat_exec` and
`delegate_task` still run on it until `boat_down`, the idle reaper or the
TTL deletes it.

On Windows, `kifune approve` needs a real console, such as PowerShell or
Windows Terminal. Git Bash (mintty) gives a pipe, not a console, so the
command refuses there.

The grant stops an agent that follows its instructions and has only the
MCP tools or a plain shell with no terminal. It also ties each use to a
grant id in the event log. To keep an agent away from an employer's code,
run the agent as a different OS user, or leave the owner out of
`explicit_owners`. A report that shows a bypass without same-user access
is in scope.
