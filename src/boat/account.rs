//! The boat account reads: `GET /limits` and `GET /me`. `kifune stats` and
//! `kifune doctor` read them. A key needs `account.read` for both calls.
//!
//! Each field is optional, because boat leaves out the plan fields on an
//! unlimited account and adds fields over time. The money and hour fields
//! stay `f64` here. `stats::plan` turns them into whole units.
//!
//! The number fields parse leniently. A float such as `2000000.0`, or a
//! number in a string, still reads, and a field of the wrong type reads as
//! `None`. One odd field must not reject the whole reply.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// Reads a whole number from a JSON number or a numeric string. A float
/// rounds. Any other value gives `None`.
fn number_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().and_then(round_i64)),
        Value::String(s) => s.trim().parse::<f64>().ok().and_then(round_i64),
        _ => None,
    }
}

fn round_i64(f: f64) -> Option<i64> {
    let r = f.round();
    (r.is_finite() && r.abs() < 9e15).then_some(r as i64)
}

fn number_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|f| f.is_finite())
}

fn lenient_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?
        .as_ref()
        .and_then(number_i64))
}

fn lenient_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?
        .as_ref()
        .and_then(number_f64))
}

/// Reads a bool, or the strings `true` and `false` in any case.
fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?.and_then(|v| match v {
        Value::Bool(b) => Some(b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }))
}

/// Reads `blockedReason`. A string keeps its text. Any other value that is
/// not null, `false` or blank keeps its JSON text, so an odd shape never
/// hides a billing block.
fn lenient_reason<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let text = match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::String(s)) => Some(s),
        Some(other) => Some(other.to_string()),
    };
    Ok(text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|s| !s.trim().is_empty()))
}

/// The fields of `GET /limits` that kifune reads.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    #[serde(default, deserialize_with = "lenient_string")]
    pub access_tier: Option<String>,
    #[serde(default, deserialize_with = "lenient_reason")]
    pub blocked_reason: Option<String>,
    #[serde(default, deserialize_with = "lenient_bool")]
    pub can_start: Option<bool>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub sandbox_plan_key: Option<String>,
    #[serde(default, deserialize_with = "lenient_bool")]
    pub unlimited: Option<bool>,
    #[serde(default)]
    pub plan_included: Option<PlanIncluded>,
    #[serde(
        default,
        rename = "last24hUsageSeconds",
        deserialize_with = "lenient_i64"
    )]
    pub last_24h_usage_seconds: Option<i64>,
    /// Why boat refuses a start now, such as a full start window.
    #[serde(default, deserialize_with = "lenient_string")]
    pub start_blocked_reason: Option<String>,
    /// The full start window: a window name, or `true`. kifune keeps the
    /// raw value, because the published schema does not define it.
    #[serde(default)]
    pub start_window_full: Option<Value>,
    #[serde(default, deserialize_with = "lenient_i64")]
    pub subscription_quota_seconds: Option<i64>,
    #[serde(default, deserialize_with = "lenient_i64")]
    pub subscription_remaining_seconds: Option<i64>,
    #[serde(default, deserialize_with = "lenient_i64")]
    pub credit_used_seconds: Option<i64>,
    #[serde(default)]
    pub starts: Option<Starts>,
    #[serde(default)]
    pub wallet: Option<Wallet>,
    #[serde(default)]
    pub keep_going: Option<KeepGoing>,
    /// Null when extra starts are not available now. kifune reads only
    /// whether it is set.
    #[serde(default)]
    pub start_limits_with_wallet: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanIncluded {
    #[serde(default, deserialize_with = "lenient_f64")]
    pub vm_hours: Option<f64>,
    #[serde(default, deserialize_with = "lenient_f64")]
    pub vm_hours_remaining: Option<f64>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub period_end: Option<String>,
}

/// The rolling start windows. A null window means no limit.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Starts {
    #[serde(default, deserialize_with = "lenient_bool")]
    pub unlimited: Option<bool>,
    #[serde(default)]
    pub day: Option<StartWindow>,
    #[serde(default)]
    pub hour: Option<StartWindow>,
    #[serde(default)]
    pub minute: Option<StartWindow>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct StartWindow {
    #[serde(default, deserialize_with = "lenient_i64")]
    pub limit: Option<i64>,
    #[serde(default, deserialize_with = "lenient_i64")]
    pub used: Option<i64>,
    #[serde(default, deserialize_with = "lenient_i64")]
    pub remaining: Option<i64>,
    /// When the window frees a start, if boat sends it.
    #[serde(
        default,
        rename = "resetsAt",
        alias = "resetAt",
        deserialize_with = "lenient_string"
    )]
    pub resets_at: Option<String>,
}

impl StartWindow {
    /// True when the window has a limit and no start left.
    pub fn is_full(&self) -> bool {
        self.limit.is_some() && self.remaining.is_some_and(|r| r <= 0)
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Wallet {
    #[serde(default, deserialize_with = "lenient_f64")]
    pub balance_dollars: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct KeepGoing {
    #[serde(default, deserialize_with = "lenient_bool")]
    pub enabled: Option<bool>,
}

/// The reply to `GET /me`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct MeReply {
    #[serde(default)]
    pub user: Option<Me>,
}

/// The boat account that owns the key.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Me {
    #[serde(default, deserialize_with = "lenient_string")]
    pub login: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub email: Option<String>,
}

/// Why boat refuses a new sandbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// `blockedReason` is set, for example after a trial ends. Only a
    /// billing change clears it.
    Billing {
        #[serde(serialize_with = "crate::stats::email::masked")]
        reason: String,
    },
    /// A rolling start window is full. It clears on its own when the
    /// window moves on.
    StartWindow {
        window: String,
        used: Option<i64>,
        limit: Option<i64>,
        resets_at: Option<String>,
    },
    /// `canStart` is false for a reason that kifune does not know.
    Other {
        #[serde(serialize_with = "crate::stats::email::masked")]
        reason: String,
    },
}

/// The window name when boat says a window is full but not which one.
pub const UNKNOWN_WINDOW: &str = "unknown";

/// The start windows, the slowest to reset first.
const WINDOWS: [&str; 3] = ["day", "hour", "minute"];

impl Limits {
    /// Returns why boat refuses a new sandbox, or `None` when boat allows
    /// one. A set `blockedReason` is a billing block. A refused start with
    /// a full start window is a window block.
    pub fn block(&self) -> Option<Block> {
        if let Some(reason) = self.blocked_reason.clone() {
            return Some(Block::Billing { reason });
        }
        // `canStart: true` wins over a stale `startBlockedReason`.
        let refused = match self.can_start {
            Some(can) => !can,
            None => self.start_blocked_reason.is_some(),
        };
        if !refused {
            return None;
        }
        if let Some((name, w)) = self.full_window() {
            return Some(Block::StartWindow {
                window: name.to_string(),
                used: w.used,
                limit: w.limit,
                resets_at: w.resets_at,
            });
        }
        if self.says_window_full() {
            return Some(Block::StartWindow {
                window: UNKNOWN_WINDOW.to_string(),
                used: None,
                limit: None,
                resets_at: None,
            });
        }
        let reason = self
            .start_blocked_reason
            .clone()
            .unwrap_or_else(|| "canStart is false".to_string());
        Some(Block::Other { reason })
    }

    /// True when `startWindowFull` is `true` or a non-blank string.
    fn says_window_full(&self) -> bool {
        match &self.start_window_full {
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) => !s.trim().is_empty(),
            _ => false,
        }
    }

    fn window(&self, name: &str) -> Option<&StartWindow> {
        let s = self.starts.as_ref()?;
        match name {
            "day" => s.day.as_ref(),
            "hour" => s.hour.as_ref(),
            "minute" => s.minute.as_ref(),
            _ => None,
        }
    }

    /// The full window. `startWindowFull` names it when it is a string.
    /// Otherwise the slowest window with no start left wins.
    fn full_window(&self) -> Option<(&'static str, StartWindow)> {
        let named = self
            .start_window_full
            .as_ref()
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        if let Some(n) = named
            && let Some(name) = WINDOWS.into_iter().find(|w| *w == n)
        {
            return Some((name, self.window(name).cloned().unwrap_or_default()));
        }
        WINDOWS.into_iter().find_map(|n| {
            self.window(n)
                .filter(|w| w.is_full())
                .map(|w| (n, w.clone()))
        })
    }
}

impl Me {
    /// Returns the login, else the email, else `None`. A blank field does
    /// not count.
    pub fn name(&self) -> Option<&str> {
        let filled = |s: &&str| !s.trim().is_empty();
        self.login
            .as_deref()
            .filter(filled)
            .or_else(|| self.email.as_deref().filter(filled))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Limits {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn numbers_parse_leniently() {
        let l = parse(
            r#"{"subscriptionQuotaSeconds":2000000.0,"subscriptionRemainingSeconds":"1971121",
"last24hUsageSeconds":true,"canStart":"yes","planIncluded":{"vmHours":"555.56"}}"#,
        );
        assert_eq!(l.subscription_quota_seconds, Some(2_000_000));
        assert_eq!(l.subscription_remaining_seconds, Some(1_971_121));
        assert_eq!(l.last_24h_usage_seconds, None, "a wrong type reads as None");
        assert_eq!(l.can_start, None);
        assert_eq!(l.plan_included.unwrap().vm_hours, Some(555.56));
    }

    #[test]
    fn a_blocked_reason_is_a_billing_block() {
        let l = parse(r#"{"blockedReason":"subscription_required","canStart":false}"#);
        assert_eq!(
            l.block(),
            Some(Block::Billing {
                reason: "subscription_required".into()
            })
        );
        let blank = parse(r#"{"blockedReason":"  ","canStart":true}"#);
        assert_eq!(blank.block(), None);
    }

    #[test]
    fn a_full_window_is_a_window_block() {
        let l = parse(
            r#"{"blockedReason":null,"canStart":false,"startBlockedReason":"start_limit",
"starts":{"day":{"limit":150,"used":40,"remaining":110},
"hour":{"limit":50,"used":50,"remaining":0,"resetsAt":"2026-12-01T13:00:00Z"},
"minute":{"limit":10,"used":10,"remaining":0}}}"#,
        );
        assert_eq!(
            l.block(),
            Some(Block::StartWindow {
                window: "hour".into(),
                used: Some(50),
                limit: Some(50),
                resets_at: Some("2026-12-01T13:00:00Z".into()),
            }),
            "the slowest full window wins"
        );
    }

    #[test]
    fn start_window_full_names_the_window() {
        let l = parse(
            r#"{"canStart":false,"startWindowFull":"minute",
"starts":{"minute":{"limit":10,"used":10,"remaining":0}}}"#,
        );
        let Some(Block::StartWindow { window, .. }) = l.block() else {
            panic!("{:?}", l.block());
        };
        assert_eq!(window, "minute");
    }

    #[test]
    fn a_full_window_with_can_start_true_is_no_block() {
        let l = parse(r#"{"canStart":true,"starts":{"day":{"limit":1,"used":1,"remaining":0}}}"#);
        assert_eq!(l.block(), None, "extra starts from the wallet");
    }

    #[test]
    fn can_start_false_without_a_window_is_other() {
        assert_eq!(
            parse(r#"{"canStart":false}"#).block(),
            Some(Block::Other {
                reason: "canStart is false".into()
            })
        );
    }

    #[test]
    fn a_blank_login_falls_back_to_the_email() {
        let me: Me =
            serde_json::from_str(r#"{"login":" ","email":"octo-user@example.com"}"#).unwrap();
        assert_eq!(me.name(), Some("octo-user@example.com"));
        let me = Me {
            login: Some(String::new()),
            email: Some("x@example.com".into()),
        };
        assert_eq!(me.name(), Some("x@example.com"));
    }

    #[test]
    fn can_start_true_wins_over_a_start_blocked_reason() {
        let l = parse(
            r#"{"canStart":true,"startBlockedReason":"start_limit",
"starts":{"day":{"limit":150,"used":3,"remaining":147}}}"#,
        );
        assert_eq!(l.block(), None);
        let no_flag = parse(r#"{"startBlockedReason":"start_limit"}"#);
        assert!(no_flag.block().is_some(), "no canStart: the reason counts");
    }

    #[test]
    fn an_odd_blocked_reason_is_still_a_billing_block() {
        for (json, reason) in [
            (r#"{"blockedReason":true,"canStart":true}"#, "true"),
            (
                r#"{"blockedReason":{"code":"subscription_required"}}"#,
                r#"{"code":"subscription_required"}"#,
            ),
        ] {
            assert_eq!(
                parse(json).block(),
                Some(Block::Billing {
                    reason: reason.into()
                }),
                "{json}"
            );
        }
        assert_eq!(parse(r#"{"blockedReason":false}"#).block(), None);
    }

    #[test]
    fn can_start_reads_from_a_string() {
        assert_eq!(parse(r#"{"canStart":"false"}"#).can_start, Some(false));
        assert_eq!(parse(r#"{"canStart":" TRUE "}"#).can_start, Some(true));
    }

    #[test]
    fn a_window_flag_without_a_full_count_is_an_unknown_window() {
        for flag in ["true", r#""week""#] {
            let l = parse(&format!(r#"{{"canStart":false,"startWindowFull":{flag}}}"#));
            assert_eq!(
                l.block(),
                Some(Block::StartWindow {
                    window: UNKNOWN_WINDOW.into(),
                    used: None,
                    limit: None,
                    resets_at: None,
                }),
                "{flag}"
            );
        }
    }
}
