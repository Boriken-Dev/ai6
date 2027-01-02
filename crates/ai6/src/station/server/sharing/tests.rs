use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;
use crate::directorates::q::safehouse::{CheckpointSpec, SafeHouseSpec};
use crate::station::plugins::Plugins;
use crate::station::safehouse::SafeHouse;
use crate::station::server::test_support::test_state;
use crate::station::share::Shares;
use crate::station::share::harness::{Fleet, Host, git, program, repository};

/// The `git` safe-house provider Cargo built, loaded from a copy of its own, with the nodes of
/// `fleet` to reach other Stations by.
fn plugins(fleet: Arc<Fleet>) -> Plugins {
    let library = crate::test_binaries::built_library("ai6_safehouse_git")
        .expect("the git safe-house provider is built");
    let scratch = tempfile::Builder::new()
        .prefix("sharing-git-")
        .tempdir_in(library.parent().unwrap())
        .unwrap()
        .keep();
    fs::copy(&library, scratch.join(library.file_name().unwrap())).unwrap();
    Plugins::scan(&[scratch]).station_nodes(fleet)
}

fn spec(source: &Path, state: &Path) -> SafeHouseSpec {
    SafeHouseSpec {
        operation_id: "G".to_owned(),
        mission_id: "mission-1".to_owned(),
        title: "Carry on".to_owned(),
        source: source.to_string_lossy().into_owned(),
        base: "HEAD".to_owned(),
        branch: "{operation}/{id}".to_owned(),
        isolate: true,
        state_root: state.to_string_lossy().into_owned(),
        reopen: None,
        checkpoint: None,
        trial: None,
        clone: None,
        repository: None,
        allow_rewritten_base: false,
    }
}

#[test]
fn a_mission_checkpointed_at_one_station_goes_on_at_another_with_its_uncommitted_work() {
    let root = tempfile::tempdir().unwrap();
    let a_root = root.path().join("a");
    // Both Stations' copy of the project, with a build folder their `.gitignore` leaves out.
    let a_source = a_root.join("projects").join("g");
    repository(&a_source, "README.md", "history.txt");
    fs::write(a_source.join(".gitignore"), "target/\n").unwrap();
    git(&a_source, &["add", "."]);
    git(&a_source, &["commit", "--quiet", "-m", "ignore the build"]);
    let b_source = root.path().join("b").join("projects").join("g");
    fs::create_dir_all(b_source.parent().unwrap()).unwrap();
    git(
        root.path(),
        &[
            "clone",
            "--quiet",
            a_source.to_str().unwrap(),
            b_source.to_str().unwrap(),
        ],
    );

    // Station `a` keeps the bare repository and lends it through its node; `b` asks for it.
    let shares = Shares::new(a_root.join("shared"));
    let node = Host::new();
    let fleet_a = Fleet::new("a");
    let fleet_b = Fleet::new("b");
    node.grant(fleet_b.id(), shares.grant("b").unwrap());
    fleet_b.knows("a", Ok(node.address()));
    let b_state = root.path().join("b-state");
    fs::create_dir_all(&b_state).unwrap();
    let mut state = test_state(&b_state, "", "[agent.007]\nhandler = \"mock-agent\"\n");
    state.station_id = "b".to_owned();
    state.plugins = Arc::new(plugins(fleet_b));
    state.station.share_program = Some(PathBuf::from(program()));
    let provider = state.plugins.safehouse("git", None).unwrap();

    // The Mission works on `a`: a file nothing committed, and a build folder that is ignored.
    let house =
        SafeHouse::open(provider.as_ref(), &spec(&a_source, &a_root.join("state"))).unwrap();
    fs::write(house.path().join("uncommitted.txt"), "half done\n").unwrap();
    fs::create_dir_all(house.path().join("target")).unwrap();
    fs::write(house.path().join("target").join("out.bin"), "build output").unwrap();
    // It saves to its own Station's kept repository: no link, a path.
    let own = Sharing::new(fleet_a, program(), shares)
        .lend(
            "a",
            &Asked::Kept {
                operation: "G".to_owned(),
                push: true,
            },
        )
        .unwrap();
    assert_eq!(own.protocols(), "file");
    let mut saved = house
        .checkpoint(&CheckpointSpec {
            remote: own.address().to_owned(),
            message: "checkpoint".to_owned(),
            author_name: Some("t".to_owned()),
            author_email: Some("t@example.invalid".to_owned()),
            branch: None,
            fallback: None,
            files: None,
            exclude: None,
            max_bytes: None,
        })
        .unwrap();
    // What the record keeps is the word.
    saved.remote = "station:a".to_owned();

    // It goes on at `b`, which fetches from `a` over the link it has.
    let (checkpoint, lend) = fetchable(&state, Some("G"), Some(saved)).unwrap();
    let lend = lend.expect("a pipe for the fetch");
    assert!(checkpoint.as_ref().unwrap().remote.starts_with("ext::"));
    let mut resumed = spec(&b_source, &root.path().join("b").join("state"));
    resumed.checkpoint = checkpoint;
    let continued =
        SafeHouse::open(provider.as_ref(), &resumed).map_err(|error| lend.said(&error.to_string()));
    let continued = continued.unwrap();
    assert_eq!(
        fs::read_to_string(continued.path().join("uncommitted.txt")).unwrap(),
        "half done\n"
    );
    assert!(
        !continued.path().join("target").exists(),
        "an ignored build folder travelled"
    );
}

#[test]
fn a_checkpoint_kept_anywhere_else_is_fetched_as_it_is() {
    let root = tempfile::tempdir().unwrap();
    let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
    let saved = SafeHouseCheckpoint {
        remote: "https://git.example.invalid/team/g".to_owned(),
        branch: "G/m".to_owned(),
        commit: "0".repeat(40),
        base: None,
    };
    let (checkpoint, lend) = fetchable(&state, Some("G"), Some(saved.clone())).unwrap();
    assert_eq!(checkpoint, Some(saved));
    assert!(lend.is_none());
}
