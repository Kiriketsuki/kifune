//! The terminal lines of the v0.3.0 sections: worth it, money, health and
//! machines. Every line fits in 80 columns.

use super::Report;
use super::health::Health;
use super::money::{CostRow, Money};
use super::peers::{PeerState, PeerStatus};
use super::render::{Charset, WIDTH};
use super::render_parts::{bar, clean, clip, dur, dur_ms, heading, pct, usd};
use super::worth::{MachineWorth, SlotCount};

/// How many rows each cost group shows.
const COST_ROWS: usize = 5;

/// How many governor levels one machine line shows.
const LEVELS: usize = 3;

/// The width of a machine or group name column.
const NAME: usize = 30;

/// Returns the worth-it, money and health sections, and the machines
/// section when the config names a peer.
pub fn lines(r: &Report, cs: Charset) -> Vec<String> {
    let mut out = vec![heading("Worth it", cs)];
    out.extend(worth(r, cs));
    out.push(heading("Money", cs));
    out.extend(money(&r.money, r.totals.cost_micros, cs));
    out.push(heading("Health", cs));
    out.extend(health(&r.health, cs));
    if !r.peers.is_empty() {
        out.push(heading("Machines", cs));
        out.extend(peer_lines(&r.peers, cs));
    }
    out.into_iter().map(|l| clip(&l, WIDTH, cs)).collect()
}

/// The dense layout gets only the peer lines, so a stale peer still shows.
pub fn dense_lines(r: &Report, cs: Charset) -> Vec<String> {
    peer_lines(&r.peers, cs)
        .into_iter()
        .map(|l| clip(&l, WIDTH, cs))
        .collect()
}

fn per_hour(micros: Option<u64>) -> String {
    micros.map_or("-".to_string(), |m| format!("{} per laptop-hour", usd(m)))
}

fn worth(r: &Report, cs: Charset) -> Vec<String> {
    let w = &r.worth_it;
    if w.machines.is_empty() {
        return vec!["  - (no runs)".to_string()];
    }
    let mut out: Vec<String> = w
        .machines
        .iter()
        .flat_map(|m| machine_worth(m, cs))
        .collect();
    out.push(format!(
        "  all machines ~{} of job time moved, {} (estimate)",
        dur(w.job_secs),
        per_hour(w.cost_per_laptop_hour_micros)
    ));
    out
}

fn level(s: &SlotCount) -> String {
    format!("{} of {} busy x{}", s.busy, s.slots, s.runs)
}

fn machine_worth(m: &MachineWorth, cs: Charset) -> Vec<String> {
    let load = m
        .load_1m_p50_x100
        .map_or("-".to_string(), |l| format!("{}.{:02}", l / 100, l % 100));
    let slots = if m.governor.is_empty() {
        "no governor data".to_string()
    } else {
        let parts: Vec<String> = m.governor.iter().take(LEVELS).map(level).collect();
        format!("slots {}  full {}", parts.join(", "), m.left_full_governor)
    };
    vec![
        format!(
            "  {:<16} {:>4} jobs  ~{:<7} moved  {}",
            clip(&m.machine, 16, cs),
            m.jobs,
            dur(m.job_secs),
            per_hour(m.cost_per_laptop_hour_micros)
        ),
        format!("  {:<16} load p50 {load}  {slots}", ""),
    ]
}

fn cost_rows(title: &str, rows: &[CostRow], cs: Charset) -> Vec<String> {
    let max = rows.first().map_or(0, |r| r.cost_micros);
    let shown = rows.iter().take(COST_ROWS).map(|r| {
        format!(
            "    {:<NAME$} {:>9} {:>4} boxes {}",
            clip(&r.name, NAME, cs),
            usd(r.cost_micros),
            r.sandboxes,
            bar(r.cost_micros, max, 20, cs)
        )
    });
    let more = rows.len().saturating_sub(COST_ROWS);
    std::iter::once(format!("  by {title}"))
        .chain(shown)
        .chain((more > 0).then(|| format!("    +{more} more")))
        .collect()
}

fn money(m: &Money, total: u64, cs: Charset) -> Vec<String> {
    if m.by_repo.is_empty() {
        return vec!["  - (no deleted sandboxes)".to_string()];
    }
    let mut out = cost_rows("repo", &m.by_repo, cs);
    out.extend(cost_rows("machine", &m.by_machine, cs));
    out.extend(cost_rows("job kind", &m.by_job_kind, cs));
    out.push("  by week".to_string());
    let max = m.weekly.iter().map(|w| w.cost_micros).max().unwrap_or(0);
    out.extend(m.weekly.iter().map(|w| {
        format!(
            "    week of {}  {:>9} {:>4} boxes {}",
            w.week,
            usd(w.cost_micros),
            w.sandboxes,
            bar(w.cost_micros, max, 30, cs)
        )
    }));
    out.push(format!(
        "  idle  {} of {} ({}%) in {} after the last activity (estimate)",
        usd(m.idle_cost_micros),
        usd(total),
        pct(m.idle_cost_micros, total),
        dur(m.idle_secs)
    ));
    out
}

fn health(h: &Health, cs: Charset) -> Vec<String> {
    if h.steps.is_empty() {
        return vec!["  - (no runs)".to_string()];
    }
    let mut out = vec![format!(
        "  {:<14} {:>5} {:>8} {:>9}",
        "step", "runs", "failed", "p50"
    )];
    out.extend(h.steps.iter().map(|s| {
        format!(
            "  {:<14} {:>5} {:>3} {:>3}% {:>9}",
            clip(&s.step, 14, cs),
            s.runs,
            s.failed,
            pct(s.failed, s.runs),
            s.p50_ms.map_or("-".to_string(), dur_ms)
        )
    }));
    out.push("  link time by week".to_string());
    let max = h
        .link_weekly
        .iter()
        .filter_map(|w| w.p50_ms)
        .max()
        .unwrap_or(0);
    out.extend(h.link_weekly.iter().map(|w| {
        let p50 = w.p50_ms.map_or("-".to_string(), dur_ms);
        format!(
            "    week of {}  p50 {:>6} {:>4} linked {}",
            w.week,
            p50,
            w.linked,
            bar(w.p50_ms.unwrap_or(0), max, 30, cs)
        )
    }));
    let o = &h.outcomes;
    out.push(format!(
        "  outcomes  pass {}  fail {}  cancel {}  not reported {}",
        o.pass, o.fail, o.cancel, o.unset
    ));
    out
}

fn peer_lines(peers: &[PeerStatus], cs: Charset) -> Vec<String> {
    peers
        .iter()
        .map(|p| {
            let state = match p.state {
                PeerState::Live => format!("live, {} events", p.events),
                PeerState::Stale => format!(
                    "stale, cached {} ago, {} events",
                    p.age_secs.map_or("-".to_string(), dur),
                    p.events
                ),
                PeerState::Missing => "no data".to_string(),
            };
            let note: String = p
                .notes
                .iter()
                .map(|n| format!(". {}", clean(&n.text)))
                .collect();
            format!("  peer {}: {state}{note}", clip(&clean(&p.name), NAME, cs))
        })
        .collect()
}
