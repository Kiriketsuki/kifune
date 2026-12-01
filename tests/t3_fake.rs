//! An in-memory `T3Cli` fake. It shows the shape a caller test can copy,
//! because `tests/` files cannot share code with `src/` without a feature.

use std::sync::Mutex;

use kifune::t3::{LinkedEnv, T3Cli, pick_linked};
use kifune::{Error, Result};

#[derive(Default)]
struct FakeT3 {
    envs: Mutex<Vec<LinkedEnv>>,
}

impl T3Cli for FakeT3 {
    fn version(&self) -> Result<String> {
        Ok("0.1.13".into())
    }

    fn linked_environments_enabled(&self) -> Result<bool> {
        Ok(true)
    }

    fn link(&self, url: &str, _pairing_code: &str, _access: &str) -> Result<LinkedEnv> {
        let mut envs = self.envs.lock().unwrap();
        let env = LinkedEnv {
            environment_id: format!("env-{}", envs.len() + 1),
            label: None,
            urls: vec![url.to_string()],
            access: None,
            status: Some("reachable".into()),
        };
        envs.push(env.clone());
        Ok(env)
    }

    fn list(&self) -> Result<Vec<LinkedEnv>> {
        Ok(self.envs.lock().unwrap().clone())
    }

    fn unlink(&self, environment_id: &str) -> Result<()> {
        self.envs
            .lock()
            .map_err(|_| Error::T3("poisoned".into()))?
            .retain(|e| e.environment_id != environment_id);
        Ok(())
    }
}

#[test]
fn fake_links_lists_and_unlinks_idempotently() {
    let t3: Box<dyn T3Cli> = Box::new(FakeT3::default());
    let env = t3
        .link("https://box.dev/", "CODE", "auto-accept-edits")
        .unwrap();
    let listed = t3.list().unwrap();
    assert_eq!(
        pick_linked(&listed, "https://box.dev", None),
        Some(env.clone())
    );
    t3.unlink(&env.environment_id).unwrap();
    t3.unlink(&env.environment_id).unwrap();
    assert!(t3.list().unwrap().is_empty());
}
