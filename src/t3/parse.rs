//! Pure parsers for `t3.cmd`, the t3 CLI output and T3 settings. They
//! start no process, so tests feed them recorded samples.

use std::path::PathBuf;

use super::LinkedEnv;
use crate::error::{Error, Result, redact};

/// The launch values that `t3.cmd` holds.
#[derive(Debug, Clone, PartialEq)]
pub struct CmdLaunch {
    pub exe: PathBuf,
    pub script: PathBuf,
    pub cli_path: Option<PathBuf>,
    pub t3_home: Option<PathBuf>,
}

/// Reads the exe and script paths from the line after `:run`, plus the
/// `set "KEY=value"` lines. The `if exist ... goto run` line also quotes the
/// exe, so the parser takes only the line after the label.
pub fn parse_t3_cmd(text: &str) -> Result<CmdLaunch> {
    let bad = |what: &str| Error::T3(format!("t3.cmd is not in the expected form: {what}"));
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let run_at = lines
        .iter()
        .position(|l| l.eq_ignore_ascii_case(":run"))
        .ok_or_else(|| bad("no :run label"))?;
    let launch_line = lines[run_at + 1..]
        .iter()
        .find(|l| !l.is_empty())
        .ok_or_else(|| bad("no line after :run"))?;
    let quoted = quoted_values(launch_line);
    let [exe, script, ..] = quoted.as_slice() else {
        return Err(bad("the :run line has no quoted exe and script"));
    };
    Ok(CmdLaunch {
        exe: PathBuf::from(exe),
        script: PathBuf::from(script),
        cli_path: set_value(&lines, "T3CODE_CLI_PATH"),
        t3_home: set_value(&lines, "T3CODE_HOME"),
    })
}

/// Returns the values between closed pairs of double quotes.
fn quoted_values(line: &str) -> Vec<&str> {
    let parts: Vec<&str> = line.split('"').collect();
    (1..parts.len().saturating_sub(1))
        .step_by(2)
        .map(|i| parts[i])
        .collect()
}

fn set_value(lines: &[&str], key: &str) -> Option<PathBuf> {
    let marker = format!("set \"{key}=");
    lines.iter().find_map(|line| {
        let rest = &line[line.find(&marker)? + marker.len()..];
        Some(PathBuf::from(&rest[..rest.rfind('"')?]))
    })
}

/// Reads "t3 v0.1.13" and returns "0.1.13". Bootstrap puts the value in a
/// remote shell string, so only `[0-9A-Za-z.+-]` that starts with a digit passes.
pub fn parse_version(stdout: &str) -> Result<String> {
    stdout.lines().find_map(version_in_line).ok_or_else(|| {
        Error::T3(format!(
            "t3 --version printed no version: {}",
            redact(stdout.trim())
        ))
    })
}

fn version_in_line(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    if words.next()? != "t3" {
        return None;
    }
    let word = words.next()?;
    let v = word.strip_prefix('v').unwrap_or(word);
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-');
    (v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(allowed)).then(|| v.to_string())
}

/// Returns the UUID in parentheses on the "Linked ..." line, if any.
pub fn parse_link_output(stdout: &str) -> Option<String> {
    let line = stdout
        .lines()
        .find(|l| l.trim_start().starts_with("Linked "))?;
    line.split('(')
        .skip(1)
        .filter_map(|part| part.split_once(')').map(|(inside, _)| inside))
        .find(|inside| is_uuid(inside))
        .map(str::to_string)
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

pub fn parse_env_list(json: &str) -> Result<Vec<LinkedEnv>> {
    serde_json::from_str(json.trim()).map_err(|e| {
        Error::T3(format!(
            "t3 environment list --json printed text kifune cannot read: {e}"
        ))
    })
}

/// Reads `linkedEnvironmentsEnabled` from settings.json text. A missing key is false.
pub fn settings_enabled(text: &str) -> Result<bool> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| Error::Config(format!("T3 settings.json is not valid JSON: {e}")))?;
    let flag = value.get("linkedEnvironmentsEnabled");
    Ok(flag.and_then(serde_json::Value::as_bool).unwrap_or(false))
}

/// Compares two URLs without the query, the fragment and a trailing slash.
pub fn urls_match(a: &str, b: &str) -> bool {
    fn base(u: &str) -> &str {
        let end = u.find(['?', '#']).unwrap_or(u.len());
        u[..end].trim_end_matches('/')
    }
    base(a) == base(b)
}

/// Picks the entry with `id` first, then the first entry that holds `url`.
pub fn pick_linked(envs: &[LinkedEnv], url: &str, id: Option<&str>) -> Option<LinkedEnv> {
    let by_id = id.and_then(|id| envs.iter().find(|e| e.environment_id == id));
    let by_url = || {
        envs.iter()
            .find(|e| e.urls.iter().any(|u| urls_match(u, url)))
    };
    by_id.or_else(by_url).cloned()
}

/// Turns the post-link list into the linked entry. When the link printed an
/// id, a failed or stale list still returns that id, so a rollback can
/// unlink it and no orphan link stays behind.
pub fn resolve_link(
    listed: Result<Vec<LinkedEnv>>,
    url: &str,
    id: Option<String>,
) -> Result<LinkedEnv> {
    let found = match &listed {
        Ok(envs) => pick_linked(envs, url, id.as_deref()),
        Err(_) => None,
    };
    if let Some(env) = found {
        return Ok(env);
    }
    match (id, listed) {
        (Some(environment_id), _) => Ok(LinkedEnv {
            environment_id,
            label: None,
            urls: vec![url.to_string()],
            access: None,
            status: None,
        }),
        (None, Err(e)) => Err(e),
        (None, Ok(_)) => Err(Error::T3(redact(&format!(
            "t3 linked {url}, but t3 environment list has no entry for it"
        )))),
    }
}
