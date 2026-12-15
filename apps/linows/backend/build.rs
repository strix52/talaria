//! The app version.
//!
//! A release build takes the version from the tag through `LOOK_VERSION`;
//! anything else uses the workspace version.

const VERSION_ENV: &str = "LOOK_VERSION";

fn main() {
    println!("cargo:rerun-if-env-changed={VERSION_ENV}");
    let version = std::env::var(VERSION_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=APP_VERSION={version}");
}
