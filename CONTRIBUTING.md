# Contributing to kifune

Thank you for your help. This file tells you how to build, test and send a
change.

## Build

kifune is one Rust binary crate. It needs Rust 1.88 or newer (the MSRV), with
edition 2024. It also needs a C compiler, because the `ring` crate compiles a
small amount of C and assembly.

```sh
cargo build
```

On Windows, MSVC is not required. The GNU host toolchain
(`x86_64-pc-windows-gnu`) with a MinGW `gcc` on `PATH` works. See the README
for details.

## Test and lint

Run these three commands before you open a pull request. CI runs the same
commands on Linux, Windows and macOS.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Most tests use fakes and need no network. A few tests talk to live boat or T3
services. They are marked `#[ignore]` and do not run by default.

Add a test for each bug fix and each new feature. Write the test first, see
it fail, then make it pass.

## Test data

Fixtures and tests use synthetic ids only, never real account data. This
covers sandbox ids, environment ids, project ids, pairing codes, API keys,
tokens, user names, host names and paths.

- Use values such as `bx_example1`, `box-node-0000000000000001` and
  `00000000-0000-4000-8000-000000000001`.
- Use `octo-user` and `sample-repo` for a GitHub owner and repo.
- Before you add a fixture from a live run, replace every id and name in it.

## Commits and pull requests

Use the conventional commit style for commit messages and pull request
titles:

```text
<type>(<scope>): <description>
```

The types are `feat`, `fix`, `refactor`, `docs`, `test`, `chore`, `perf` and
`ci`. For example: `fix(reaper): Keep a sandbox when the probe fails`.

Keep each pull request to one change. Say what it changes and how you tested
it. The pull request template lists the checks.

## Writing style

Write comments, docs and messages in short, plain sentences. Use the active
voice. Do not use em-dashes, semicolons or contractions.

## Security

Do not report a security problem in a public issue. See
[SECURITY.md](SECURITY.md).

## Code of conduct

This project follows the [Code of Conduct](CODE_OF_CONDUCT.md).
