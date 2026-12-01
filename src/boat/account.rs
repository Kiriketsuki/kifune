//! The boat account reads: `GET /limits` and `GET /me`. `kifune stats` and
//! `kifune doctor` read them. A key needs `account.read` for both calls.
//!
//! Each field is optional, because boat leaves out the plan fields on an
//! unlimited account and adds fields over time. The money and hour fields
//! stay `f64` here. `stats::plan` turns them into whole units.

use serde::Deserialize;

/// The fields of `GET /limits` that kifune reads.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    #[serde(default)]
    pub access_tier: Option<String>,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    #[serde(default)]
    pub can_start: Option<bool>,
    #[serde(default)]
    pub sandbox_plan_key: Option<String>,
    #[serde(default)]
    pub unlimited: Option<bool>,
    #[serde(default)]
    pub plan_included: Option<PlanIncluded>,
    #[serde(default, rename = "last24hUsageSeconds")]
    pub last_24h_usage_seconds: Option<i64>,
    #[serde(default)]
    pub subscription_quota_seconds: Option<i64>,
    #[serde(default)]
    pub subscription_remaining_seconds: Option<i64>,
    #[serde(default)]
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
    #[serde(default)]
    pub vm_hours: Option<f64>,
    #[serde(default)]
    pub vm_hours_remaining: Option<f64>,
    #[serde(default)]
    pub period_end: Option<String>,
}

/// The rolling start windows. A null window means no limit.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Starts {
    #[serde(default)]
    pub unlimited: Option<bool>,
    #[serde(default)]
    pub day: Option<StartWindow>,
    #[serde(default)]
    pub hour: Option<StartWindow>,
    #[serde(default)]
    pub minute: Option<StartWindow>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq, serde::Serialize)]
pub struct StartWindow {
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub used: Option<i64>,
    #[serde(default)]
    pub remaining: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Wallet {
    #[serde(default)]
    pub balance_dollars: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct KeepGoing {
    #[serde(default)]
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
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

impl Limits {
    /// Returns the reason that boat refuses a new sandbox, or `None` when
    /// boat allows one. A set `blockedReason` and `canStart: false` both
    /// block.
    pub fn block(&self) -> Option<String> {
        match (&self.blocked_reason, self.can_start) {
            (Some(r), _) if !r.trim().is_empty() => Some(r.clone()),
            (_, Some(false)) => Some("canStart is false".to_string()),
            _ => None,
        }
    }
}

impl Me {
    /// Returns the login, else the email, else `None`.
    pub fn name(&self) -> Option<&str> {
        self.login
            .as_deref()
            .or(self.email.as_deref())
            .filter(|s| !s.trim().is_empty())
    }
}
