//! The files the access providers keep, as a build before the family's revisions moved wrote
//! them: each still signs its people in, and a change to one record leaves the others' text as
//! it was.

use super::*;
use crate::{AccountPut, Attempt, Lookup, Verdict};

const PASSWORDS: &str = r#"[[accounts]]
id = "0f1e2d3c4b5a69788796a5b4c3d2e1f0"
name = "007"
password_hash = "$argon2id$v=19$m=64,t=1,p=1$AAECAwQFBgcICQoLDA0ODw$Jc5SM8weTTfpvKMb/vQXEOQERs0ctXWTJ5HF/TeAvTw"
display_name = "James"
email = "007@example.org"
groups = ["field", "chiefs"]
made_unix = 1766400000

[[accounts]]
id = "00112233445566778899aabbccddeeff"
name = "008"
password_hash = "$argon2id$v=19$m=64,t=1,p=1$AAECAwQFBgcICQoLDA0ODw$Jc5SM8weTTfpvKMb/vQXEOQERs0ctXWTJ5HF/TeAvTw"
made_unix = 1766400001
"#;

/// Each hash is of the key its name says.
const KEYS: &str = r#"[[keys]]
id = "0f1e2d3c4b5a69788796a5b4c3d2e1f0"
name = "relay"
hash = "sha256:da2bb191b8d942ca61ee85bdea2c061eb8c47fc3e90d423a83e8842afa299f2d"
groups = ["automation"]
made_unix = 1766400000

[[keys]]
id = "00112233445566778899aabbccddeeff"
name = "spare"
hash = "sha256:0000000000000000000000000000000000000000000000000000000000000000"
made_unix = 1766400001
expires_unix = 4102444800
"#;

const KEY: &str = "ck_golden-key-of-a-relay-000000000000000000";

const PEERS: &str = r#"{
  "peers": [
    {
      "id": "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
      "name": "site-a",
      "certificate": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
      "pins": [
        {
          "kind": "key",
          "value": "sha256:2222222222222222222222222222222222222222222222222222222222222222"
        }
      ],
      "email": "ops@example.org",
      "groups": [
        "sites"
      ],
      "made_unix": 1766400000
    },
    {
      "id": "00112233445566778899aabbccddeeff",
      "name": "site-b",
      "certificate": "sha256:3333333333333333333333333333333333333333333333333333333333333333",
      "made_unix": 1766400001
    }
  ]
}"#;

fn kept_in(path: &Path, format: &str) -> Value {
    object(vec![(
        "source",
        object(vec![(
            "file",
            object(vec![
                ("path", text(path.to_str().unwrap())),
                ("format", text(format)),
            ]),
        )]),
    )])
}

/// Disables `name` in the file `stored` of `provider`, and gives the file's text after it.
fn disable(provider: &str, config: &Value, name: &str, path: &Path) -> String {
    shared_plugins()
        .accounts(provider, Some(config))
        .unwrap()
        .put(AccountPut {
            name: name.to_owned(),
            disabled: Some(true),
            ..AccountPut::default()
        })
        .unwrap();
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_password_file_of_an_earlier_build_signs_its_people_in_and_is_written_back_alike() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("accounts.toml");
    std::fs::write(&path, PASSWORDS).unwrap();
    let config = kept_in(&path, "toml");
    let provider = "coqui_access_password";
    let Verdict::Valid(lookup) = shared_plugins()
        .authenticator(provider, Some(&config))
        .unwrap()
        .authenticate(Attempt {
            name: Some("007".to_owned()),
            secret: Some("correct horse".to_owned()),
            ..Attempt::default()
        })
        .unwrap()
    else {
        panic!("the stored password no longer signs its account in");
    };
    let person = shared_plugins()
        .directory(provider, Some(&config))
        .unwrap()
        .lookup(lookup)
        .unwrap()
        .unwrap();
    assert_eq!(person.id, "0f1e2d3c4b5a69788796a5b4c3d2e1f0");
    assert_eq!(person.name, "007");
    assert_eq!(person.display_name.as_deref(), Some("James"));
    assert_eq!(person.email.as_deref(), Some("007@example.org"));
    assert_eq!(person.groups, ["field", "chiefs"]);
    assert_eq!(
        disable(provider, &config, "008", &path),
        PASSWORDS.replace(
            "made_unix = 1766400001",
            "disabled = true\nmade_unix = 1766400001"
        )
    );
}

#[test]
fn a_key_file_of_an_earlier_build_takes_its_keys_and_is_written_back_alike() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("keys.toml");
    std::fs::write(&path, KEYS).unwrap();
    let config = kept_in(&path, "toml");
    let provider = "coqui_access_key";
    let verdict = shared_plugins()
        .authenticator(provider, Some(&config))
        .unwrap()
        .authenticate(Attempt {
            secret: Some(KEY.to_owned()),
            ..Attempt::default()
        })
        .unwrap();
    let Verdict::Valid(lookup) = verdict else {
        panic!("the stored key is no longer taken");
    };
    let person = shared_plugins()
        .directory(provider, Some(&config))
        .unwrap()
        .lookup(lookup)
        .unwrap()
        .unwrap();
    assert_eq!(person.id, "0f1e2d3c4b5a69788796a5b4c3d2e1f0");
    assert_eq!(person.groups, ["automation"]);
    assert_eq!(
        disable(provider, &config, "spare", &path),
        KEYS.replace(
            "made_unix = 1766400001",
            "disabled = true\nmade_unix = 1766400001"
        )
    );
}

#[test]
fn a_certificate_file_of_an_earlier_build_knows_its_peers_and_is_written_back_alike() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("peers.json");
    std::fs::write(&path, PEERS).unwrap();
    let config = kept_in(&path, "json");
    let provider = "coqui_access_mtls";
    let person = shared_plugins()
        .directory(provider, Some(&config))
        .unwrap()
        .lookup(Lookup {
            by: "certificate".to_owned(),
            value: format!("sha256:{}", "11".repeat(32)),
            ..Lookup::default()
        })
        .unwrap()
        .expect("the stored certificate no longer names its peer");
    assert_eq!(person.id, "0f1e2d3c4b5a69788796a5b4c3d2e1f0");
    assert_eq!(person.name, "site-a");
    assert_eq!(person.groups, ["sites"]);
    assert_eq!(
        disable(provider, &config, "site-b", &path),
        PEERS.replace(
            "\"made_unix\": 1766400001",
            "\"disabled\": true,\n      \"made_unix\": 1766400001"
        )
    );
}
