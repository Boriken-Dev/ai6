//! Where a secret provider asks, by its schema and without one.

use std::path::Path;

use guatiao::{Map, TryAsRef, Value};
use serde_json::json;

use super::{AskedAt, asked_at, is_this_machine};

fn value(document: &serde_json::Value) -> Value {
    guatiao_serde::from_serde(document).unwrap()
}

fn asked(settings: &serde_json::Value, schemas: &[&Value]) -> AskedAt {
    let settings = value(settings);
    let settings: &Map = TryAsRef::try_as_ref(&settings).unwrap();
    asked_at("vault", false, settings, schemas)
}

fn keys(held: &Map) -> Vec<String> {
    let mut keys: Vec<String> = held.iter().map(|entry| entry.key().to_owned()).collect();
    keys.sort();
    keys
}

/// No setting here is called what it is for.
fn schema() -> Value {
    value(&json!({"type": "object", "properties": {
        "one": {"type": "string", "x-guacara-use": "machine_address"},
        "two": {"type": "string", "x-guacara-use": "machine_id"},
        "three": {"type": ["string", "null"], "x-guacara-use": "machine_identity"},
        "four": {"type": "boolean", "x-destination": true},
        "five": {"type": "string", "default": "usual"},
        "six": {"type": "string", "x-sensitive": true},
        "seven": {"type": "string", "enum": ["a", "b"]},
        "eight": {"type": "integer"},
        "nine": {"type": "boolean"},
        "ten": {"type": "string", "x-secret-name": true},
        "eleven": {"type": "string", "format": "folder-path"},
    }}))
}

#[test]
fn a_setting_says_where_a_provider_asks_by_its_schema_and_not_by_its_name() {
    let schema = schema();
    let every = json!({
        "one": "vaults.example:7", "two": "sha256:00", "three": "id", "four": true, "six": "x", "seven": "a",
        "eight": 3, "nine": true, "ten": "NAME", "eleven": "vault", "twelve": "anything", "password": "x",
    });
    let asked = asked(&every, &[&schema]);
    assert_eq!(
        keys(&asked.says),
        ["eleven", "five", "four", "one", "provider", "three", "two"]
    );
    let five = asked.says.get("five").and_then(TryAsRef::<str>::try_as_ref);
    assert_eq!(five, Some("usual"), "by its default");
    assert_eq!(keys(&asked.may_say), ["twelve"]);
    assert_eq!(asked.paths, ["id", "vault"]);
    assert!(!asked.this_machine);
}

#[test]
fn without_a_schema_every_setting_may_say_it() {
    let asked = asked(
        &json!({"address": "vaults.example:7", "tries": 3, "folder": "/x", "password": "/y"}),
        &[],
    );
    assert_eq!(keys(&asked.says), ["provider"]);
    assert_eq!(keys(&asked.may_say), ["address", "folder", "tries"]);
    assert_eq!(asked.paths, ["/x"]);
    assert!(!format!("{asked:?}").contains("vaults.example"));
}

#[test]
fn a_door_and_a_loopback_address_are_this_machine_however_they_are_written() {
    for here in [
        "unix:/run/v.sock",
        "pipe:vaults",
        "PIPE://vaults",
        "pipe:///run/v.sock",
        "127.0.0.1:7",
        "tcp://127.8.9.1:7",
        "ws://localhost:7/x",
        "LocalHost.:7",
        "wss://vaults.localhost",
        "[::1]:7",
        "::1",
        "tcp://[::ffff:127.0.0.1]:7",
        "0.0.0.0:7",
        "127.1:7",
        "tcp://0x7f000001:7",
        "2130706433:7",
        "0177.0.0.1:7",
        "wss://someone@127.0.0.1:7",
    ] {
        assert!(is_this_machine(here), "{here}");
    }
    for there in [
        "vaults.example:7",
        "tcp://10.0.0.1:7",
        "wss://localhost.example/x",
        "tcp://127.0.0.1.example:7",
        "[2001:db8::1]:7",
        "10.1:7",
        "serial://COM3",
        "",
    ] {
        assert!(!is_this_machine(there), "{there}");
    }
}

#[test]
fn an_address_of_this_machine_is_found_with_a_schema_and_without_one() {
    let schema = schema();
    for schemas in [&[][..], &[&schema][..]] {
        for (here, address) in [
            (true, "127.0.0.1:7"),
            (true, "unix:/run/v.sock"),
            (false, "vaults.example:7"),
        ] {
            let asked = asked(&json!({"one": address}), schemas);
            assert_eq!(asked.this_machine, here, "{address}");
            assert!(asked.paths.is_empty(), "{address}: {:?}", asked.paths);
        }
    }
    assert!(asked_at("vault", true, &Map::new(), &[]).this_machine);
}

#[test]
fn a_path_leaves_the_folder_it_is_not_in() {
    let own = Path::new("/var/secrets");
    for (leaves, path) in [
        (false, "/var/secrets"),
        (false, "/var/secrets/vaults/id"),
        (true, "/var/secrets/../id"),
        (true, "/var/secrets-of-others"),
        (true, "/keys/id"),
        (true, "~/id"),
        (true, "./id"),
    ] {
        let asked = asked(&json!({"identity": path}), &[]);
        assert_eq!(asked.leaves(Some(own)), leaves, "{path}");
        assert!(asked.leaves(None), "{path}");
    }
    assert!(!asked(&json!({"service": "vaults"}), &[]).leaves(None));
}
