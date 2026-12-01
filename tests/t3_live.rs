//! Live checks against the real local T3 CLI. Run them by hand:
//! `cargo test --test t3_live -- --ignored live_ --nocapture`.
//! They only read. No test here links or unlinks an environment.

use kifune::t3::{ProcessT3, T3Cli};

#[test]
#[ignore]
fn live_discover_version_list() {
    let t3 = ProcessT3::discover().expect("discover");
    println!("base_dir: {}", t3.base_dir().display());
    let version = t3.version().expect("version");
    println!("version: {version}");
    let enabled = t3.linked_environments_enabled().expect("settings");
    println!("linked environments enabled: {enabled}");
    let envs = t3.list().expect("list");
    println!("linked environments: {}", envs.len());
    for env in &envs {
        let status = env.status.as_deref().unwrap_or("-");
        println!(
            "  {} {:?} {status} urls={}",
            env.environment_id,
            env.label,
            env.urls.len()
        );
    }
    assert!(version.starts_with(|c: char| c.is_ascii_digit()));
}
