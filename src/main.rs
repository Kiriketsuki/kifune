//! The kifune CLI entry point: parse arguments, dispatch, map errors to exit
//! codes.

use std::ffi::OsString;

use kifune::boat::HttpBoat;
use kifune::error::redact;
use kifune::mcp::{self, Ctx};
use kifune::state::Store;
use kifune::t3::ProcessT3;
use kifune::{Error, Result, commands, config};

const USAGE: &str = "\
Usage: kifune <command> [args]

Commands:
  up --repo <repo> [--ref <branch>]
                           Start a sandbox for <repo> and link it to T3
  down <id|all>            Unlink and delete one sandbox, or all of them
  list [--json]            Show the managed sandboxes
  reap                     Delete idle, expired and orphan sandboxes
  doctor                   Check the local setup
  exec <id> -- <cmd...>    Run a command on a sandbox
  mcp                      Serve MCP over stdio

Options:
  -h, --help               Show this help
  -V, --version            Show the version";

/// One parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Help,
    Version,
    Up {
        repo: String,
        git_ref: Option<String>,
    },
    Down {
        target: String,
    },
    List {
        json: bool,
    },
    Reap,
    Doctor,
    Exec {
        id: String,
        cmd: Vec<String>,
    },
    Mcp,
}

fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    let outcome = parse_args(std::env::args_os().skip(1)).and_then(dispatch);
    match outcome {
        Ok(code) => code,
        Err(e) => {
            // Every error string goes through redact, so a key or token in
            // an upstream message never reaches the terminal.
            eprintln!("kifune: {}", redact(&e.to_string()));
            if matches!(e, Error::Usage(_)) {
                eprintln!("\n{USAGE}");
            }
            e.exit_code()
        }
    }
}

fn dispatch(cmd: Command) -> Result<i32> {
    match cmd {
        Command::Help => {
            println!("{USAGE}");
            Ok(0)
        }
        Command::Version => {
            println!("kifune {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Command::Up { repo, git_ref } => commands::up::run(&repo, git_ref.as_deref()),
        Command::Down { target } => commands::down::run(&target),
        Command::List { json } => commands::list::run(json),
        Command::Reap => commands::reap::run(),
        Command::Doctor => commands::doctor::run(),
        Command::Exec { id, cmd } => commands::exec::run(&id, &cmd),
        Command::Mcp => run_mcp(),
    }
}

/// Builds the live dependencies and serves MCP on stdin and stdout.
fn run_mcp() -> Result<i32> {
    let cfg = config::load()?;
    let key = config::api_key()?;
    let ctx = Ctx {
        boat: Box::new(HttpBoat::new(cfg.api_base.clone(), key)),
        t3: Box::new(ProcessT3::discover()?),
        store: Store::open(&config::home_dir()?),
        cfg,
    };
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    mcp::serve(stdin, stdout, &ctx)?;
    Ok(0)
}

/// Parses the arguments after the binary name.
fn parse_args<I>(args: I) -> Result<Command>
where
    I: IntoIterator,
    I::Item: Into<OsString>,
{
    use lexopt::prelude::*;

    let mut parser = lexopt::Parser::from_args(args);
    match parser.next()? {
        None => Err(Error::Usage("missing command".into())),
        Some(Short('h') | Long("help")) => Ok(Command::Help),
        Some(Short('V') | Long("version")) => Ok(Command::Version),
        Some(Value(name)) => parse_command(&name.string()?, &mut parser),
        Some(other) => Err(other.unexpected().into()),
    }
}

fn parse_command(name: &str, parser: &mut lexopt::Parser) -> Result<Command> {
    let cmd = match name {
        "up" => parse_up(parser)?,
        "down" => Command::Down {
            target: required_value(parser, "down needs <id|all>")?,
        },
        "exec" => parse_exec(parser)?,
        "list" => parse_list(parser)?,
        "reap" => Command::Reap,
        "doctor" => Command::Doctor,
        "mcp" => Command::Mcp,
        other => return Err(Error::Usage(format!("unknown command {other:?}"))),
    };
    // Exec consumes every remaining argument, so this check passes for it.
    reject_extra(parser)?;
    Ok(cmd)
}

/// Reads `--repo <repo>` and an optional `--ref <branch>`, in any order.
/// A repeated flag is a usage error, so a typo cannot pick the wrong value.
fn parse_up(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut repo = None;
    let mut git_ref = None;
    while let Some(arg) = parser.next()? {
        let slot = match arg {
            Long("repo") => &mut repo,
            Long("ref") => &mut git_ref,
            other => return Err(other.unexpected().into()),
        };
        if slot.is_some() {
            return Err(Error::Usage("up takes --repo and --ref once each".into()));
        }
        *slot = Some(parser.value()?.string()?);
    }
    let repo = repo.ok_or_else(|| Error::Usage("up needs --repo <repo>".into()))?;
    Ok(Command::Up { repo, git_ref })
}

/// Reads an optional `--json` flag. A repeated flag is a usage error.
fn parse_list(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut json = false;
    while let Some(arg) = parser.next()? {
        match arg {
            Long("json") if !json => json = true,
            Long("json") => return Err(Error::Usage("list takes --json once".into())),
            other => return Err(other.unexpected().into()),
        }
    }
    Ok(Command::List { json })
}

fn parse_exec(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let id = required_value(parser, "exec needs <id> -- <cmd...>")?;
    let mut rest = parser.raw_args()?.map(|a| a.string());
    if rest.next().transpose()?.as_deref() != Some("--") {
        return Err(Error::Usage("exec needs -- before the command".into()));
    }
    let cmd = rest.collect::<std::result::Result<Vec<_>, _>>()?;
    if cmd.is_empty() {
        return Err(Error::Usage("exec needs a command after --".into()));
    }
    Ok(Command::Exec { id, cmd })
}

/// Reads one positional value, or fails with `missing`.
fn required_value(parser: &mut lexopt::Parser, missing: &str) -> Result<String> {
    use lexopt::prelude::*;

    match parser.next()? {
        Some(Value(v)) => Ok(v.string()?),
        Some(other) => Err(other.unexpected().into()),
        None => Err(Error::Usage(missing.into())),
    }
}

fn reject_extra(parser: &mut lexopt::Parser) -> Result<()> {
    match parser.next()? {
        Some(arg) => Err(arg.unexpected().into()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command> {
        parse_args(args.iter().copied())
    }

    fn usage_err(args: &[&str]) -> bool {
        matches!(parse(args), Err(Error::Usage(_)))
    }

    #[test]
    fn help_and_version() {
        assert_eq!(parse(&["--help"]).unwrap(), Command::Help);
        assert_eq!(parse(&["-h"]).unwrap(), Command::Help);
        assert_eq!(parse(&["--version"]).unwrap(), Command::Version);
        assert_eq!(parse(&["-V"]).unwrap(), Command::Version);
    }

    #[test]
    fn up_with_repo() {
        let want = Command::Up {
            repo: "octo-user/sample-repo".into(),
            git_ref: None,
        };
        assert_eq!(
            parse(&["up", "--repo", "octo-user/sample-repo"]).unwrap(),
            want
        );
        assert_eq!(
            parse(&["up", "--repo=octo-user/sample-repo"]).unwrap(),
            want
        );
    }

    #[test]
    fn up_with_ref_in_any_order() {
        let want = Command::Up {
            repo: "octo-user/sample-repo".into(),
            git_ref: Some("feature/1-x".into()),
        };
        let a = [
            "up",
            "--repo",
            "octo-user/sample-repo",
            "--ref",
            "feature/1-x",
        ];
        let b = ["up", "--ref=feature/1-x", "--repo", "octo-user/sample-repo"];
        assert_eq!(parse(&a).unwrap(), want);
        assert_eq!(parse(&b).unwrap(), want);
    }

    #[test]
    fn up_ref_alone_or_twice_is_usage() {
        assert!(usage_err(&["up", "--ref", "main"]));
        assert!(usage_err(&["up", "--repo", "a/b", "--repo", "c/d"]));
        assert!(usage_err(&["up", "--repo", "a/b", "--ref"]));
    }

    #[test]
    fn up_without_repo_is_usage() {
        assert!(usage_err(&["up"]));
        assert!(usage_err(&["up", "--repo"]));
        assert!(usage_err(&["up", "octo-user/sample-repo"]));
    }

    #[test]
    fn down_target() {
        let got = parse(&["down", "all"]).unwrap();
        assert_eq!(
            got,
            Command::Down {
                target: "all".into()
            }
        );
        assert!(usage_err(&["down"]));
        assert!(usage_err(&["down", "a", "b"]));
    }

    #[test]
    fn plain_commands() {
        assert_eq!(parse(&["list"]).unwrap(), Command::List { json: false });
        assert_eq!(parse(&["reap"]).unwrap(), Command::Reap);
        assert_eq!(parse(&["doctor"]).unwrap(), Command::Doctor);
        assert_eq!(parse(&["mcp"]).unwrap(), Command::Mcp);
        assert!(usage_err(&["list", "extra"]));
    }

    #[test]
    fn list_json_flag() {
        assert_eq!(
            parse(&["list", "--json"]).unwrap(),
            Command::List { json: true }
        );
        assert!(usage_err(&["list", "--json", "--json"]));
        assert!(usage_err(&["list", "--yaml"]));
        assert!(usage_err(&["list", "--json", "extra"]));
    }

    #[test]
    fn exec_splits_at_double_dash() {
        let got = parse(&["exec", "sb1", "--", "go", "test", "--race", "./..."]).unwrap();
        let want = Command::Exec {
            id: "sb1".into(),
            cmd: vec!["go".into(), "test".into(), "--race".into(), "./...".into()],
        };
        assert_eq!(got, want);
    }

    #[test]
    fn exec_needs_double_dash_and_command() {
        assert!(usage_err(&["exec", "sb1", "ls"]));
        assert!(usage_err(&["exec", "sb1", "--"]));
        assert!(usage_err(&["exec", "sb1"]));
        assert!(usage_err(&["exec"]));
    }

    #[test]
    fn unknown_and_missing_command() {
        assert!(usage_err(&[]));
        assert!(usage_err(&["fly"]));
        assert!(usage_err(&["--bogus"]));
    }

    #[test]
    fn usage_errors_exit_two() {
        assert_eq!(parse(&["fly"]).unwrap_err().exit_code(), 2);
    }
}
