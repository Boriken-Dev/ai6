//! A Station's state folder written before its keys and peers were kept through a storage.

use std::time::{Duration, UNIX_EPOCH};

use cabuya::auth::Method;
use coqui_peer::storage::Folder;

use super::identity::{
    Clock, IDENTITY_FILE, NEXT_IDENTITY_FILE, Policy, RotationOptions, TrustStore, open_identity,
    open_peers, open_peers_rotating, pending_successor,
};
use super::node::key;
use super::private_files::LINK_IDENTITY_FILE;
use crate::private_file::open_link_key;

#[path = "../../tests/written_state/mod.rs"]
mod written_state;

use written_state::{STATION, Written};

/// When the folder was written, in Unix seconds: its waiting list, invitation and rotation run from it.
const WRITTEN_AT: u64 = 1_798_588_800;

#[test]
fn a_station_keeps_the_keys_of_a_folder_written_before() {
    let written = Written::new(STATION);
    let dir = written.path();

    let own = open_identity(dir).unwrap().fingerprint();
    assert_eq!(own, written.id(IDENTITY_FILE));
    let next = pending_successor(dir).unwrap().expect("a successor");
    assert_eq!(next.fingerprint(), written.id(NEXT_IDENTITY_FILE));
    assert_eq!(key::id(dir).unwrap(), written.id(key::KEY_FILE));
    let repair = key::repair_id(dir).unwrap();
    assert_eq!(repair, written.id(key::REPAIR_KEY_FILE));
    let link = open_link_key(&dir.join(LINK_IDENTITY_FILE), Method::DEFAULT).unwrap();
    assert_eq!(link.peer_id(), written.id(LINK_IDENTITY_FILE));

    written.assert_unchanged(&[]);
}

#[test]
fn a_station_keeps_every_peer_of_a_folder_written_before() {
    let written = Written::new(STATION);
    let now = UNIX_EPOCH + Duration::from_secs(WRITTEN_AT + 60);
    let store = open_peers_rotating(
        written.path(),
        &Policy::default(),
        RotationOptions::default(),
        Clock::from_fn(move || now),
    )
    .unwrap();

    assert_eq!(store.accepted().unwrap(), written.ids("accepted"));
    let waiting = store.waiting().unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].id, written.id("waiting"));
    assert_eq!(waiting[0].source, Some("192.0.2.7:40000".parse().unwrap()));
    let successors = store.successors().unwrap();
    assert_eq!(successors.len(), 1);
    assert_eq!(successors[0].new, written.id("successor"));
    assert!(written.ids("accepted").contains(&successors[0].old));
    let retiring = store.retiring().unwrap();
    assert_eq!(retiring.len(), 1);
    assert_eq!(retiring[0].id, written.id("retiring"));
    let invitations = store.invitations().unwrap();
    assert_eq!(invitations.len(), 1);
    assert_eq!(invitations[0].label, "the lab");
    for removed in written.ids("removed") {
        assert!(!store.is_accepted(&removed));
        assert!(!waiting.iter().any(|entry| entry.id == removed));
    }
    written.assert_unchanged(&[]);

    // What changes now changes the same files.
    let file = |section: &str, id: &super::identity::PeerId| {
        let peers = written.path().join("peers").join(section);
        std::fs::read_dir(peers).is_ok_and(|mut files| {
            files.any(|file| {
                let name = file.unwrap().file_name();
                name.to_string_lossy().contains(&id.hex())
            })
        })
    };
    store.accept(&waiting[0].id).unwrap();
    assert!(file("accepted", &waiting[0].id));
    assert!(!file("waiting", &waiting[0].id));
    let gone = written.ids("accepted")[0];
    assert!(file("accepted", &gone));
    store.remove(&gone).unwrap();
    assert!(!file("accepted", &gone));
}

/// The state folder itself is no store: opened there, every peer seems gone.
#[test]
fn the_peers_are_found_only_in_their_own_directory() {
    let written = Written::new(STATION);
    let beside = TrustStore::open(Folder::at(written.path()));
    assert!(beside.accepted().unwrap().is_empty());
    let own = open_peers(written.path(), &Policy::default()).unwrap();
    assert_eq!(own.accepted().unwrap(), written.ids("accepted"));
}
