//! Names the build: `AI6_BUILD` in the environment when it is set, else what `git describe`
//! says of the checkout, else the package version. A Station reads a runner's build to tell a
//! runner made from other source (`ai6 theater provision` installs the Station's own).
//!
//! It names no rerun trigger, so Cargo runs it again whenever a file of this package changes.

use std::process::Command;

fn main() {
    let named = std::env::var("AI6_BUILD")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let described = || {
        let output = Command::new("git")
            .args(["describe", "--always", "--dirty", "--abbrev=12"])
            .output()
            .ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        let text = text.trim();
        (output.status.success() && !text.is_empty()).then(|| text.to_owned())
    };
    let build = named
        .or_else(described)
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_default());
    println!("cargo:rustc-env=AI6_BUILD={build}");
}
