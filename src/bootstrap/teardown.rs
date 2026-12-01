//! Teardown: unlink, then delete, then forget. `down` and the `up`
//! rollback both use it.

use crate::boat::BoatApi;
use crate::error::{Error, Result, redact};
use crate::state::{self, Store};
use crate::t3::T3Cli;

/// Unlinks `env_id` when it is known, deletes the sandbox, and removes the
/// state entry.
///
/// A failed unlink does not stop the delete, because a running sandbox
/// costs money and a stale link does not. The state entry stays when either
/// call fails, so the next `down` or reaper pass retries the unlink. boat
/// answers 404 for a deleted sandbox, and the client counts that as
/// success, so a second run is safe.
pub fn teardown(
    boat: &dyn BoatApi,
    t3: &dyn T3Cli,
    store: &Store,
    sandbox_id: &str,
    env_id: Option<&str>,
) -> Result<()> {
    let unlinked = env_id.map_or(Ok(()), |id| t3.unlink(id));
    let deleted = boat.delete(sandbox_id);
    match (unlinked, deleted) {
        (Ok(()), Ok(())) => {
            store.update(|s| state::without(&s, sandbox_id))?;
            Ok(())
        }
        (Err(u), Ok(())) => Err(u),
        (Ok(()), Err(d)) => Err(d),
        (Err(u), Err(d)) => Err(Error::Step {
            step: "down".to_string(),
            detail: redact(&format!("unlink failed: {u}. delete failed: {d}")),
        }),
    }
}

/// Returns the environment id that state holds for `sandbox_id`.
pub fn tracked_env_id(store: &Store, sandbox_id: &str) -> Result<Option<String>> {
    let st = store.load()?;
    Ok(st
        .sandboxes
        .into_iter()
        .find(|e| e.sandbox_id == sandbox_id)
        .and_then(|e| e.environment_id))
}
