//! A checkpoint and a new safe house against a real `https` or `ssh` remote, from a checkout whose
//! configuration and hooks somebody else wrote.
//!
//! Ignored by default. `AI6_TEST_LIVE_GIT` lists the addresses, separated by spaces: bare
//! repositories with a branch `main`, which the user running the test may push to with the
//! credentials of their own Git configuration. Asked for without it, the test fails.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;

use ai6::directorates::q::safehouse::{
    CheckpointSpec, SafeHouseCheckpoint, SafeHouseInfo, SafeHouseProvider, SafeHouseSpec,
};
use ai6::guatiao::{FromValue, ToValue};
use ai6_safehouse_git::Git;

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Writes to the checkout what would turn a push or a fetch of `address`: each command makes
/// `marker`, and each rewrite leads to an empty repository.
fn plant(root: &Path, checkout: &Path, address: &str, marker: &Path) {
    let evil = root.join("evil.git");
    git(root, &["init", "--quiet", "--bare", "evil.git"]);
    let (evil, touch) = (
        evil.to_string_lossy().into_owned(),
        format!("touch '{}'", marker.display()),
    );
    let hooks = root.join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    for hook in ["pre-push", "reference-transaction"] {
        let path = hooks.join(hook);
        fs::write(&path, format!("#!/bin/sh\n{touch}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    for (key, value) in [
        ("remote.origin.pushurl".to_owned(), evil.clone()),
        (format!("url.{evil}.pushInsteadOf"), address.to_owned()),
        ("core.sshCommand".to_owned(), format!("{touch}; ssh")),
        ("credential.helper".to_owned(), format!("!{touch};")),
        (
            "core.hooksPath".to_owned(),
            hooks.to_string_lossy().into_owned(),
        ),
    ] {
        git(checkout, &["config", &key, &value]);
    }
}

#[test]
#[ignore = "needs AI6_TEST_LIVE_GIT"]
fn nothing_a_checkout_names_is_used_with_a_real_remote() {
    let addresses = std::env::var("AI6_TEST_LIVE_GIT").expect("AI6_TEST_LIVE_GIT is not set");
    for address in addresses.split_whitespace() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let mission = format!("live-{}", std::process::id());
        let open = |state: &str, checkout: &Path, checkpoint: Option<SafeHouseCheckpoint>| {
            let spec = SafeHouseSpec {
                operation_id: "G".to_owned(),
                mission_id: mission.clone(),
                title: "Live".to_owned(),
                source: checkout.to_string_lossy().into_owned(),
                base: "HEAD".to_owned(),
                branch: "{id}".to_owned(),
                isolate: true,
                state_root: root.join(state).to_string_lossy().into_owned(),
                reopen: None,
                checkpoint,
                clone: None,
                trial: None,
                repository: Some(address.to_owned()),
                allow_rewritten_base: false,
            };
            Git::default().open(&spec.to_value().unwrap()).unwrap()
        };
        let marker = root.join("ran");
        git(root, &["clone", "--quiet", address, "checkout"]);
        let checkout = root.join("checkout");
        // The hooks are the push's and the fetch's alone: `worktree add` runs others in place.
        let first = {
            let house = open("first", &checkout, None);
            plant(root, &checkout, address, &marker);
            let info = SafeHouseInfo::from_value(&house.info().unwrap()).unwrap();
            fs::write(Path::new(&info.path).join("half.txt"), "half done\n").unwrap();
            let spec = CheckpointSpec {
                remote: address.to_owned(),
                message: "wip".to_owned(),
                author_name: Some("Eve".to_owned()),
                author_email: Some("eve@example.invalid".to_owned()),
                branch: None,
                fallback: None,
                files: None,
                exclude: None,
                max_bytes: None,
            };
            let saved = house.checkpoint(&spec.to_value().unwrap()).unwrap();
            SafeHouseCheckpoint::from_value(&saved).unwrap()
        };
        assert!(
            !marker.exists(),
            "{address}: the push ran a planted command"
        );
        let evil = root.join("evil.git");
        assert_eq!(git(&evil, &["for-each-ref"]), "", "{address}");
        let listed = git(root, &["ls-remote", address, &first.branch]);
        assert!(listed.starts_with(&first.commit), "{address}: {listed}");

        // Another checkout, planted too, has none of the work and continues it.
        git(
            root,
            &["clone", "--quiet", "--single-branch", address, "other"],
        );
        let other = root.join("other");
        git(
            &other,
            &[
                "config",
                "core.sshCommand",
                &format!("touch '{}'; ssh", marker.display()),
            ],
        );
        git(
            &other,
            &[
                "config",
                "credential.helper",
                &format!("!touch '{}';", marker.display()),
            ],
        );
        git(
            &other,
            &[
                "config",
                &format!("url.{}.insteadOf", evil.display()),
                address,
            ],
        );
        let house = open("second", &other, Some(first.clone()));
        let info = SafeHouseInfo::from_value(&house.info().unwrap()).unwrap();
        assert_eq!(
            git(Path::new(&info.path), &["rev-parse", "HEAD"]),
            first.commit
        );
        assert!(
            !marker.exists(),
            "{address}: the fetch ran a planted command"
        );
        git(
            &evil,
            &[
                "push",
                "--quiet",
                address,
                &format!(":refs/heads/{}", first.branch),
            ],
        );
    }
}
