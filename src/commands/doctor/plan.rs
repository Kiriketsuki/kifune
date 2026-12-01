//! The boat plan check and the boat account INFO line (#25).
//!
//! A key of an account whose trial ended passes every other check, and
//! then `up` fails at `create`. `GET /limits` names the block, so doctor
//! fails on a set `blockedReason` or on `canStart: false`. A full start
//! window also sets `canStart: false`, but it clears on its own, so it is
//! a WARN line. A failed read is a WARN line too, because a key without
//! `account.read` still runs `up`.

use super::{Check, FIX_BOAT_DOWN, Inputs, Outcome, info_line};
use crate::boat::BoatApi;
use crate::boat::account::Block;
use crate::error::{Error, redact};
use crate::stats::plan::warning;
use crate::stats::render_plan::FIX_BILLING;

/// The fix for a key that cannot read the plan.
pub const FIX_ACCOUNT_READ: &str = "give the boat key the account.read scope, or ignore this line";

/// The fix for a full start window. A paid account needs no billing
/// change, because the window frees a start on its own.
pub const FIX_START_WINDOW: &str =
    "wait for the window to reset, or turn on extra starts with boat billing";

/// The boat page that shows the plan of the signed-in account.
pub const DASHBOARD: &str = "https://boat.dev/dashboard";

fn boat(inp: &Inputs) -> Option<Box<dyn BoatApi>> {
    let cfg = inp.config.as_ref().ok()?;
    let key = inp.api_key.as_ref().ok()?;
    Some((inp.boat)(cfg, key))
}

fn is_refused(e: &Error) -> bool {
    matches!(
        e,
        Error::Boat {
            status: 401 | 403,
            ..
        }
    )
}

/// The account name from `GET /me`, or `None` when the call fails.
fn account_name(boat: &dyn BoatApi) -> Option<String> {
    boat.me().ok().flatten()?.name().map(str::to_string)
}

/// Fails when boat refuses new sandboxes. It is absent without a config, a
/// key or a client that reads the plan.
pub fn check(inp: &Inputs) -> Option<Check> {
    let boat = boat(inp)?;
    let outcome = match boat.limits() {
        Ok(None) => return None,
        Ok(Some(limits)) => match limits.block() {
            None => Outcome::Pass(format!(
                "can start sandboxes, plan {}",
                limits.sandbox_plan_key.as_deref().unwrap_or("unknown")
            )),
            Some(block @ Block::StartWindow { .. }) => Outcome::Warn {
                detail: redact(&format!(
                    "boat refuses new starts: {}",
                    warning(&block, &str::to_string)
                )),
                fix: FIX_START_WINDOW.to_string(),
            },
            Some(Block::Billing { reason } | Block::Other { reason }) => {
                let tier = limits.access_tier.as_deref().unwrap_or("unknown");
                let who = account_name(boat.as_ref())
                    .map_or("the account of this key".to_string(), |n| {
                        format!("boat account {n}")
                    });
                Outcome::Fail {
                    detail: redact(&format!(
                        "boat refuses new sandboxes: {reason}, access tier {tier}"
                    )),
                    fix: format!("{FIX_BILLING}, or open {DASHBOARD} as {who}, then kifune doctor"),
                }
            }
        },
        Err(e) => Outcome::Warn {
            detail: format!("cannot read the plan: {}", redact(&e.to_string())),
            fix: if is_refused(&e) {
                FIX_ACCOUNT_READ.to_string()
            } else {
                FIX_BOAT_DOWN.to_string()
            },
        },
    };
    Some(Check {
        name: "boat plan".to_string(),
        outcome,
    })
}

/// Names the boat account of the key, so the user sees which account a
/// machine uses. It is absent without a config, a key or a client that
/// reads `/me`.
pub fn account_info(inp: &Inputs) -> Option<Check> {
    let boat = boat(inp)?;
    let detail = match boat.me() {
        Ok(None) => return None,
        Ok(Some(me)) => me.name().unwrap_or("unknown").to_string(),
        Err(e) => format!("unknown ({})", redact(&e.to_string())),
    };
    Some(info_line("boat account", detail))
}
