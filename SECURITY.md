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
