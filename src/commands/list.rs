//! `kifune list`: print the managed sandboxes with state, age, idle time and cost.
//!
//! `rows` merges `state.json` with the boat list of `kifune=1` sandboxes, so
//! an untracked sandbox that still costs money shows up too. An untracked
//! sandbox shows only when its `kifune-install` label holds this install's
//! id, or when it has no install label at all. The second kind comes from
//! an older kifune: its row has `legacy` true and prints under a note. A
//! sandbox of another install on the same boat account never shows. The
//! MCP tool `boat_list` reuses `rows` and never calls `run`, because `run`
//! prints to stdout.

use serde::Serialize;
use serde_json::Value;

use crate::boat::{BoatApi, HttpBoat, Sandbox};
use crate::commands::reap::KIFUNE_LABEL;
use crate::config;
use crate::error::Result;
use crate::install::{self, Owner};
use crate::reaper;
use crate::state::{Entry, Store};

/// The boat state of a tracked sandbox that boat no longer lists.
const GONE: &str = "gone";

/// Cost keys to try, in order, when boat sends the cost as an object.
const COST_KEYS: [&str; 5] = ["dollars", "total", "amount", "usd", "value"];

/// One sandbox as `kifune list` shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub sandbox_id: String,
    pub repo: String,
    pub tracked: bool,
    pub boat_state: String,
    pub age_secs: Option<u64>,
    pub idle_secs: Option<u64>,
    pub environment_id: Option<String>,
    pub cost: Option<Value>,
    /// True for an untracked sandbox with no install label. An older
    /// kifune made it, and the reaper leaves it alone.
    pub legacy: bool,
}

/// The note above the legacy rows.
pub const LEGACY_NOTE: &str = "These sandboxes have no install label. An older kifune made them, and the reaper leaves them alone. Delete one with: kifune down <id>";

/// Returns the process exit code on success. `--json` prints a JSON array.
/// `KIFUNE_JSON=1` does the same, for scripts written before the flag.
pub fn run(json_flag: bool) -> Result<i32> {
    let json = json_flag || std::env::var("KIFUNE_JSON").is_ok_and(|v| v == "1");
    let cfg = config::load()?;
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    let store = Store::open(&config::data_dir()?);
    let rows = rows(&boat, &store, reaper::now_secs(), &cfg.install_id)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        print!("{}", render(&rows));
    }
    Ok(0)
}

/// Reads boat and state, then merges them for the install `install_id`.
pub fn rows(boat: &dyn BoatApi, store: &Store, now: u64, install_id: &str) -> Result<Vec<Row>> {
    let sandboxes = boat.list_labelled(KIFUNE_LABEL)?;
    let entries = store.load()?.sandboxes;
    Ok(merge(&entries, &sandboxes, now, install_id))
}

/// Returns one row per tracked entry, then one per untracked boat sandbox
/// of this install, then one per legacy sandbox. A tracked entry matches
/// any listed sandbox, because `state.json` is local to this install.
pub fn merge(entries: &[Entry], sandboxes: &[Sandbox], now: u64, install_id: &str) -> Vec<Row> {
    let tracked = entries.iter().map(|e| {
        let found = sandboxes.iter().find(|s| s.id == e.sandbox_id);
        Row {
            sandbox_id: e.sandbox_id.clone(),
            repo: e.repo.clone(),
            tracked: true,
            boat_state: found.map_or(GONE.to_string(), |s| s.state.clone()),
            age_secs: Some(now.saturating_sub(e.created_at)),
            idle_secs: Some(now.saturating_sub(e.last_busy_at.unwrap_or(e.created_at))),
            environment_id: e.environment_id.clone(),
            cost: found.and_then(|s| s.cost.clone()),
            legacy: false,
        }
    });
    let untracked: Vec<&Sandbox> = sandboxes
        .iter()
        .filter(|s| !entries.iter().any(|e| e.sandbox_id == s.id))
        .collect();
    let of = |want: Owner| {
        untracked
            .iter()
            .filter(move |s| install::owner(s, install_id) == want)
            .map(move |s| untracked_row(s, now, want == Owner::Legacy))
    };
    tracked
        .chain(of(Owner::Mine))
        .chain(of(Owner::Legacy))
        .collect()
}

fn untracked_row(s: &Sandbox, now: u64, legacy: bool) -> Row {
    let created = s.created_at.as_deref().and_then(reaper::parse_rfc3339);
    let repo = s
        .labels
        .get("kifune.repo")
        .map_or("?".to_string(), |r| r.replacen('.', "/", 1));
    Row {
        sandbox_id: s.id.clone(),
        repo,
        tracked: false,
        boat_state: s.state.clone(),
        age_secs: created.map(|c| now.saturating_sub(c)),
        idle_secs: None,
        environment_id: None,
        cost: s.cost.clone(),
        legacy,
    }
}

/// Renders the rows of this install as a table. Legacy rows follow in a
/// second table under `LEGACY_NOTE`.
pub fn render(rows: &[Row]) -> String {
    let (legacy, own): (Vec<Row>, Vec<Row>) = rows.iter().cloned().partition(|r| r.legacy);
    let mut text = render_table(&own);
    if !legacy.is_empty() {
        text.push_str(&format!(
            "
{LEGACY_NOTE}
"
        ));
        text.push_str(&render_table(&legacy));
    }
    text
}

/// Renders the rows as an aligned text table with a header line.
pub fn render_table(rows: &[Row]) -> String {
    if rows.is_empty() {
        return "no kifune sandboxes\n".to_string();
    }
    let header = ["SANDBOX", "REPO", "STATE", "AGE", "IDLE", "ENV", "COST"].map(String::from);
    let lines: Vec<[String; 7]> = std::iter::once(header)
        .chain(rows.iter().map(cells))
        .collect();
    let widths: Vec<usize> = (0..7)
        .map(|i| {
            lines
                .iter()
                .map(|l| l[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    lines
        .iter()
        .map(|l| {
            let padded: Vec<String> = l
                .iter()
                .zip(&widths)
                .map(|(c, w)| format!("{c:<w$}"))
                .collect();
            padded.join("  ").trim_end().to_string() + "\n"
        })
        .collect()
}

fn cells(r: &Row) -> [String; 7] {
    let state = if r.tracked {
        r.boat_state.clone()
    } else {
        format!("{} (untracked)", r.boat_state)
    };
    [
        r.sandbox_id.clone(),
        r.repo.clone(),
        state,
        r.age_secs.map_or("-".to_string(), duration),
        r.idle_secs.map_or("-".to_string(), duration),
        r.environment_id
            .as_deref()
            .map_or("-".to_string(), short_id),
        r.cost.as_ref().map_or("-".to_string(), cost_text),
    ]
}

/// Formats seconds as `45s`, `12m` or `3h05m`.
pub fn duration(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60),
    }
}

/// Keeps the first 8 chars of an environment id. The table only needs
/// enough of the id to tell rows apart.
fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

/// boat has not fixed the cost shape in its docs. A number or a known
/// numeric key prints as dollars. Any other shape prints as compact JSON.
pub fn cost_text(cost: &Value) -> String {
    let number = match cost {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) => COST_KEYS.iter().find_map(|k| o.get(*k)?.as_f64()),
        _ => None,
    };
    match (number, cost) {
        (Some(n), _) => format!("${n:.2}"),
        (None, Value::String(s)) => s.clone(),
        (None, other) => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn entry(id: &str) -> Entry {
        Entry {
            sandbox_id: id.into(),
            environment_id: Some("env-1234567890".into()),
            repo: "octo-user/sample-repo".into(),
            url: None,
            created_at: 1000,
            last_busy_at: Some(1500),
            ever_busy: true,
            first_busy_at: None,
            ..Default::default()
        }
    }

    const ME: &str = "0123456789abcdef";
    const OTHER: &str = "fedcba9876543210";

    fn owned(id: &str, created: &str, install: Option<&str>) -> Sandbox {
        let mut labels = BTreeMap::from([("kifune.repo".into(), "octo-user.sample-repo".into())]);
        if let Some(i) = install {
            labels.insert(install::INSTALL_LABEL.into(), i.into());
        }
        Sandbox {
            id: id.into(),
            state: "idle".into(),
            created_at: Some(created.into()),
            labels,
            cost: Some(serde_json::json!({"dollars": 0.126})),
            ..Sandbox::default()
        }
    }

    fn sandbox(id: &str, created: &str) -> Sandbox {
        owned(id, created, Some(ME))
    }

    #[test]
    fn merge_marks_gone_and_untracked() {
        let entries = [entry("a"), entry("b")];
        let boat = [sandbox("a", "x"), sandbox("c", "1970-01-01T00:16:40Z")];
        let rows = merge(&entries, &boat, 2000, ME);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].boat_state, "idle");
        assert_eq!(rows[0].age_secs, Some(1000));
        assert_eq!(rows[0].idle_secs, Some(500));
        assert_eq!(rows[1].boat_state, "gone");
        assert!(rows[1].cost.is_none());
        assert!(!rows[2].tracked);
        assert_eq!(rows[2].repo, "octo-user/sample-repo");
        assert_eq!(rows[2].age_secs, Some(1000));
    }

    #[test]
    fn table_has_header_and_short_env() {
        let rows = merge(&[entry("a")], &[sandbox("a", "x")], 2000, ME);
        let table = render_table(&rows);
        let lines: Vec<&str> = table.lines().collect();
        assert!(lines[0].starts_with("SANDBOX"));
        assert!(lines[1].contains("env-1234 "), "{table}");
        assert!(lines[1].contains("$0.13"), "{table}");
        assert!(lines[1].contains("16m"), "{table}");
        assert_eq!(render_table(&[]), "no kifune sandboxes\n");
    }

    #[test]
    fn other_installs_are_hidden_and_legacy_rows_are_marked() {
        let boat = [
            owned("mine", "x", Some(ME)),
            owned("theirs", "x", Some(OTHER)),
            owned("old", "x", None),
        ];
        let rows = merge(&[], &boat, 2000, ME);
        let ids: Vec<(&str, bool)> = rows
            .iter()
            .map(|r| (r.sandbox_id.as_str(), r.legacy))
            .collect();
        assert_eq!(ids, vec![("mine", false), ("old", true)]);
    }

    #[test]
    fn a_tracked_entry_matches_a_sandbox_of_any_label() {
        let boat = [owned("a", "x", None)];
        let rows = merge(&[entry("a")], &boat, 2000, ME);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].boat_state, "idle");
        assert!(rows[0].tracked && !rows[0].legacy);
    }

    #[test]
    fn legacy_rows_print_under_the_note() {
        let boat = [owned("mine", "x", Some(ME)), owned("old", "x", None)];
        let text = render(&merge(&[], &boat, 2000, ME));
        let note = text.find(LEGACY_NOTE).expect("note");
        assert!(text.find("mine").unwrap() < note, "{text}");
        assert!(text.find("old").unwrap() > note, "{text}");
        let plain = render(&merge(&[], &boat[..1], 2000, ME));
        assert!(!plain.contains(LEGACY_NOTE), "{plain}");
    }

    #[test]
    fn json_marks_legacy() {
        let rows = merge(&[], &[owned("old", "x", None)], 2000, ME);
        let text = serde_json::to_string(&rows).unwrap();
        assert!(text.contains("\"legacy\":true"), "{text}");
    }

    #[test]
    fn durations_and_costs() {
        assert_eq!(duration(5), "5s");
        assert_eq!(duration(125), "2m");
        assert_eq!(duration(3_900), "1h05m");
        assert_eq!(cost_text(&serde_json::json!(1)), "$1.00");
        assert_eq!(cost_text(&serde_json::json!("n/a")), "n/a");
        assert_eq!(cost_text(&serde_json::json!({"x": 1})), r#"{"x":1}"#);
    }

    #[test]
    fn json_uses_camel_case() {
        let rows = merge(&[entry("a")], &[], 2000, ME);
        let text = serde_json::to_string(&rows).unwrap();
        assert!(text.contains("\"sandboxId\":\"a\""), "{text}");
        assert!(text.contains("\"boatState\":\"gone\""), "{text}");
    }
}
