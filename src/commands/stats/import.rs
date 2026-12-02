//! Reads the text that `kifune stats --export` printed on a peer, and
//! writes that text on this machine.
//!
//! The export starts with one `private_owners` line: the explicit owners of
//! the peer. An older reader skips it as an unknown kind. Every event from a
//! peer loses its control characters, so no peer string can change the
//! terminal. An event more than one day in the future is dropped.

use serde::{Deserialize, Serialize};

use crate::events::{self, Body, Event};
use crate::guard::{self, clean_reason};

/// The `kind` of the owners line.
pub const OWNERS_KIND: &str = "private_owners";

/// How far in the future a peer event may lie, in seconds. A clock that is
/// a little off still counts. A wrong year does not.
pub const FUTURE_SLACK_SECS: u64 = 86_400;

/// The UTC offsets that exist, in minutes: UTC-14:00 to UTC+14:00. A peer
/// line outside them would land years away in the calendar.
pub const TZ_RANGE_MIN: std::ops::RangeInclusive<i32> = -840..=840;

/// The first line of an export.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct OwnersLine {
    pub v: u32,
    pub kind: String,
    pub owners: Vec<String>,
}

/// The owners line for `owners`, with its line end.
pub fn owners_line(owners: &[String]) -> serde_json::Result<String> {
    let line = OwnersLine {
        v: events::EVENT_VERSION,
        kind: OWNERS_KIND.to_string(),
        owners: owners.to_vec(),
    };
    Ok(serde_json::to_string(&line)? + "\n")
}

/// What one export holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Export {
    pub events: Vec<Event>,
    /// The private owners that the peer named. Each is a valid owner name.
    pub private_owners: Vec<String>,
}

/// Reads an export. `now` is unix seconds on this machine.
pub fn read(text: &str, now: u64) -> Export {
    let private_owners = text
        .lines()
        .filter_map(|l| serde_json::from_str::<OwnersLine>(l).ok())
        .filter(|l| l.kind == OWNERS_KIND)
        .flat_map(|l| l.owners)
        .filter(|o| guard::is_valid_name(o))
        .collect();
    let limit = now.saturating_add(FUTURE_SLACK_SECS);
    let events = events::parse(text)
        .into_iter()
        .filter(|e| e.at <= limit && TZ_RANGE_MIN.contains(&e.tz_offset_min))
        .map(clean)
        .collect();
    Export {
        events,
        private_owners,
    }
}

fn c(s: &str) -> String {
    clean_reason(s)
}

fn co(s: Option<String>) -> Option<String> {
    s.map(|x| c(&x))
}

/// Removes control characters and escape sequences from each string.
pub fn clean(e: Event) -> Event {
    let body = match e.body {
        Body::Up(u) => Body::Up(events::Up {
            sandbox_id: co(u.sandbox_id),
            repo: c(&u.repo),
            git_ref: co(u.git_ref),
            sandbox_type: c(&u.sandbox_type),
            steps: u
                .steps
                .into_iter()
                .map(|s| events::StepTime {
                    step: c(&s.step),
                    ms: s.ms,
                })
                .collect(),
            failed_step: co(u.failed_step),
            job_label: co(u.job_label),
            error_code: co(u.error_code),
            error_message: co(u.error_message),
            ..u
        }),
        Body::Delegate(d) => Body::Delegate(events::Delegate {
            sandbox_id: c(&d.sandbox_id),
            repo: c(&d.repo),
            ..d
        }),
        Body::Down(d) => Body::Down(events::Down {
            sandbox_id: c(&d.sandbox_id),
            repo: co(d.repo),
            ..d
        }),
        Body::Explicit(x) => Body::Explicit(events::Explicit {
            repo: c(&x.repo),
            github_user: c(&x.github_user),
            reason: c(&x.reason),
            grant: x.grant.as_ref().map(|g| c(g)),
        }),
    };
    Event {
        install_id: c(&e.install_id),
        body,
        ..e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: &str = r#"{"v":1,"install_id":"bbbbbbbbbbbbbbbb","at":100,"tz_offset_min":0,"kind":"up","sandbox_id":"bx_1","repo":"octo-user/app\u001b[31m","git_ref":null,"sandbox_type":"default","steps":[{"step":"cre\u0007ate","ms":5}],"total_ms":5,"failed_step":null}"#;

    #[test]
    fn reads_owners_cleans_strings_and_drops_future_lines() {
        let future = UP.replace("\"at\":100", "\"at\":999999");
        let text = format!(
            "{}{UP}\n{future}\n",
            owners_line(&["example-org".into(), "-bad".into()]).unwrap()
        );
        let x = read(&text, 1_000);
        assert_eq!(x.private_owners, ["example-org"]);
        assert_eq!(x.events.len(), 1, "the future line is dropped");
        let Body::Up(u) = &x.events[0].body else {
            panic!("an up line")
        };
        assert_eq!(u.repo, "octo-user/app");
        assert_eq!(u.steps[0].step, "create");
    }

    #[test]
    fn a_line_with_an_impossible_utc_offset_is_dropped() {
        let far = UP.replace("\"tz_offset_min\":0", "\"tz_offset_min\":2147483647");
        let east = UP.replace("\"tz_offset_min\":0", "\"tz_offset_min\":840");
        let west = UP.replace("\"tz_offset_min\":0", "\"tz_offset_min\":-841");
        let edge = UP.replace("\"tz_offset_min\":0", "\"tz_offset_min\":-840");
        let x = read(&[far, east, west, edge].join("\n"), 1_000);
        let kept: Vec<i32> = x.events.iter().map(|e| e.tz_offset_min).collect();
        assert_eq!(kept, [840, -840]);
    }

    #[test]
    fn an_older_reader_skips_the_owners_line() {
        let line = owners_line(&["example-org".into()]).unwrap();
        assert!(events::parse(&line).is_empty());
    }
}
