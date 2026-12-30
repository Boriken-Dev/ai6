//! A gateway's state folder written before its link keys were kept through a storage.

use cabuya::auth::Method;

use crate::link_key::open_link_key;
use crate::moneypenny::links::Links;
use crate::relay::RelayKey;

#[path = "../../ai6/tests/written_state/mod.rs"]
mod written_state;

use written_state::{GATEWAY, Written};

#[test]
fn a_gateway_keeps_the_keys_of_a_folder_written_before() {
    let written = Written::new(GATEWAY);
    let dir = written.path();
    for name in ["liaison/identity", "browser-link-identity"] {
        let key = open_link_key(&dir.join(name), Method::DEFAULT).unwrap();
        assert_eq!(key.peer_id(), written.id(name), "{name}");
    }
    let name = "moneypenny/agent-link-identity";
    let links = Links::open(&dir.join(name)).unwrap();
    assert_eq!(links.peer_id(), written.id(name).to_string());
    // A key of the other method is read as what it is, and not replaced.
    let name = "webcrypto-identity";
    let key = open_link_key(&dir.join(name), Method::WebCrypto).unwrap();
    assert_eq!(key.peer_id(), written.id(name));
    assert!(open_link_key(&dir.join(name), Method::Noise).is_err());

    let text = std::fs::read_to_string(dir.join("relay-key")).unwrap();
    assert_eq!(
        RelayKey::open_or_create(&dir.join("relay-key"))
            .unwrap()
            .fingerprint(),
        RelayKey::parse(&text).unwrap().fingerprint()
    );
    written.assert_unchanged(&[]);
}
