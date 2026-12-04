//! The kifune CLI entry point: parse arguments, dispatch, map errors to exit
//! codes.

use std::ffi::OsString;

use kifune::boat::HttpBoat;
use kifune::events::clean_text;
use kifune::events::{OUTCOME_WORDS, Outcome};
use kifune::mcp::{self, Ctx};
use kifune::state::Store;
use kifune::t3::ProcessT3;
use kifune::{Error, Result, commands, config};

const USAGE: &str = "\
Usage: kifune <command> [args]

Commands:
  up --repo <repo> [--ref <branch>] [--explicit <request>] [--job <cmd>]
     [--type <size>]
                           Start a sandbox for <repo> and link it to T3.
                           An owner in explicit_owners needs --explicit
                           with the user's own words from the request,
                           and a live grant from kifune approve.
                           --job names the work, such as \"cargo test\",
                           for stats. kifune keeps only its kind and a
                           label from a fixed list. Prefer the MCP job
                           input: an argument shows in ps and history.
                           --type picks the sandbox size for this job:
                           small, default, large or xlarge. It must not
                           be above max_sandbox_type (default large)
  down <id|all> [--outcome pass|fail|cancel]
                           Unlink and delete one sandbox, or all of them.
                           --outcome records how the work ended
  approve <owner/repo|owner> [--ttl 30m]
                           Let agents run a repo of an explicit owner, or
                           every repo of it when you give the owner alone,
                           for a limited time (default 30m, at most 30d).
                           --ttl takes s, m, h or d, such as 7d. It asks
                           you to type the repo or owner name at the
                           terminal. A grant over 8h, or an owner grant,
                           prints its expiry and the revoke command
  approve --list           Show each live grant: its scope, its id, its
                           expiry date and time, and the time left
  approve --revoke <owner/repo|owner|grant-id|all>
                           Remove grants. It needs no terminal
  approve --owners         Confirm each owner that left explicit_owners.
                           Until then, kifune refuses its repos. It asks
                           you to type each owner name at the terminal
  list [--json]            Show the managed sandboxes
  reap                     Delete idle, expired and orphan sandboxes
  stats [--json] [--since 7d|30d|all|<YYYY-MM-DD>] [--repo <owner/name>]
        [--machine <host>] [--style dense|sectioned] [--ascii] [--offline]
        [--show-private] [--export] [--card <path.svg> [--card-theme ocean]] [--publish [--yes]]
        [--color auto|always|never]
                           Show stats from the kifune history of this
                           machine and its peers, and the boat plan unless
                           --offline. --export prints this machine's
                           events as JSON lines for a peer. --card writes
                           the stats card as SVG and HTML. --publish puts
                           it in one secret gist of github_user. The first
                           publish needs --yes. --color auto colours the
                           report on a terminal only. NO_COLOR turns it
                           off, and CLICOLOR_FORCE or FORCE_COLOR turn it
                           on
  stats peer invite        Print this installation's private invitation
  stats peer pair <name> --enable-listener
                           Read the other installation's invitation and
                           enable stats sharing at login
  stats peer revoke <name> Remove a paired installation
  stats peer refresh       Apply the bundled listener after a manual update
  stats peer notices       Show bundled transport notices
  init [flags]             Set up boat, GitHub, T3 and the MCP entries
                           (see kifune init --help)
  doctor [--json]          Check the local setup
  config show [--json]     Show each config key, its value and its layer
  self-update [--check]    Replace this exe with the newest release
  uninstall [--yes] [--print-plan]
                           Remove the MCP entries, the boat key, config
                           and state. It keeps the exe
  exec <id> -- <cmd...>    Run a command on a sandbox
  mcp                      Serve MCP over stdio

Options:
  --config-set <key=value> Set one config key for this run. Repeatable.
                           It wins over KIFUNE_* env variables and the file
  -h, --help               Show this help
  -V, --version            Show the version";

const INIT_USAGE: &str = "Usage: kifune init [flags]

Flags:
  --non-interactive        Ask nothing. Fail on a missing input
  --github-user <login>    The GitHub account that kifune reads a token for
  --allow-owner <owner>    An owner that kifune may offload. Repeatable
  --gh-signin              Sign gh in on each sandbox
  --no-gh-signin           Keep gh signed out on each sandbox (the default)
  --accept-risks           Accept the risk summary. --non-interactive needs it
  --boat-environment <name>
                           The boat environment (default: kifune)
  --boat-api-key-stdin     Read the boat API key from stdin
  --no-mcp                 Do not register kifune in Claude Code or Codex
  --print-plan             Show what init would do, and change nothing
  --force-new-key          Mint a new boat key and revoke the old one";

/// One parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Help,
    Version,
    Up {
        repo: String,
        git_ref: Option<String>,
        explicit: Option<String>,
        job: Option<String>,
        sandbox_type: Option<String>,
    },
    Down {
        target: String,
        outcome: Option<Outcome>,
    },
    Approve {
        repo: String,
        ttl: Option<String>,
    },
    ApproveList,
    ApproveOwners,
    ApproveRevoke {
        target: String,
    },
    List {
        json: bool,
    },
    Reap,
    Stats(commands::stats::Options),
    StatsPeer(commands::stats::paired::Action),
    Doctor {
        json: bool,
    },
    Init(Box<commands::init::Options>),
    InitHelp,
    ConfigShow {
        json: bool,
    },
    Exec {
        id: String,
        cmd: Vec<String>,
    },
    Mcp,
    SelfUpdate(commands::self_update::Options),
    Uninstall(commands::uninstall::Options),
}

impl Command {
    /// Reports whether this command only prints a plan. Such a run must
    /// change no file, so it also skips the legacy migration.
    fn is_plan_only(&self) -> bool {
        match self {
            Command::Init(o) => o.print_plan,
            Command::Uninstall(o) => o.print_plan,
            _ => false,
        }
    }

    /// Reports whether this command must change no file. It covers the
    /// plan-only runs and the commands that only report. Such a run skips
    /// the legacy move and the version 1 upgrade write. `list` is not here,
    /// because its config load adds the install id.
    fn writes_nothing(&self) -> bool {
        self.is_plan_only()
            || matches!(
                self,
                Command::Doctor { .. } | Command::ConfigShow { .. } | Command::Stats(_)
            )
    }
}

fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    // An earlier self-update on Windows left the old exe behind.
    commands::self_update::cleanup_old();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let outcome = split_config_set(args)
        .and_then(|(rest, items)| {
            config::set_flags(items);
            parse_args(rest)
        })
        .inspect(|cmd| {
            if cmd.is_plan_only() {
                config::set_plan_only();
            } else if cmd.writes_nothing() {
                config::set_read_only();
            }
        })
        .and_then(dispatch);
    match outcome {
        Ok(code) => code,
        Err(e) if config::is_not_set_up(&e) => {
            kifune::stderr_line!("{}", config::NOT_SET_UP);
            e.exit_code()
        }
        Err(e) => {
            // Every error string goes through clean_text, so a key or token in
            // an upstream message never reaches the terminal.
            kifune::stderr_line!("kifune: {}", clean_text(&e.to_string()));
            if matches!(e, Error::Usage(_)) {
                kifune::stderr_line!("\n{USAGE}");
            }
            e.exit_code()
        }
    }
}

fn dispatch(cmd: Command) -> Result<i32> {
    match cmd {
        Command::Help => {
            kifune::stdout_line!("{USAGE}");
            Ok(0)
        }
        Command::Version => {
            kifune::stdout_line!("kifune {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Command::Up {
            repo,
            git_ref,
            explicit,
            job,
            sandbox_type,
        } => commands::up::run(
            &repo,
            git_ref.as_deref(),
            explicit.as_deref(),
            job.as_deref(),
            sandbox_type.as_deref(),
        ),
        Command::Down { target, outcome } => commands::down::run(&target, outcome),
        Command::Approve { repo, ttl } => commands::approve::run(&repo, ttl.as_deref()),
        Command::ApproveList => commands::approve::run_list(),
        Command::ApproveOwners => commands::approve::run_owners(),
        Command::ApproveRevoke { target } => commands::approve::run_revoke(&target),
        Command::List { json } => commands::list::run(json),
        Command::Reap => commands::reap::run(),
        Command::Stats(opts) => commands::stats::run(&opts),
        Command::StatsPeer(action) => commands::stats::paired::run(action),
        Command::Doctor { json } => commands::doctor::run(json),
        Command::Init(opts) => commands::init::run(&opts),
        Command::InitHelp => {
            kifune::stdout_line!("{INIT_USAGE}");
            Ok(0)
        }
        Command::ConfigShow { json } => commands::config_show::run(json),
        Command::Exec { id, cmd } => commands::exec::run(&id, &cmd),
        Command::Mcp => run_mcp(),
        Command::SelfUpdate(opts) => commands::self_update::run(opts),
        Command::Uninstall(opts) => commands::uninstall::run(opts),
    }
}

/// Builds the live dependencies and serves MCP on stdin and stdout. The
/// config load refuses first when kifune is not set up, because a server
/// that starts half set up confuses MCP clients.
fn run_mcp() -> Result<i32> {
    let cfg = config::load()?;
    let key = config::api_key()?;
    let ctx = Ctx {
        boat: Box::new(HttpBoat::new(cfg.api_base.clone(), key)),
        t3: Box::new(ProcessT3::discover()?),
        store: Store::open(&config::data_dir()?),
        cfg,
    };
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    mcp::serve(stdin, stdout, &ctx)?;
    Ok(0)
}

/// The global flag that sets one config key for this run.
const CONFIG_SET: &str = "--config-set";

/// Takes every `--config-set key=value` out of the arguments and returns
/// the rest with the items. The scan stops at a literal `--`, so the remote
/// command of `exec` keeps its own arguments.
fn split_config_set(args: Vec<OsString>) -> Result<(Vec<OsString>, Vec<String>)> {
    let mut rest = Vec::new();
    let mut items = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            rest.push(arg);
            rest.extend(iter);
            break;
        }
        let text = arg.to_str();
        if text == Some(CONFIG_SET) {
            let value = iter
                .next()
                .ok_or_else(|| Error::Usage(format!("{CONFIG_SET} needs key=value")))?;
            items.push(utf8(value)?);
        } else if let Some(value) = text.and_then(|t| t.strip_prefix("--config-set=")) {
            items.push(value.to_string());
        } else {
            rest.push(arg);
        }
    }
    Ok((rest, items))
}

fn utf8(value: OsString) -> Result<String> {
    value
        .into_string()
        .map_err(|_| Error::Usage(format!("{CONFIG_SET} needs UTF-8 text")))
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
        "down" => parse_down(parser)?,
        "approve" => parse_approve(parser)?,
        "exec" => parse_exec(parser)?,
        "list" => parse_list(parser)?,
        "reap" => Command::Reap,
        "stats" => parse_stats(parser)?,
        "doctor" => match parse_list(parser)? {
            Command::List { json } => Command::Doctor { json },
            other => return Err(Error::Usage(format!("doctor: unexpected {other:?}"))),
        },
        "init" => parse_init(parser)?,
        "config" => parse_config(parser)?,
        "mcp" => Command::Mcp,
        "self-update" => parse_self_update(parser)?,
        "uninstall" => parse_uninstall(parser)?,
        other => return Err(Error::Usage(format!("unknown command {other:?}"))),
    };
    // Exec consumes every remaining argument, so this check passes for it.
    reject_extra(parser)?;
    Ok(cmd)
}

/// Reads `--repo <repo>`, an optional `--ref <branch>`, an optional
/// `--explicit <reason>`, an optional `--job <cmd>` and an optional
/// `--type <size>`, in any order. A
/// repeated flag is a usage error, so a typo cannot pick the wrong value.
///
/// Each error is a fixed message. A job or a reason can hold a secret, so
/// no error quotes an argument.
fn parse_up(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut repo = None;
    let mut git_ref = None;
    let mut explicit = None;
    let mut job = None;
    let mut sandbox_type = None;
    while let Some(arg) = parser.next().map_err(|_| up_usage())? {
        let slot = match arg {
            Long("repo") => &mut repo,
            Long("ref") => &mut git_ref,
            Long("explicit") => &mut explicit,
            Long("job") => &mut job,
            Long("type") => &mut sandbox_type,
            _ => return Err(up_usage()),
        };
        if slot.is_some() {
            return Err(Error::Usage(
                "up takes --repo, --ref, --explicit, --job and --type once each".into(),
            ));
        }
        let value = parser.value().map_err(|_| up_usage())?;
        *slot = Some(value.string().map_err(|_| up_usage())?);
    }
    let repo = repo.ok_or_else(|| Error::Usage("up needs --repo <repo>".into()))?;
    Ok(Command::Up {
        repo,
        git_ref,
        explicit,
        job,
        sandbox_type,
    })
}

/// The one error of `parse_up` for a bad or missing argument.
fn up_usage() -> Error {
    Error::Usage(
        "up takes --repo <repo>, and optional --ref, --explicit, --job and --type, each with a value"
            .into(),
    )
}

/// Reads `<id|all>` and an optional `--outcome <word>`, in any order.
fn parse_down(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut target = None;
    let mut outcome = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Value(v) if target.is_none() => target = Some(v.string()?),
            Long("outcome") if outcome.is_none() => {
                let word = parser
                    .value()
                    .and_then(|v| v.string())
                    .map_err(|_| Error::Usage(format!("--outcome takes {OUTCOME_WORDS}")))?;
                let parsed = Outcome::from_word(&word)
                    .ok_or_else(|| Error::Usage(format!("--outcome takes {OUTCOME_WORDS}")))?;
                outcome = Some(parsed);
            }
            other => return Err(other.unexpected().into()),
        }
    }
    let target = target.ok_or_else(|| Error::Usage("down needs <id|all>".into()))?;
    Ok(Command::Down { target, outcome })
}

/// Reads `<owner/repo>` or `<owner>` and an optional `--ttl <duration>`, in any order,
/// or `--list`, or `--revoke <target>`, or `--owners`. The forms do not mix, so a
/// call that lists or revokes never makes a grant. `approve::run` checks
/// the duration, so the error names the range.
fn parse_approve(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut repo = None;
    let mut ttl = None;
    let mut list = false;
    let mut owners = false;
    let mut revoke = None;
    while let Some(arg) = parser.next()? {
        match arg {
            Value(v) if repo.is_none() => repo = Some(v.string()?),
            Long("ttl") if ttl.is_none() => ttl = Some(parser.value()?.string()?),
            Long("list") if !list => list = true,
            Long("owners") if !owners => owners = true,
            Long("revoke") if revoke.is_none() => revoke = Some(parser.value()?.string()?),
            other => return Err(other.unexpected().into()),
        }
    }
    let grant_args = repo.is_some() || ttl.is_some();
    match (list, owners, revoke) {
        (true, false, None) if !grant_args => Ok(Command::ApproveList),
        (false, true, None) if !grant_args => Ok(Command::ApproveOwners),
        (false, false, Some(target)) if !grant_args => Ok(Command::ApproveRevoke { target }),
        (false, false, None) => {
            let repo = repo.ok_or_else(|| Error::Usage("approve needs <owner/repo> or <owner>".into()))?;
            Ok(Command::Approve { repo, ttl })
        }
        _ => Err(Error::Usage(
            "approve takes <owner/repo|owner> [--ttl], or --list, or --revoke <target>, or --owners, one at a time"
                .into(),
        )),
    }
}

/// Reads the `init` flags. A repeated single flag, or both `--gh-signin`
/// and `--no-gh-signin`, is a usage error.
fn parse_init(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut o = commands::init::Options::default();
    let mut seen: Vec<&'static str> = Vec::new();
    let mut once = |name: &'static str| -> Result<()> {
        if seen.contains(&name) {
            return Err(Error::Usage(format!("init takes --{name} once")));
        }
        seen.push(name);
        Ok(())
    };
    while let Some(arg) = parser.next()? {
        match arg {
            Short('h') | Long("help") => return Ok(Command::InitHelp),
            Long("non-interactive") => {
                once("non-interactive")?;
                o.non_interactive = true;
            }
            Long("github-user") => {
                once("github-user")?;
                o.github_user = Some(parser.value()?.string()?);
            }
            Long("allow-owner") => o.allow_owners.push(parser.value()?.string()?),
            Long("gh-signin") | Long("no-gh-signin") => {
                once("gh-signin")?;
                o.gh_signin = Some(arg == Long("gh-signin"));
            }
            Long("accept-risks") => {
                once("accept-risks")?;
                o.accept_risks = true;
            }
            Long("boat-environment") => {
                once("boat-environment")?;
                o.boat_environment = Some(parser.value()?.string()?);
            }
            Long("boat-api-key-stdin") => {
                once("boat-api-key-stdin")?;
                o.boat_api_key_stdin = true;
            }
            Long("no-mcp") => {
                once("no-mcp")?;
                o.no_mcp = true;
            }
            Long("print-plan") => {
                once("print-plan")?;
                o.print_plan = true;
            }
            Long("force-new-key") => {
                once("force-new-key")?;
                o.force_new_key = true;
            }
            other => return Err(other.unexpected().into()),
        }
    }
    Ok(Command::Init(Box::new(o)))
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

/// Reads the `stats` flags, each at most once.
fn parse_stats(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut o = commands::stats::Options::default();
    let mut seen: Vec<String> = Vec::new();
    while let Some(arg) = parser.next()? {
        let name = match &arg {
            Long(n) => n.to_string(),
            Value(v) if seen.is_empty() && v == "peer" => return parse_stats_peer(parser),
            _ => return Err(arg.unexpected().into()),
        };
        if seen.contains(&name) {
            return Err(Error::Usage(format!("stats takes --{name} once")));
        }
        match name.as_str() {
            "json" => o.json = true,
            "ascii" => o.ascii = true,
            "offline" => o.offline = true,
            "since" => o.since = Some(parser.value()?.string()?),
            "repo" => o.repo = Some(parser.value()?.string()?),
            "machine" => o.machine = Some(parser.value()?.string()?),
            "show-private" => o.show_private = true,
            "export" => o.export = true,
            "card" => o.card = Some(parser.value()?.string()?),
            "card-theme" => {
                let theme = parser.value()?.string()?;
                if theme != "ocean" {
                    return Err(Error::Usage(format!(
                        "unknown card theme {theme:?}. The only theme is ocean"
                    )));
                }
                o.ocean_card = true;
            }
            "publish" => o.publish = true,
            "yes" => o.yes = true,
            "style" => o.style = commands::stats::parse_style(&parser.value()?.string()?)?,
            "color" => o.color = kifune::stats::color::parse_choice(&parser.value()?.string()?)?,
            _ => return Err(arg.unexpected().into()),
        }
        seen.push(name);
    }
    Ok(Command::Stats(o))
}

fn parse_stats_peer(parser: &mut lexopt::Parser) -> Result<Command> {
    use commands::stats::paired::Action;
    use lexopt::prelude::*;
    let action = match parser.value()?.string()?.as_str() {
        "invite" => Action::Invite,
        "notices" => Action::Notices,
        "refresh" => Action::Refresh,
        "revoke" => Action::Revoke(parser.value()?.string()?),
        "pair" => {
            let name = parser.value()?.string()?;
            match parser.next()? {
                Some(Long("enable-listener")) => Action::Pair(name),
                _ => {
                    return Err(Error::Usage(
                        "pair requires --enable-listener to authorize stats sharing at login"
                            .into(),
                    ));
                }
            }
        }
        _ => {
            return Err(Error::Usage(
                "expected peer invite, pair, revoke, refresh or notices".into(),
            ));
        }
    };
    if let Some(extra) = parser.next()? {
        return Err(extra.unexpected().into());
    }
    Ok(Command::StatsPeer(action))
}

/// Reads an optional `--check`.
fn parse_self_update(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut o = commands::self_update::Options::default();
    while let Some(arg) = parser.next()? {
        match arg {
            Long("check") if !o.check => o.check = true,
            Long("check") => return Err(Error::Usage("self-update takes --check once".into())),
            other => return Err(other.unexpected().into()),
        }
    }
    Ok(Command::SelfUpdate(o))
}

/// Reads `--yes` and `--print-plan`, each at most once.
fn parse_uninstall(parser: &mut lexopt::Parser) -> Result<Command> {
    use lexopt::prelude::*;

    let mut o = commands::uninstall::Options::default();
    while let Some(arg) = parser.next()? {
        let slot = match arg {
            Long("yes") | Short('y') => &mut o.yes,
            Long("print-plan") => &mut o.print_plan,
            other => return Err(other.unexpected().into()),
        };
        if *slot {
            return Err(Error::Usage("uninstall takes each flag once".into()));
        }
        *slot = true;
    }
    Ok(Command::Uninstall(o))
}

/// Reads `config show` and an optional `--json`.
fn parse_config(parser: &mut lexopt::Parser) -> Result<Command> {
    let sub = required_value(parser, "config needs a subcommand: show")?;
    if sub != "show" {
        return Err(Error::Usage(format!(
            "unknown config subcommand {sub:?}. Use: config show"
        )));
    }
    match parse_list(parser)? {
        Command::List { json } => Ok(Command::ConfigShow { json }),
        other => Err(Error::Usage(format!("config show: unexpected {other:?}"))),
    }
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
            explicit: None,
            job: None,
            sandbox_type: None,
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
            explicit: None,
            job: None,
            sandbox_type: None,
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
    fn up_with_explicit_reason() {
        let want = Command::Up {
            repo: "example-org/sample-repo".into(),
            git_ref: None,
            explicit: Some("run the tests for example-org/sample-repo".into()),
            job: None,
            sandbox_type: None,
        };
        let a = [
            "up",
            "--explicit",
            "run the tests for example-org/sample-repo",
            "--repo",
            "example-org/sample-repo",
        ];
        assert_eq!(parse(&a).unwrap(), want);
        assert!(usage_err(&["up", "--repo", "a/b", "--explicit"]));
        assert!(usage_err(&[
            "up",
            "--repo",
            "a/b",
            "--explicit",
            "x",
            "--explicit",
            "y"
        ]));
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
    fn approve_takes_a_repo_and_an_optional_ttl() {
        assert_eq!(
            parse(&["approve", "example-org/sample-repo"]).unwrap(),
            Command::Approve {
                repo: "example-org/sample-repo".into(),
                ttl: None
            }
        );
        assert_eq!(
            parse(&["approve", "--ttl", "2h", "example-org/sample-repo"]).unwrap(),
            Command::Approve {
                repo: "example-org/sample-repo".into(),
                ttl: Some("2h".into())
            }
        );
        assert_eq!(
            parse(&["approve", "example-org", "--ttl", "30d"]).unwrap(),
            Command::Approve {
                repo: "example-org".into(),
                ttl: Some("30d".into())
            }
        );
        assert!(parse(&["approve"]).is_err());
        assert!(parse(&["approve", "a/b", "--yes"]).is_err());
        assert!(parse(&["approve", "a/b", "c/d"]).is_err());
    }

    #[test]
    fn approve_list_and_revoke_take_no_repo_and_no_ttl() {
        assert_eq!(parse(&["approve", "--list"]).unwrap(), Command::ApproveList);
        assert_eq!(
            parse(&["approve", "--owners"]).unwrap(),
            Command::ApproveOwners
        );
        assert_eq!(
            parse(&["approve", "--revoke", "all"]).unwrap(),
            Command::ApproveRevoke {
                target: "all".into()
            }
        );
        for bad in [
            &["approve", "--list", "a/b"][..],
            &["approve", "a/b", "--list"],
            &["approve", "--list", "--ttl", "2h"],
            &["approve", "--revoke", "all", "a/b"],
            &["approve", "a/b", "--revoke", "all"],
            &["approve", "--ttl", "2h", "--revoke", "all"],
            &["approve", "--list", "--revoke", "all"],
            &["approve", "--revoke", "all", "--list"],
            &["approve", "--list", "--list"],
            &["approve", "--owners", "a/b"],
            &["approve", "--owners", "--ttl", "2h"],
            &["approve", "--owners", "--list"],
            &["approve", "--owners", "--revoke", "all"],
            &["approve", "--owners", "--owners"],
            &["approve", "--revoke"],
        ] {
            assert!(usage_err(bad), "{bad:?}");
        }
    }

    #[test]
    fn down_target() {
        let got = parse(&["down", "all"]).unwrap();
        assert_eq!(
            got,
            Command::Down {
                target: "all".into(),
                outcome: None,
            }
        );
        assert!(usage_err(&["down"]));
        assert!(usage_err(&["down", "a", "b"]));
    }

    #[test]
    fn down_with_outcome_in_any_order() {
        let want = Command::Down {
            target: "bx_example1".into(),
            outcome: Some(Outcome::Fail),
        };
        assert_eq!(
            parse(&["down", "bx_example1", "--outcome", "fail"]).unwrap(),
            want
        );
        assert_eq!(
            parse(&["down", "--outcome=fail", "bx_example1"]).unwrap(),
            want
        );
        assert!(usage_err(&["down", "all", "--outcome", "ok"]));
        let err = parse(&["down", "all", "--outcome", "hunter2"]).unwrap_err();
        assert!(!err.to_string().contains("hunter2"), "{err}");
        assert!(usage_err(&["down", "all", "--outcome"]));
        assert!(usage_err(&["down", "--outcome", "pass"]));
        assert!(usage_err(&[
            "down",
            "all",
            "--outcome",
            "pass",
            "--outcome",
            "fail"
        ]));
    }

    #[test]
    fn up_with_job() {
        let want = Command::Up {
            repo: "octo-user/sample-repo".into(),
            git_ref: None,
            explicit: None,
            job: Some("cargo test --workspace".into()),
            sandbox_type: None,
        };
        let a = [
            "up",
            "--job",
            "cargo test --workspace",
            "--repo",
            "octo-user/sample-repo",
        ];
        assert_eq!(parse(&a).unwrap(), want);
        assert!(usage_err(&[
            "up", "--repo", "a/b", "--job", "x", "--job", "y"
        ]));
    }

    #[test]
    fn up_with_type() {
        let want = Command::Up {
            repo: "octo-user/sample-repo".into(),
            git_ref: None,
            explicit: None,
            job: None,
            sandbox_type: Some("large".into()),
        };
        let a = ["up", "--type", "large", "--repo", "octo-user/sample-repo"];
        let b = ["up", "--repo", "octo-user/sample-repo", "--type=large"];
        assert_eq!(parse(&a).unwrap(), want);
        assert_eq!(parse(&b).unwrap(), want);
        assert!(usage_err(&["up", "--repo", "a/b", "--type"]));
        assert!(usage_err(&[
            "up", "--repo", "a/b", "--type", "small", "--type", "large"
        ]));
    }

    #[test]
    fn help_names_the_type_flag_and_the_cap() {
        assert!(USAGE.contains("[--type <size>]"), "{USAGE}");
        assert!(USAGE.contains("max_sandbox_type"), "{USAGE}");
    }

    #[test]
    fn up_errors_never_quote_an_argument() {
        let cases: [&[&str]; 4] = [
            &["up", "--repo", "a/b", "hunter2"],
            &["up", "--repo", "a/b", "--hunter2=x"],
            &["up", "--repo", "a/b", "--job"],
            &["up", "--secret=hunter2", "--repo", "a/b"],
        ];
        for args in cases {
            let err = parse(args).unwrap_err();
            assert!(matches!(err, Error::Usage(_)), "{err}");
            assert!(!err.to_string().contains("hunter2"), "{err}");
        }
    }

    #[test]
    fn plain_commands() {
        assert_eq!(parse(&["list"]).unwrap(), Command::List { json: false });
        assert_eq!(parse(&["reap"]).unwrap(), Command::Reap);
        assert_eq!(parse(&["doctor"]).unwrap(), Command::Doctor { json: false });
        assert_eq!(
            parse(&["doctor", "--json"]).unwrap(),
            Command::Doctor { json: true }
        );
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
    fn config_show_parses() {
        assert_eq!(
            parse(&["config", "show"]).unwrap(),
            Command::ConfigShow { json: false }
        );
        assert_eq!(
            parse(&["config", "show", "--json"]).unwrap(),
            Command::ConfigShow { json: true }
        );
        assert!(usage_err(&["config"]));
        assert!(usage_err(&["config", "edit"]));
        assert!(usage_err(&["config", "show", "extra"]));
    }

    fn split(args: &[&str]) -> Result<(Vec<OsString>, Vec<String>)> {
        split_config_set(args.iter().map(OsString::from).collect())
    }

    #[test]
    fn config_set_is_taken_out_anywhere_before_double_dash() {
        let (rest, items) = split(&[
            "--config-set",
            "idle_minutes=30",
            "up",
            "--config-set=sandbox_type=large",
            "--repo",
            "octo-user/sample-repo",
        ])
        .unwrap();
        assert_eq!(items, vec!["idle_minutes=30", "sandbox_type=large"]);
        assert_eq!(rest, vec!["up", "--repo", "octo-user/sample-repo"]);

        let (rest, items) = split(&["exec", "sb1", "--", "tool", "--config-set", "x=1"]).unwrap();
        assert!(items.is_empty());
        assert_eq!(rest.len(), 6);

        assert!(matches!(
            split(&["list", "--config-set"]),
            Err(Error::Usage(_))
        ));
    }

    #[test]
    fn init_flags_parse() {
        let got = parse(&[
            "init",
            "--non-interactive",
            "--github-user",
            "octo-user",
            "--allow-owner",
            "octo-user",
            "--allow-owner=octo-org",
            "--no-gh-signin",
            "--accept-risks",
            "--boat-environment",
            "kf",
            "--no-mcp",
            "--print-plan",
            "--force-new-key",
        ])
        .unwrap();
        let want = commands::init::Options {
            non_interactive: true,
            github_user: Some("octo-user".into()),
            allow_owners: vec!["octo-user".into(), "octo-org".into()],
            gh_signin: Some(false),
            accept_risks: true,
            boat_environment: Some("kf".into()),
            no_mcp: true,
            print_plan: true,
            force_new_key: true,
            boat_api_key_stdin: false,
        };
        assert_eq!(got, Command::Init(Box::new(want)));
        assert_eq!(parse(&["init"]).unwrap(), Command::Init(Box::default()));
        assert_eq!(parse(&["init", "--help"]).unwrap(), Command::InitHelp);
    }

    #[test]
    fn init_rejects_repeats_and_unknown_flags() {
        assert!(usage_err(&["init", "--gh-signin", "--no-gh-signin"]));
        assert!(usage_err(&[
            "init",
            "--github-user",
            "a",
            "--github-user",
            "b"
        ]));
        assert!(usage_err(&["init", "--github-user"]));
        assert!(usage_err(&["init", "--bogus"]));
        assert!(usage_err(&["init", "extra"]));
    }

    #[test]
    fn self_update_and_uninstall_flags() {
        use commands::{self_update, uninstall};
        assert_eq!(
            parse(&["self-update"]).unwrap(),
            Command::SelfUpdate(self_update::Options { check: false })
        );
        assert_eq!(
            parse(&["self-update", "--check"]).unwrap(),
            Command::SelfUpdate(self_update::Options { check: true })
        );
        assert!(usage_err(&["self-update", "--check", "--check"]));
        assert!(usage_err(&["self-update", "now"]));
        assert_eq!(
            parse(&["uninstall", "--yes", "--print-plan"]).unwrap(),
            Command::Uninstall(uninstall::Options {
                yes: true,
                print_plan: true
            })
        );
        assert_eq!(
            parse(&["uninstall"]).unwrap(),
            Command::Uninstall(uninstall::Options::default())
        );
        assert!(usage_err(&["uninstall", "--yes", "-y"]));
        assert!(usage_err(&["uninstall", "--force"]));
    }

    #[test]
    fn usage_errors_exit_two() {
        assert_eq!(parse(&["fly"]).unwrap_err().exit_code(), 2);
    }

    #[test]
    fn only_print_plan_runs_are_plan_only() {
        let plan_only = |args: &[&str]| parse(args).unwrap().is_plan_only();
        assert!(plan_only(&["init", "--print-plan"]));
        assert!(plan_only(&["uninstall", "--print-plan"]));
        assert!(!plan_only(&["init"]));
        assert!(!plan_only(&["uninstall", "--yes"]));
        assert!(!plan_only(&["doctor"]));
    }

    /// Issue #10: doctor and config show moved and upgraded a legacy config.
    #[test]
    fn report_and_plan_runs_write_nothing() {
        let quiet = |args: &[&str]| parse(args).unwrap().writes_nothing();
        for args in [
            &["doctor"][..],
            &["doctor", "--json"],
            &["config", "show"],
            &["config", "show", "--json"],
            &["stats"],
            &["stats", "--json"],
            &["init", "--print-plan"],
            &["uninstall", "--print-plan"],
        ] {
            assert!(quiet(args), "{args:?}");
        }
        for args in [&["init"][..], &["list"], &["reap"], &["mcp"]] {
            assert!(!quiet(args), "{args:?}");
        }
    }

    #[test]
    fn stats_takes_offline_once() {
        match parse(&["stats", "--offline", "--json"]).unwrap() {
            Command::Stats(o) => assert!(o.offline && o.json),
            other => panic!("{other:?}"),
        }
        assert!(parse(&["stats", "--offline", "--offline"]).is_err());
    }

    #[test]
    fn stats_card_theme_takes_ocean_only() {
        match parse(&["stats", "--card", "c.svg", "--card-theme", "ocean"]).unwrap() {
            Command::Stats(o) => assert!(o.ocean_card && o.card.as_deref() == Some("c.svg")),
            other => panic!("{other:?}"),
        }
        match parse(&["stats", "--card", "c.svg"]).unwrap() {
            Command::Stats(o) => assert!(!o.ocean_card),
            other => panic!("{other:?}"),
        }
        assert!(usage_err(&[
            "stats",
            "--card",
            "c.svg",
            "--card-theme",
            "sea"
        ]));
        assert!(usage_err(&[
            "stats",
            "--card",
            "c.svg",
            "--card-theme",
            "Ocean"
        ]));
        assert!(usage_err(&["stats", "--card", "c.svg", "--card-theme"]));
    }
}
