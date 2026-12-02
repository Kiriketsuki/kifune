//! Colours the finished terminal report.
//!
//! `paint` reads the plain text that `render::render` returns, so the
//! layout and the plain output stay the same. Each rule keys on a section
//! heading or on a fixed label at the start of a line, never on a word
//! anywhere in the line. A repo, a host or an account is data, so a rule
//! first marks it `Plain`, and no later rule can style it. Each styled
//! span ends with a reset.

use std::fmt::Write as _;

use super::color::{Depth, Role, style};

/// The glyphs of bars, sparklines and punch-card cells.
const BAR_GLYPHS: &str = "█▉▊▋▌▍▎▏▁▂▃▄▅▆▇▓▒░";

/// The empty punch-card cell.
const DOT: char = '·';

/// The heading prefix. ASCII output is never painted, so only the
/// Unicode prefix matters.
const HEADING: &str = "── ";

/// The spans of one line, by byte range. The first span that claims a
/// byte keeps it.
#[derive(Default)]
struct Spans(Vec<(usize, usize, Role)>);

impl Spans {
    fn add(&mut self, start: usize, end: usize, role: Role) {
        let free = self.0.iter().all(|&(s, e, _)| end <= s || start >= e);
        if start < end && free {
            self.0.push((start, end, role));
        }
    }

    /// Adds `role` on the first `needle` at or after `from`.
    fn find(&mut self, line: &str, from: usize, needle: &str, role: Role) -> Option<usize> {
        let at = line.get(from..)?.find(needle)? + from;
        self.add(at, at + needle.len(), role);
        Some(at)
    }
}

/// Paints `text`, the plain report, line by line.
pub fn paint(text: &str, depth: Depth) -> String {
    let mut section = String::new();
    let mut out = String::with_capacity(text.len() * 2);
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches('\n');
        if let Some(title) = heading_title(body) {
            section = title.to_string();
        }
        let spans = spans(body, &section);
        out.push_str(&apply(body, spans, depth));
        out.push_str(&line[body.len()..]);
    }
    out
}

/// The title of a heading line such as `── Totals ───`.
fn heading_title(line: &str) -> Option<&str> {
    let rest = line.strip_prefix(HEADING)?;
    let end = rest.find(" ─")?;
    Some(&rest[..end])
}

fn apply(line: &str, mut spans: Spans, depth: Depth) -> String {
    spans.0.sort_by_key(|&(s, _, _)| s);
    let mut out = String::with_capacity(line.len() * 2);
    let mut at = 0;
    for (s, e, role) in spans.0 {
        out.push_str(&line[at..s]);
        let st = style(role, depth);
        if role == Role::Plain {
            out.push_str(&line[s..e]);
        } else {
            let _ = write!(out, "{}{}{}", st.render(), &line[s..e], st.render_reset());
        }
        at = e;
    }
    out.push_str(&line[at..]);
    out
}

fn spans(line: &str, section: &str) -> Spans {
    let mut sp = Spans::default();
    let indent = line.len() - line.trim_start().len();
    let t = &line[indent..];
    if let Some(title) = heading_title(line) {
        let end = HEADING.len() + title.len();
        sp.add(0, HEADING.len(), Role::Rule);
        sp.add(HEADING.len(), end, Role::Heading);
        sp.add(end, line.len(), Role::Rule);
        return sp;
    }
    if t.starts_with("kifune stats:") {
        sp.add(indent, indent + "kifune stats:".len(), Role::Title);
        sp.add(indent + "kifune stats:".len(), line.len(), Role::Plain);
        return sp;
    }
    if t.starts_with("WARNING ") {
        sp.add(indent, line.len(), Role::Bad);
        return sp;
    }
    if t.starts_with("plan: unavailable") {
        sp.add(indent, line.len(), Role::Warn);
        return sp;
    }
    semantic(&mut sp, line, indent, section);
    glyphs(&mut sp, line);
    labels(&mut sp, line);
    sp
}

/// The rules that colour a number by its meaning, and the rules that
/// keep data plain.
fn semantic(sp: &mut Spans, line: &str, indent: usize, section: &str) {
    let t = &line[indent..];
    if t.starts_with("peer ") {
        peer(sp, line, indent);
    } else if t.starts_with("runs ") {
        runs(sp, line);
    } else if t.starts_with("sandboxes ") {
        value_after(sp, line, "cost ", Role::Money);
    } else if t.starts_with("laptop relief") {
        value_after(sp, line, "relief  ", Role::Good);
    } else if t.starts_with("account ") {
        let start = indent + "account ".len();
        let end = line.rfind("  plan ").unwrap_or(line.len());
        sp.add(start, end.max(start), Role::Plain);
    } else if t.starts_with("at the 24h rate") || t.starts_with("at the average") {
        forecast(sp, line, indent + "at the average   ".len());
    } else if t.starts_with("at 24h rate ") {
        dense_forecast(sp, line);
    } else if is_record(t) {
        // The label is two words. The date and the repo after it are data.
        let tail = nth_token_start(line, 3).unwrap_or(line.len());
        sp.add(tail, line.len(), Role::Plain);
    } else {
        by_section(sp, line, indent, section);
    }
}

fn by_section(sp: &mut Spans, line: &str, indent: usize, section: &str) {
    let t = &line[indent..];
    match section {
        "Worth it" => {
            if let Some(at) = line.find(" jobs  ~") {
                let name_end = line[..at]
                    .trim_end_matches(|c: char| c.is_ascii_digit())
                    .trim_end()
                    .len();
                sp.add(indent, name_end, Role::Plain);
                value_after(sp, line, " jobs  ", Role::Good);
            }
            if t.starts_with("all machines ~") {
                value_after(sp, line, "machines ", Role::Good);
            }
            if let Some(at) = line.find("  full ") {
                let s = at + "  full ".len();
                let e = token_end(line, s);
                if &line[s..e] != "0" {
                    sp.add(s, e, Role::Warn);
                }
            }
        }
        "Money" => {
            if t.starts_with("idle  $") {
                value_after(sp, line, "idle  ", Role::Warn);
            } else if indent == 4 && !t.starts_with("week of") {
                let end = line.find(" $").unwrap_or(line.len());
                sp.add(indent, end, Role::Plain);
            }
        }
        "Health" => health(sp, line),
        "Teardown" => teardown(sp, line, indent),
        _ => repo_row(sp, line, indent),
    }
}

/// A repo row of the habits list, in both layouts: the name, then
/// `N runs`.
fn repo_row(sp: &mut Spans, line: &str, indent: usize) {
    if line[indent..].starts_with("runs ") {
        return;
    }
    if let Some(at) = line.find(" runs ") {
        let name_end = line[..at]
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .trim_end()
            .len();
        sp.add(indent, name_end, Role::Plain);
    }
}

fn peer(sp: &mut Spans, line: &str, indent: usize) {
    sp.add(indent, indent + "peer".len(), Role::Dim);
    let Some(colon) = line.find(": ") else {
        sp.add(indent + "peer".len(), line.len(), Role::Plain);
        return;
    };
    sp.add(indent + "peer".len(), colon + 2, Role::Plain);
    let state = colon + 2;
    let rest = &line[state..];
    let (word, role) = if rest.starts_with("live") {
        ("live", Role::Good)
    } else if rest.starts_with("stale") {
        ("stale", Role::Warn)
    } else if rest.starts_with("no data") {
        ("no data", Role::Warn)
    } else {
        ("", Role::Plain)
    };
    sp.add(state, state + word.len(), role);
    // The notes after the state come from a peer, so they stay plain.
    if let Some(dot) = line[state..].find(". ") {
        sp.add(state + dot, line.len(), Role::Plain);
    }
}

/// The totals line, `runs 68  linked 64  4 failed: clone 2  refused 2`,
/// or the dense `runs 68 (64 linked, 4 failed: clone 2)  refused 2`.
fn runs(sp: &mut Spans, line: &str) {
    sp.find(line, 0, "no failures", Role::Good);
    if let Some(at) = line.find(" failed") {
        let start = line[..at].rfind([' ', '(']).map_or(0, |p| p + 1);
        let rest = &line[at..];
        let end = at
            + rest
                .find([')'])
                .or_else(|| rest.find("  "))
                .unwrap_or(rest.len());
        sp.add(start, end, Role::Bad);
    }
    if let Some(at) = line.find("  refused ") {
        let s = at + 2;
        sp.add(s, token_end(line, s + "refused ".len()), Role::Warn);
    }
    if let Some(at) = line.find("  linked ") {
        let s = at + "  linked ".len();
        nonzero(sp, line, s, Role::Good);
    } else if let Some(at) = line.find(" linked,") {
        let s = line[..at].rfind('(').map_or(at, |p| p + 1);
        nonzero(sp, line, s, Role::Good);
    }
}

/// Health step rows, `clone  2  2 100%  -`, and the outcomes line.
fn health(sp: &mut Spans, line: &str) {
    let tokens: Vec<(usize, &str)> = tokens(line).collect();
    if let [(_, "outcomes"), ..] = tokens.as_slice() {
        for (i, &(_, word)) in tokens.iter().enumerate() {
            let role = match word {
                "pass" => Role::Good,
                "fail" => Role::Bad,
                _ => continue,
            };
            if let Some(&(s, _)) = tokens.get(i + 1) {
                nonzero(sp, line, s, role);
            }
        }
        return;
    }
    if let [(ss, step), (_, runs), (fs, failed), (ps, pct), ..] = tokens.as_slice() {
        let numeric = |s: &str| s.chars().all(|c| c.is_ascii_digit());
        let is_step = step
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '-' || c == '_');
        if !(is_step && numeric(runs) && numeric(failed) && pct.ends_with('%')) {
            return;
        }
        // A step row: the step name is a label by its place.
        sp.add(*ss, ss + step.len(), Role::Dim);
        if *failed != "0" {
            sp.add(*fs, fs + failed.len(), Role::Bad);
            sp.add(*ps, ps + pct.len(), Role::Bad);
        }
    }
}

fn forecast(sp: &mut Spans, line: &str, at: usize) {
    let Some(rest) = line.get(at..) else { return };
    let role = if rest.starts_with("lasts past") {
        Role::Good
    } else if rest.starts_with("runs out") || rest.starts_with("no hours left") {
        Role::Bad
    } else {
        return;
    };
    sp.add(at, line.len(), role);
}

/// The dense forecasts: `at 24h rate past end  at avg out 2026-12-20`.
fn dense_forecast(sp: &mut Spans, line: &str) {
    for label in ["at 24h rate ", "at avg "] {
        let Some(at) = line.find(label) else { continue };
        let s = at + label.len();
        let rest = &line[s..];
        let (len, role) = if rest.starts_with("past end") {
            ("past end".len(), Role::Good)
        } else if rest.starts_with("none left") {
            ("none left".len(), Role::Bad)
        } else if rest.starts_with("out ") {
            (token_end(line, s + 4) - s, Role::Bad)
        } else {
            continue;
        };
        sp.add(s, s + len, role);
    }
}

fn is_record(t: &str) -> bool {
    [
        "fastest link",
        "longest job",
        "cheapest run",
        "priciest run",
    ]
    .iter()
    .any(|l| t.starts_with(l))
}

/// Styles the token after the first `label`.
fn value_after(sp: &mut Spans, line: &str, label: &str, role: Role) {
    if let Some(at) = line.find(label) {
        let s = at + label.len();
        sp.add(s, token_end(line, s), role);
    }
}

/// Styles the number at `s` when it is not zero.
fn nonzero(sp: &mut Spans, line: &str, s: usize, role: Role) {
    let e = line[s..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(line.len(), |p| s + p);
    if e > s && line[s..e].bytes().any(|b| b != b'0') {
        sp.add(s, e, role);
    }
}

fn token_end(line: &str, s: usize) -> usize {
    line.get(s..)
        .and_then(|r| r.find(' '))
        .map_or(line.len(), |p| s + p)
}

/// The words of `line` with their byte offsets.
fn tokens(line: &str) -> impl Iterator<Item = (usize, &str)> {
    line.split(' ')
        .scan(0, |at, w| {
            let s = *at;
            *at += w.len() + 1;
            Some((s, w))
        })
        .filter(|(_, w)| !w.is_empty())
}

/// The byte offset of word `n`, counted from 0.
fn nth_token_start(line: &str, n: usize) -> Option<usize> {
    tokens(line).nth(n).map(|(s, _)| s)
}

/// Bars and sparklines take the bar colour. An empty punch-card cell is
/// dim.
fn glyphs(sp: &mut Spans, line: &str) {
    let mut run: Option<(usize, Role)> = None;
    for (i, c) in line
        .char_indices()
        .chain(std::iter::once((line.len(), ' ')))
    {
        let role = if BAR_GLYPHS.contains(c) {
            Some(Role::Bar)
        } else if c == DOT {
            Some(Role::Dim)
        } else {
            None
        };
        match (run, role) {
            (Some((_, r)), Some(n)) if r == n => {}
            (prev, next) => {
                if let Some((s, r)) = prev {
                    sp.add(s, i, r);
                }
                run = next.map(|r| (i, r));
            }
        }
    }
}

/// A teardown row, `user  32  46% ███`: the reason is a label by its
/// place.
fn teardown(sp: &mut Spans, line: &str, indent: usize) {
    let mut words = tokens(line);
    if let (Some((s, reason)), Some((_, count))) = (words.next(), words.next())
        && count.bytes().all(|b| b.is_ascii_digit())
        && s == indent
    {
        sp.add(s, s + reason.len(), Role::Dim);
    }
}

/// The label words that the report prints. Only these words go dim, so
/// a word from boat, a peer or a repo never looks like a label.
const LABELS: &[&str] = &[
    "account",
    "active",
    "activity",
    "after",
    "ago",
    "all",
    "at",
    "average",
    "avg",
    "before",
    "boat",
    "boxes",
    "burn",
    "busiest",
    "busy",
    "by",
    "cached",
    "cancel",
    "cheapest",
    "cost",
    "data",
    "day",
    "days",
    "delegated",
    "deleted",
    "end",
    "ended",
    "ends",
    "estimate",
    "events",
    "extra",
    "fail",
    "failed",
    "fastest",
    "Fri",
    "from",
    "full",
    "governor",
    "hour",
    "hours",
    "idle",
    "in",
    "job",
    "job-minute",
    "jobs",
    "kifune",
    "kind",
    "laptop",
    "laptop-hour",
    "last",
    "lasts",
    "left",
    "link",
    "linked",
    "load",
    "longest",
    "machine",
    "machines",
    "max",
    "median",
    "minute",
    "Mon",
    "more",
    "moved",
    "no",
    "none",
    "not",
    "of",
    "off",
    "on",
    "only",
    "other",
    "out",
    "outcomes",
    "p50",
    "p95",
    "pass",
    "past",
    "per",
    "period",
    "plan",
    "priciest",
    "ran",
    "rate",
    "reap",
    "reaper",
    "relief",
    "repo",
    "reported",
    "run",
    "runs",
    "sandbox",
    "sandboxes",
    "Sat",
    "seen",
    "sent",
    "since",
    "slots",
    "starts",
    "step",
    "streak",
    "Sun",
    "the",
    "this",
    "Thu",
    "time",
    "ttl",
    "Tue",
    "unit",
    "used",
    "vm",
    "wallet",
    "Wed",
    "week",
    "with",
    "you",
];

/// Dims each word of `LABELS`. A word may sit in parentheses or end with
/// a colon or a comma. Data that a rule marked plain keeps its look.
fn labels(sp: &mut Spans, line: &str) {
    for (s, w) in tokens(line).collect::<Vec<_>>() {
        let lead = w.len() - w.trim_start_matches('(').len();
        let core = w.trim_start_matches('(').trim_end_matches([')', ':', ',']);
        if is_label(core) {
            sp.add(s + lead, s + lead + core.len(), Role::Dim);
        }
    }
}

fn is_label(w: &str) -> bool {
    LABELS.contains(&w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Removes every escape code, so a painted line can be compared with
    /// the plain one.
    pub fn strip(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for c in chars.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    fn styled(line: &str, section: &str, role: Role) -> Vec<String> {
        let mut sp = spans(line, section);
        sp.0.sort_by_key(|&(s, _, _)| s);
        sp.0.iter()
            .filter(|(_, _, r)| *r == role)
            .map(|&(s, e, _)| line[s..e].to_string())
            .collect()
    }

    #[test]
    fn paint_only_adds_escapes() {
        let text = "── Totals ───\n  runs 3  linked 3  1 failed: clone 1\n";
        let painted = paint(text, Depth::Ansi256);
        assert_ne!(painted, text);
        assert_eq!(strip(&painted), text);
        assert!(painted.ends_with("\x1b[0m\n"));
    }

    #[test]
    fn failures_are_bad_and_no_failures_is_good() {
        let line = "  runs 68  linked 64  4 failed: clone 2, serve 2  refused 2";
        assert_eq!(
            styled(line, "Totals", Role::Bad),
            ["4 failed: clone 2, serve 2"]
        );
        assert_eq!(styled(line, "Totals", Role::Warn), ["refused 2"]);
        assert_eq!(styled(line, "Totals", Role::Good), ["64"]);
        let dense = "runs 68 (64 linked, 4 failed: clone 2, serve 2)  refused 2";
        assert_eq!(styled(dense, "", Role::Bad), ["4 failed: clone 2, serve 2"]);
        assert_eq!(styled(dense, "", Role::Good), ["64"]);
        let clean = "  runs 3  linked 3  no failures";
        assert_eq!(styled(clean, "Totals", Role::Good), ["3", "no failures"]);
    }

    #[test]
    fn data_never_takes_a_rule_style() {
        let repo = "  octo-user/failed-runs                24 runs     $0.18 ████";
        assert!(styled(repo, "Habits", Role::Bad).is_empty());
        assert_eq!(
            styled(repo, "Habits", Role::Plain),
            ["octo-user/failed-runs"]
        );
        let host = "  kiwork               5 jobs  ~1h00m   moved  -";
        assert_eq!(styled(host, "Worth it", Role::Plain), ["kiwork"]);
        assert_eq!(styled(host, "Worth it", Role::Good), ["~1h00m"]);
        let peer = "  peer stale: live, 4 events. note text here";
        assert_eq!(styled(peer, "Machines", Role::Good), ["live"]);
        assert!(!styled(peer, "Machines", Role::Dim).contains(&"text".to_string()));
        let account = "  account cost  plan box_20 (paid)";
        assert_eq!(
            styled(account, "Plan (live from boat)", Role::Plain),
            ["cost"]
        );
    }

    #[test]
    fn health_marks_only_failed_steps() {
        assert_eq!(
            styled(
                "  clone              2   2 100%         -",
                "Health",
                Role::Bad
            ),
            ["2", "100%"]
        );
        assert!(
            styled(
                "  create            68   0   0%     18.8s",
                "Health",
                Role::Bad
            )
            .is_empty()
        );
        let out = "  outcomes  pass 4  fail 1  cancel 0  not reported 70";
        assert_eq!(styled(out, "Health", Role::Good), ["4"]);
        assert_eq!(styled(out, "Health", Role::Bad), ["1"]);
    }

    #[test]
    fn forecasts_and_warnings() {
        let good = "  at the 24h rate  lasts past the period end";
        assert_eq!(
            styled(good, "Plan (live from boat)", Role::Good),
            ["lasts past the period end"]
        );
        let bad = "  at the average   runs out 2026-12-20";
        assert_eq!(
            styled(bad, "Plan (live from boat)", Role::Bad),
            ["runs out 2026-12-20"]
        );
        let dense = "  at 24h rate past end  at avg out 2026-12-20  wallet $1.00";
        assert_eq!(styled(dense, "", Role::Good), ["past end"]);
        assert_eq!(styled(dense, "", Role::Bad), ["out 2026-12-20"]);
        let warn = "  WARNING boat refuses new sandboxes: x fix: boat billing";
        assert_eq!(styled(warn, "Plan (live from boat)", Role::Bad).len(), 1);
    }

    #[test]
    fn headings_bars_and_labels() {
        let h = "── Money ─────";
        assert_eq!(styled(h, "", Role::Heading), ["Money"]);
        let bar = "    30-40s   32 ████▎";
        assert_eq!(styled(bar, "Speed", Role::Bar), ["████▎"]);
        let idle = "  idle  $0.18 of $0.47 (39%) in 5h13m after the last activity (estimate)";
        assert_eq!(styled(idle, "Money", Role::Warn), ["$0.18"]);
        assert!(styled(idle, "Money", Role::Dim).contains(&"estimate".to_string()));
        assert!(is_label("p50") && is_label("Mon") && is_label("job-minute"));
        assert!(!is_label("WARNING") && !is_label("x") && !is_label("paid"));
    }
}
