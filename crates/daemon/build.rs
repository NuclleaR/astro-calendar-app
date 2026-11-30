//! Compiles the OAuth client IDs into the daemon (research R6, `option_env!` in config.rs).
//!
//! A variable set in the environment wins (CI uses repository secrets). Otherwise it comes from
//! `.env` in the workspace root, which git ignores.

#[path = "build_env.rs"]
mod build_env;

use std::path::Path;

const KEYS: [&str; 3] = [
    "ASTRO_MS_CLIENT_ID",
    "ASTRO_GOOGLE_CLIENT_ID",
    "ASTRO_GOOGLE_CLIENT_SECRET",
];

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("set by Cargo");
    let dotenv = Path::new(&manifest_dir).join("../../.env");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_env.rs");
    println!("cargo:rerun-if-changed={}", dotenv.display());
    for key in KEYS {
        println!("cargo:rerun-if-env-changed={key}");
    }

    let from_file = std::fs::read_to_string(&dotenv)
        .map(|text| build_env::read_env(&text))
        .unwrap_or_default();
    for key in KEYS {
        let set_in_environment = std::env::var(key).is_ok_and(|v| !v.is_empty());
        if set_in_environment {
            continue;
        }
        if let Some((_, value)) = from_file.iter().find(|(k, _)| k == key) {
            println!("cargo:rustc-env={key}={value}");
        }
    }
}
