//! The peer status that the report shows. The command in
//! `commands::stats::peers` reads each peer over SSH and fills it.

use serde::{Serialize, Serializer};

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

/// The kind of one peer note. `--json` prints only this code, because the
/// note text can hold a host name, an address or a path.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoteCode {
    /// SSH failed, or the remote command failed for another reason.
    SshFailed,
    /// The peer did not answer in time.
    Timeout,
    /// The peer runs a kifune with no `stats --export`.
    OldKifune,
    /// kifune is not on the SSH `PATH` of the peer.
    NotOnPath,
    /// kifune could not write the cache file.
    CacheWrite,
    /// The peer printed more than the size cap.
    TooLarge,
    /// `--offline` skipped SSH.
    Offline,
    /// A peer line came from an install id that another source owns.
    SharedInstallId,
}

/// One note on a peer. The text is for the terminal only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub code: NoteCode,
    pub text: String,
}

impl Note {
    pub fn new(code: NoteCode, text: impl Into<String>) -> Note {
        Note {
            code,
            text: text.into(),
        }
    }
}

/// One peer in the report.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct PeerStatus {
    /// The short host name, or the full name when two peers, or a peer and
    /// this machine, share a short name. The report names the machine so.
    pub name: String,
    pub state: PeerState,
    /// The age of the cached read in seconds. `None` for a live read and
    /// for a missing peer.
    pub age_secs: Option<u64>,
    /// The events from this peer that the report used, after the merge.
    pub events: u64,
    /// The notes on this peer. `--json` prints only their codes.
    #[serde(serialize_with = "codes")]
    pub notes: Vec<Note>,
}

fn codes<S: Serializer>(notes: &[Note], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(notes.iter().map(|n| n.code))
}
