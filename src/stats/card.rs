//! The data of the stats card, read from the `--json` report through one
//! allow-list.
//!
//! The card leaves the machine: `kifune stats --publish` puts it in a gist.
//! So it reads the report only as the `--json` value, and only through the
//! JSON pointers in `ALLOW`. Each allowed field is a number. A string in an
//! allowed slot reads as absent, so no repo name, host name, login, email,
//! path, key or reason can reach the card. The one string that the card
//! reads is the plan `status` tag, and the card compares it with `live`
//! and never copies it.

use serde_json::Value;

use super::Report;
use super::calendar;
use super::render_parts::{dur_ms, usd};

/// One allowed field: the JSON pointer in the `--json` report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    GeneratedAt,
    TzOffsetMin,
    Runs,
    SavedSecs,
    CostMicros,
    LinkP50Ms,
    StreakDays,
    PlanStatus,
    PlanRemainingSecs,
}

/// The allow-list. The card reads no other part of the report.
pub const ALLOW: [(Field, &str); 9] = [
    (Field::GeneratedAt, "/generated_at"),
    (Field::TzOffsetMin, "/tz_offset_min"),
    (Field::Runs, "/totals/runs"),
    (Field::SavedSecs, "/laptop_relief_secs_estimate"),
    (Field::CostMicros, "/totals/cost_micros"),
    (Field::LinkP50Ms, "/link_ms/p50"),
    (Field::StreakDays, "/habits/streaks/current"),
    (Field::PlanStatus, "/plan/status"),
    (Field::PlanRemainingSecs, "/plan/remaining_secs"),
];

/// The numbers on the card. A `None` shows as `-`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CardData {
    pub generated_at: u64,
    pub tz_offset_min: i32,
    pub runs: u64,
    pub saved_secs: u64,
    pub cost_micros: u64,
    pub link_p50_ms: Option<u64>,
    pub streak_days: u64,
    /// The plan seconds left. `None` unless the plan is live.
    pub plan_left_secs: Option<u64>,
}

/// One tile of the card: a label and its value text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub label: &'static str,
    pub value: String,
}

fn pointer(field: Field) -> &'static str {
    ALLOW
        .iter()
        .find(|(f, _)| *f == field)
        .map(|(_, p)| *p)
        .unwrap_or("/")
}

fn num(v: &Value, field: Field) -> Option<u64> {
    v.pointer(pointer(field)).and_then(Value::as_u64)
}

impl CardData {
    /// Reads the card from a `--json` report value through `ALLOW`.
    pub fn from_value(v: &Value) -> CardData {
        let live = v
            .pointer(pointer(Field::PlanStatus))
            .and_then(Value::as_str)
            == Some("live");
        let tz = v
            .pointer(pointer(Field::TzOffsetMin))
            .and_then(Value::as_i64)
            .filter(|m| (-840..=840).contains(m))
            .unwrap_or(0);
        CardData {
            generated_at: num(v, Field::GeneratedAt)
                .unwrap_or(0)
                .min(MAX_GENERATED_AT),
            tz_offset_min: i32::try_from(tz).unwrap_or(0),
            runs: num(v, Field::Runs).unwrap_or(0),
            saved_secs: num(v, Field::SavedSecs).unwrap_or(0),
            cost_micros: num(v, Field::CostMicros).unwrap_or(0),
            link_p50_ms: num(v, Field::LinkP50Ms),
            streak_days: num(v, Field::StreakDays).unwrap_or(0),
            plan_left_secs: live.then(|| num(v, Field::PlanRemainingSecs)).flatten(),
        }
    }

    /// Serializes `report` as `--json` does, then reads it through `ALLOW`.
    pub fn from_report(report: &Report) -> CardData {
        let v = serde_json::to_value(report).unwrap_or(Value::Null);
        CardData::from_value(&v)
    }

    /// The local date of `generated_at`, as `YYYY-MM-DD`.
    pub fn date(&self) -> String {
        let at = self.generated_at.min(MAX_GENERATED_AT);
        let tz = self.tz_offset_min.clamp(-840, 840);
        calendar::date_text(calendar::local_day(at, tz))
    }

    /// The six tiles, in card order.
    pub fn tiles(&self) -> [Tile; 6] {
        let tile = |label, value| Tile { label, value };
        [
            tile("runs", count(self.runs)),
            tile("hours saved", hours(self.saved_secs)),
            tile("cost", money(self.cost_micros)),
            tile(
                "link p50",
                self.link_p50_ms
                    .map_or("-".into(), |ms| dur_ms(ms.min(MAX_LINK_MS))),
            ),
            tile("streak", format!("{}d", count(self.streak_days))),
            tile(
                "plan hours left",
                self.plan_left_secs.map_or("-".into(), hours),
            ),
        ]
    }

    /// The card as plain text: one line per tile, then the date.
    pub fn summary(&self) -> String {
        let mut out: Vec<String> = self
            .tiles()
            .iter()
            .map(|t| format!("  {:<16}{}", t.label, t.value))
            .collect();
        out.push(format!("  {:<16}{}", "as of", self.date()));
        out.join("\n") + "\n"
    }
}

/// The last second of 9999-12-31 at UTC+14, the largest offset. The card
/// clamps `generated_at` to it, so the local date stays four digits in
/// every zone and the day math cannot overflow.
pub const MAX_GENERATED_AT: u64 = 253_402_300_799 - 14 * 3_600;

/// The longest link time that the card shows, 99 days, so it fits.
const MAX_LINK_MS: u64 = 99 * 86_400_000;

/// A count, short above 99,999, such as `120k`, so it fits its tile.
fn count(n: u64) -> String {
    match n {
        0..100_000 => n.to_string(),
        100_000..100_000_000 => format!("{}k", n / 1000),
        _ => format!("{}m", (n / 1_000_000).min(99_999)),
    }
}

/// Seconds as hours with one decimal, such as `12.5h`. From 1,000 hours
/// on, whole hours.
fn hours(secs: u64) -> String {
    let tenths = secs.saturating_add(180) / 360;
    if tenths >= 10_000 {
        return format!("{}h", count(tenths / 10));
    }
    format!("{}.{}h", tenths / 10, tenths % 10)
}

/// Micro-USD, in whole dollars from $10,000 on, so it fits its tile.
fn money(micros: u64) -> String {
    if micros >= 10_000_000_000 {
        return format!("${}", count(micros.saturating_add(500_000) / 1_000_000));
    }
    usd(micros)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_only_numbers_from_allowed_slots() {
        let v = json!({
            "generated_at": 1_700_000_000u64,
            "tz_offset_min": 480,
            "totals": {"runs": "secret-repo", "cost_micros": 2_500_000},
            "laptop_relief_secs_estimate": 45_000,
            "link_ms": {"p50": 31_200},
            "habits": {"streaks": {"current": 4}},
            "plan": {"status": "live", "remaining_secs": 65_520, "login": "x@y.z"},
        });
        let c = CardData::from_value(&v);
        assert_eq!(c.runs, 0);
        assert_eq!(c.cost_micros, 2_500_000);
        assert_eq!(c.plan_left_secs, Some(65_520));
        let tiles: Vec<String> = c.tiles().iter().map(|t| t.value.clone()).collect();
        assert_eq!(tiles, ["0", "12.5h", "$2.50", "31.2s", "4d", "18.2h"]);
    }

    #[test]
    fn plan_counts_only_when_live() {
        let v = json!({"plan": {"status": "skipped", "remaining_secs": 10}});
        assert_eq!(CardData::from_value(&v).plan_left_secs, None);
    }

    #[test]
    fn large_values_stay_short() {
        assert_eq!(count(123_456), "123k");
        assert_eq!(count(u64::MAX), "99999m");
        assert_eq!(hours(3_600 * 12_345), "12345h");
        assert_eq!(money(123_456_789_000), "$123k");
        assert_eq!(money(u64::MAX), "$99999m");
        assert_eq!(hours(u64::MAX), "99999mh");
    }
}
