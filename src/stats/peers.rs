//! The peer status that the report shows. The command in
//! `commands::stats::peers` reads each peer over SSH and fills it.

use serde::Serialize;

/// Where the events of one peer came from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PeerState {
    /// The peer answered now.
    Live,
    /// The peer did not answer, so the report uses the last cached read.
    Stale,
    /// The peer did not answer and no cache exists.
    Missing,
}

/// One peer in the report.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct PeerStatus {
    /// The short host name, as the report names the machine.
    pub name: String,
    pub state: PeerState,
    /// The age of the cached read in seconds. `None` for a live read and
    /// for a missing peer.
    pub age_secs: Option<u64>,
    /// The events that the report used from this peer.
    pub events: u64,
    /// One line on why the read failed, or `None`.
    pub note: Option<String>,
}
