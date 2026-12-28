use ai6::directorates::registry::backend::AuditStore;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

use crate::controls::tests::{served, served_with};

#[tokio::test]
async fn a_stale_oo_preferences_write_cannot_replace_a_persons_choices() {
    let served = served().await;
    let client = Client::new();
    let url = format!("{}/v1/user/oo-preferences", served.base);
    let get = || client.get(&url).bearer_auth(&served.viewer);
    let put = |settings: Value| client.put(&url).bearer_auth(&served.viewer).json(&settings);
    let initial = get().send().await.unwrap();
    let tag = initial.headers()["etag"].clone();
    let saved = json!({"appearance": {"look": "office", "backdrop": false}});
    let first = put(saved.clone())
        .header("if-match", tag.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert_ne!(first.headers()["etag"], tag);
    let stale = put(json!({"appearance": {"look": "dossier"}}))
        .header("if-match", tag)
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::PRECONDITION_FAILED);
    assert_eq!(
        get().send().await.unwrap().json::<Value>().await.unwrap(),
        json!({"settings": saved})
    );
}

#[tokio::test]
async fn settings_another_version_stored_are_served_and_kept() {
    let served = served().await;
    let directory = served.registry.root().join("oo-preferences");
    let client = Client::new();
    let url = format!("{}/v1/user/oo-preferences", served.base);
    let put = |settings: Value| client.put(&url).bearer_auth(&served.viewer).json(&settings);
    let first = json!({"appearance": {"look": "office"}});
    assert_eq!(put(first).send().await.unwrap().status(), StatusCode::OK);
    let file = std::fs::read_dir(&directory).unwrap().next().unwrap();
    let file = file.unwrap().path();
    let newer = json!({"appearance": {"look": "dossier", "hologram": true}, "orbit": {"ring": 1}});
    std::fs::write(&file, newer.to_string()).unwrap();

    let read = client.get(&url).bearer_auth(&served.viewer);
    let read = read.send().await.unwrap();
    assert_eq!(read.status(), StatusCode::OK);
    let tag = read.headers()["etag"].clone();
    assert_eq!(
        read.json::<Value>().await.unwrap(),
        json!({"settings": {"appearance": {"look": "dossier"}}})
    );
    let saved = put(json!({"pages": {"audit": 30}})).header("if-match", tag);
    assert_eq!(saved.send().await.unwrap().status(), StatusCode::OK);
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        stored,
        json!({"pages": {"audit": 30}, "appearance": {"hologram": true}, "orbit": {"ring": 1}})
    );
    let added = put(json!({"orbit": {"ring": 2}})).send().await.unwrap();
    assert_eq!(added.status(), StatusCode::BAD_REQUEST);
    assert!(added.text().await.unwrap().contains("orbit"));
}

/// A person whose record cannot be read has the defaults, saves as anybody does, and loses nothing.
#[tokio::test]
async fn a_record_nobody_can_read_is_kept_when_its_person_saves() {
    let served = served().await;
    let directory = served.registry.root().join("oo-preferences");
    let client = Client::new();
    let url = format!("{}/v1/user/oo-preferences", served.base);
    let put = |settings: Value| client.put(&url).bearer_auth(&served.viewer).json(&settings);
    let first = json!({"appearance": {"look": "office"}});
    assert_eq!(put(first).send().await.unwrap().status(), StatusCode::OK);
    let file = std::fs::read_dir(&directory).unwrap().next().unwrap();
    let file = file.unwrap().path();
    let broken = r#"{"appearance":{"look":"dos"#;
    std::fs::write(&file, broken).unwrap();

    let read = client.get(&url).bearer_auth(&served.viewer);
    let read = read.send().await.unwrap();
    assert_eq!(read.status(), StatusCode::OK);
    let tag = read.headers()["etag"].clone();
    assert_eq!(read.json::<Value>().await.unwrap(), json!({"settings": {}}));
    let dusk = json!({"appearance": {"look": "dossier"}});
    for saved in [put(dusk.clone()).header("if-match", tag), put(dusk)] {
        assert_eq!(saved.send().await.unwrap().status(), StatusCode::OK);
        let stored = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&stored).unwrap(),
            json!({"appearance": {"look": "dossier"}, "unread_record": broken})
        );
    }
}

#[tokio::test]
async fn a_stored_theme_is_answered_as_a_look_and_a_mode_and_written_so_once() {
    let served = served().await;
    let directory = served.registry.root().join("oo-preferences");
    let client = Client::new();
    let url = format!("{}/v1/user/oo-preferences", served.base);
    let put = |settings: Value| client.put(&url).bearer_auth(&served.viewer).json(&settings);
    let first = put(json!({"pages": {"audit": 30}})).send().await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let file = std::fs::read_dir(&directory).unwrap().next().unwrap();
    let file = file.unwrap().path();
    std::fs::write(&file, r#"{"appearance":{"theme":"classic"}}"#).unwrap();

    let moved = json!({"appearance": {"look": "dossier", "mode": "light"}});
    let read = client.get(&url).bearer_auth(&served.viewer);
    let read = read.send().await.unwrap();
    let tag = read.headers()["etag"].clone();
    assert_eq!(
        read.json::<Value>().await.unwrap(),
        json!({"settings": moved})
    );
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(stored, moved);
    let dark = json!({"appearance": {"look": "dossier", "mode": "dark"}});
    let saved = put(dark).header("if-match", tag).send().await.unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    let refused = put(json!({"appearance": {"theme": "dusk"}}));
    let refused = refused.send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert!(refused.text().await.unwrap().contains("appearance.theme"));
}

#[tokio::test]
async fn oo_preferences_are_private_validated_and_audited() {
    let served = served_with(
        r#"
        [role.admin]
        actions = ["account.manage"]
        [[rule]]
        subject = "person:operator-007"
        scope = "config:accounts"
        role = "admin"
        "#,
    )
    .await;
    let client = Client::new();
    let url = format!("{}/v1/user/oo-preferences", served.base);
    let request = |method, token: &str| client.request(method, &url).bearer_auth(token);
    let get = |token: &str| request(Method::GET, token);
    let put = |token: &str, settings: Value| request(Method::PUT, token).json(&settings);

    assert_eq!(
        get(&served.viewer).send().await.unwrap().status(),
        StatusCode::OK,
        "the signed-in person's preferences route is served"
    );
    assert_eq!(
        client.get(&url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .put(&url)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let saved = json!({"appearance": {"look": "dossier"}, "chat": {"width": 420}});
    let response = put(&served.viewer, saved.clone()).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"settings": saved})
    );
    for invalid in [
        json!({"person_id": "operator-007"}),
        json!({"chat": {"width": 1}}),
        json!({"appearance": {"look": "unknown"}}),
        json!({"pages": {"audit": 0}}),
        json!({"assets": {"cdn": "all"}}),
    ] {
        assert_eq!(
            put(&served.viewer, invalid).send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    for method in [Method::GET, Method::PUT] {
        let response = request(method, &served.viewer)
            .query(&[("person_id", "operator-007")])
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    let mine = get(&served.viewer).send().await.unwrap();
    assert_eq!(mine.headers()["cache-control"], "no-store");
    assert_eq!(
        mine.json::<Value>().await.unwrap(),
        json!({"settings": saved})
    );
    assert_eq!(
        get(&served.operator)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"settings": null})
    );
    let as_admin = get(&served.operator).query(&[("person_id", "viewer-007")]);
    assert_eq!(
        as_admin
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"settings": saved})
    );
    let edited = json!({"pages": {"audit": 50}});
    assert_eq!(
        put(&served.operator, edited.clone())
            .query(&[("person_id", "viewer-007")])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        get(&served.viewer)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"settings": edited})
    );

    let audit: Vec<_> = served
        .registry
        .list_audit(20)
        .unwrap()
        .into_iter()
        .filter(|event| event.action == "oo_preferences.write_requested")
        .collect();
    assert_eq!(audit.len(), 2);
    assert!(audit.iter().all(|event| event.target == "viewer-007"));
    assert!(audit.iter().any(|event| event.actor == "viewer-007"));
    assert!(audit.iter().any(|event| event.actor == "operator-007"));
}
