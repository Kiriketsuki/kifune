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

`kifune approve` makes a time-limited grant that an `explicit_owners`
repo needs before it runs on boat. The command opens the controlling
terminal and asks the user to type the repo name. It refuses with no
terminal. `kifune approve <owner>` makes an owner grant that covers every
repo of that owner, after the user types the owner name (#95).

A grant lasts 30 minutes by default and at most 30 days. kifune never
counts a stored grant longer than 30 days. A long grant or an owner grant
is a wide window: while it is live, any agent run that carries an explicit
reason can start a sandbox for the covered repos. kifune prints the scope,
the expiry and the revoke command for a grant over 8 hours and for each
owner grant. An owner grant counts only while the owner stays in
`explicit_owners`. The owner record below keeps an owner gated after it
leaves the list. When the user confirms the removal with
`kifune approve --owners`, kifune deletes every grant of that owner, so
an owner added back later cannot reuse an old grant.

kifune also keeps a record of the confirmed explicit owners in
`owners.json` in the data directory. An owner in the record that leaves
`explicit_owners`, through `--config-set`, a `KIFUNE_*` variable or a
config file edit, stays refused until the user runs
`kifune approve --owners` at a terminal and types the owner name. With no
record, kifune seeds one from the config file only, never from env or
flags (#62).

The grant is not a security boundary against an agent that runs as the
same OS user as kifune:

- The agent can write `grants.json` in the kifune data directory itself.
- The agent can start `kifune approve` under a pseudo terminal that it
  controls, and type the answer.
- The cheapest route is `KIFUNE_HOME`. It moves both the config dir and
  the data dir. An agent that points it at a new dir gets its own config
  file and an empty record, and never touches the real config. On Windows
  and macOS the boat API key comes from the OS credential store, which
  `KIFUNE_HOME` does not move, so `up` still works there.
  `KIFUNE_BOAT_API_KEY` gives the key on every platform.
- The agent can edit the config file and delete or rewrite `owners.json`
  in the same step.
- `kifune uninstall --yes` deletes the record with no terminal. A later
  `kifune init` then starts with no record.
- The record raises the cost of an owner list change, as the grant does.
  It is not a boundary.
- Every command that loads the config writes the record when it is
  missing, and the MCP server does so at start. A file edit before the
  first such command after the upgrade to this check is not caught,
  because the seed then reads the edited file.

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

## Known limit: the sandbox size cap

`max_sandbox_type` is a cost guard. It stops an agent from picking a
costly sandbox size with the `boat_up` `sandbox_type` input or
`kifune up --type`. Only the config file can raise it. An env variable
or a `--config-set` flag can lower the cap for one run. kifune ignores
an env or flag value above the file cap and prints a note (#80).

The cap is not a security boundary against an agent that runs as the
same OS user as kifune. The agent can edit the config file and raise
the cap, or point `KIFUNE_HOME` at a config file of its own. The cap
stops an agent that follows its instructions, or that has only the MCP
tools. boat plan limits and the boat billing page are the real bound
on spend.
