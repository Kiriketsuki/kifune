use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=KIFUNE_BUNDLED_PEER_HELPER");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo supplies OUT_DIR"));
    let helper = out.join("kifune-peer");
    if let Some(source) = env::var_os("KIFUNE_BUNDLED_PEER_HELPER") {
        println!(
            "cargo:rerun-if-changed={}",
            PathBuf::from(&source).display()
        );
        let len = fs::copy(source, helper).expect("copy native peer helper");
        assert!(len > 0, "native peer helper is empty");
    } else {
        fs::write(helper, []).expect("write empty development helper");
    }
}
