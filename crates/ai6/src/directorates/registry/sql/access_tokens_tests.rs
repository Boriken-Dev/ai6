//! The access tokens' move and table: a token is accepted, or not, exactly as it was before.

use std::io;

use super::moves_tests::{
    columns, has_table, insert, int, make_earlier, make_version_4, make_version_5, raw,
    statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::AccessTokenRecord;
use crate::bounds::Limit;
use crate::directorates::m::identity::{RunId, SignInFactor};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::store::{sign_in_stands, unix_time};

fn id(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

fn digest(n: u32) -> String {
    format!("{n:064x}")
}

fn token(n: u32, person: &str, times: (f64, f64, Option<f64>)) -> AccessTokenRecord {
    AccessTokenRecord::try_new(id(n), digest(n), person, times.0, times.1, times.2).unwrap()
}

fn factor(provider: Option<&str>) -> SignInFactor {
    SignInFactor::try_new("oidc", provider.map(str::to_owned), Some("ada".to_owned())).unwrap()
}

/// Tokens of every kind, state and age: bearers alone and of a sign-in, sessions, each waiting,
/// good, lapsed and revoked, with sign-ins that stand, ended, are somebody else's or are not there.
fn tokens(now: f64) -> Vec<AccessTokenRecord> {
    let ages = [
        (now - 1_000.123_456_7, now + 5_000.765_432_1, None),
        (now - 2_000.0, now - 0.000_000_3, None),
        (now + 3_000.0, now + 9_000.0, None),
        (now - 1_000.0, now + 9_000.0, Some(now - 10.000_000_4)),
        (now - 1_000.0, 1.0e12, None),
    ];
    let mut made = Vec::new();
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    for person in ["ada", "bob"] {
        for times in ages {
            made.push(token(next(), person, times));
            made.push(
                token(next(), person, times)
                    .into_builder()
                    .station_run(RunId::try_new("run-1").unwrap())
                    .unwrap()
                    .build(),
            );
            let cookie = token(next(), person, times)
                .into_builder()
                .factors(vec![factor(None), factor(Some("site"))])
                .build()
                .into_session_cookie();
            for (other, times) in [("ada", ages[0]), ("bob", ages[0]), (person, ages[3])] {
                let bearer = token(next(), other, times);
                made.push(bearer.in_sign_in(cookie.token_id()).unwrap());
            }
            made.push(cookie);
        }
    }
    let orphan = token(next(), "ada", ages[0]);
    made.push(orphan.in_sign_in(id(9_999)).unwrap());
    // One whose sign-in is a bearer and no session.
    let odd = token(next(), "ada", ages[0]);
    made.push(odd.in_sign_in(made[0].token_id()).unwrap());
    made
}

fn insert_token(database: &coqui_db::Database, record: &str, id: &str, digest: &str) {
    insert(
        database,
        "INSERT INTO ai6_access_tokens (token_id, digest, record, revision) \
         VALUES ($1, $2, $3, 1)",
        &[id.into(), digest.into(), record.into()],
    );
}

fn insert_all(location: &str, tokens: &[AccessTokenRecord]) {
    let database = raw(location);
    for token in tokens {
        let record = serde_json::to_string(token).unwrap();
        insert_token(&database, &record, token.token_id(), token.digest());
    }
}

/// What the builds before answered of `asked`, worked out from the tokens themselves: whether it is
/// accepted as a bearer, as a session, and as a login by its id.
fn accepted(tokens: &[AccessTokenRecord], asked: &AccessTokenRecord, now: f64) -> [bool; 3] {
    let cookie = asked
        .sign_in()
        .and_then(|sign_in| tokens.iter().find(|token| token.token_id() == sign_in));
    let active = asked.active_at(now);
    let stands = sign_in_stands(asked, cookie);
    [
        !asked.is_session_cookie() && active && stands,
        asked.is_session_cookie() && active,
        active && stands,
    ]
}

fn assert_accepted_as_before(registry: &SqlRegistry, tokens: &[AccessTokenRecord], now: f64) {
    let mut counted = [0; 3];
    for token in tokens {
        let digest = token.digest();
        let found = [
            registry.find_access_token(digest).unwrap(),
            registry.find_session_cookie(digest).unwrap(),
            registry.login_by_id(token.token_id()).unwrap(),
        ];
        let wanted = accepted(tokens, token, now);
        for (index, (found, wanted)) in found.into_iter().zip(wanted).enumerate() {
            counted[index] += usize::from(wanted);
            // The end of one that says "never" is the last second of the years kept.
            let found = found.map(|found| {
                let expires_at = token.expires_at().min(253_402_300_799.0);
                assert_eq!(found.expires_at().to_bits(), expires_at.to_bits());
                found.retimed(token.expires_at(), None).unwrap()
            });
            assert_eq!(found.as_ref(), wanted.then_some(token), "{token:?} {index}");
        }
    }
    assert!(counted.iter().all(|count| *count > 3), "{counted:?}");
}

#[test]
fn a_token_is_accepted_after_the_move_as_it_was_before_and_after_the_way_back() {
    on_each_database(|location| {
        make_version_4(location);
        let now = unix_time().unwrap();
        let tokens = tokens(now);
        insert_all(location, &tokens);
        let registry = SqlRegistry::open(location).unwrap();
        assert!(!has_table(&raw(location), "ai6_access_tokens"));
        assert_accepted_as_before(&registry, &tokens, now);
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        for token in &tokens {
            let held = text(
                location,
                &format!(
                    "SELECT record FROM ai6_access_tokens WHERE digest = '{}'",
                    token.digest()
                ),
            );
            assert_eq!(held, serde_json::to_string(token).unwrap());
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_accepted_as_before(&again, &tokens, now);
    });
}

/// The build before refuses a step that names a passkey, and answers an error for the whole token.
#[test]
fn the_way_back_leaves_no_token_that_names_a_passkey() {
    on_each_database(|location| no_passkey_is_named_after_the_way_back(location, make_version_4));
    on_each_database(|location| no_passkey_is_named_after_the_way_back(location, make_version_5));
}

fn no_passkey_is_named_after_the_way_back(location: &str, make: fn(&str)) {
    make(location);
    let registry = SqlRegistry::open(location).unwrap();
    let now = unix_time().unwrap();
    let passkey = SignInFactor::try_new("passkey", None, Some("ada".into())).unwrap();
    let named = passkey.clone().with_credential("the-key").unwrap();
    let password = SignInFactor::try_new("password", None, Some("ada".into())).unwrap();
    let token = |number: usize, steps: Vec<SignInFactor>| {
        AccessTokenRecord::try_builder(
            format!("00000000-0000-4000-8000-0000000000{number:02}"),
            format!("{number:064x}"),
            "ada",
            now,
            now + 3600.0,
            None,
        )
        .unwrap()
        .factors(steps)
        .build()
    };
    let made = [
        token(1, vec![password.clone(), named.clone()]),
        token(2, vec![password.clone()]),
        token(3, Vec::new()),
    ];
    for token in &made {
        registry.store_access_token(token).unwrap();
    }
    drop(registry);
    SqlOptions::default().move_back(location).unwrap();
    if has_table(&raw(location), "ai6_access_tokens") {
        let held = text(
            location,
            &format!(
                "SELECT record FROM ai6_access_tokens WHERE token_id = '{}'",
                made[0].token_id()
            ),
        );
        assert!(!held.contains("credential"), "{held}");
    }
    // The rows as they are, whichever table holds them: the passkey is named nowhere.
    let registry = SqlRegistry::open(location).unwrap();
    let steps = |token: &AccessTokenRecord| {
        let found = registry.find_access_token(token.digest()).unwrap();
        found.expect("still signed in").factors().to_vec()
    };
    assert_eq!(steps(&made[0]), [password.clone(), passkey]);
    assert_eq!(steps(&made[1]), [password]);
    assert_eq!(steps(&made[2]), []);
}

#[test]
fn a_token_revoked_after_the_move_stays_revoked_on_the_way_back() {
    on_each_database(|location| {
        make_version_4(location);
        let now = unix_time().unwrap();
        let tokens = tokens(now);
        insert_all(location, &tokens);
        let registry = SqlRegistry::open(location).unwrap();
        // Everything of ada's but one session and what belongs to it.
        let kept = tokens
            .iter()
            .find(|token| token.is_session_cookie() && token.active_at(now))
            .unwrap();
        let keep = [kept.token_id().to_owned()];
        let spared = |token: &AccessTokenRecord| {
            token.token_id() == keep[0] || token.sign_in() == Some(keep[0].as_str())
        };
        let wanted: Vec<&AccessTokenRecord> = tokens
            .iter()
            .filter(|token| {
                token.person_id() == "ada" && token.revoked_at().is_none() && !spared(token)
            })
            .collect();
        assert!(wanted.len() > 5);
        assert_eq!(
            registry.revoke_person_logins("ada", &keep).unwrap(),
            wanted.len()
        );
        assert_eq!(registry.revoke_person_logins("ada", &keep).unwrap(), 0);
        for token in &tokens {
            let found = registry.login_by_id(token.token_id()).unwrap();
            let gone = wanted
                .iter()
                .any(|gone| gone.token_id() == token.token_id());
            assert!(found.is_none() || !gone, "{token:?}");
        }
        assert!(registry.login_by_id(kept.token_id()).unwrap().is_some());
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        for token in &tokens {
            let held = text(
                location,
                &format!(
                    "SELECT record FROM ai6_access_tokens WHERE token_id = '{}'",
                    token.token_id()
                ),
            );
            let held: AccessTokenRecord = serde_json::from_str(&held).unwrap();
            let gone = wanted
                .iter()
                .any(|gone| gone.token_id() == token.token_id());
            if gone {
                assert!(held.revoked_at().is_some_and(|at| at >= now), "{token:?}");
            } else {
                assert_eq!(held, *token);
            }
        }
    });
}

#[test]
fn a_token_that_does_not_read_stops_the_start_by_name_and_no_digest_is_said() {
    on_each_database(|location| {
        make_earlier(location);
        let whole = serde_json::to_string(&token(1, "ada", (1.0, 2.0, None))).unwrap();
        for planted in [
            whole.replace("\"person_id\":\"ada\"", "\"person_id\":[\"hunter2\"]"),
            // An end before its start, which no token may have.
            whole.replace("\"expires_at\":2.0", "\"expires_at\":0.5"),
            whole.replace(&digest(1), &digest(2)),
        ] {
            insert_token(&raw(location), &planted, &id(1), &digest(1));
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(
                said.contains(&id(1)) && said.contains("ai6_access_tokens"),
                "{said}"
            );
            for secret in ["hunter2", &digest(1), &digest(2)] {
                assert!(!said.contains(secret), "{said}");
            }
            insert(&raw(location), "DELETE FROM ai6_access_tokens", &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn a_token_has_a_column_for_each_field_and_one_digest_names_one_token() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(
            columns(&raw(location), "ai6_rec_access_tokens"),
            [
                "browser_keys",
                "digest",
                "expires_at",
                "expires_at_nsec",
                "factors",
                "issued_at",
                "issued_at_nsec",
                "person_id",
                "revoked_at",
                "revoked_at_nsec",
                "session_cookie",
                "sign_in",
                "station_run",
                "token_id"
            ]
        );
        let now = unix_time().unwrap();
        let times = (now - 1.0, now + 100.0, None);
        registry
            .store_access_token(&token(1, "ada", times))
            .unwrap();
        let mut other = serde_json::to_value(token(2, "bob", times)).unwrap();
        other["digest"] = digest(1).into();
        for taken in [
            serde_json::from_value(other).unwrap(),
            token(1, "ada", times),
        ] {
            let refused = registry.store_access_token(&taken).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
        }
        assert_eq!(
            int(&raw(location), "SELECT count(*) FROM ai6_rec_access_tokens"),
            1
        );
        let sent = statements_of(&registry, || {
            registry.find_session_cookie(&digest(1)).unwrap();
        });
        assert_eq!(sent, 1);
    });
}

#[test]
fn a_token_past_the_bound_in_force_is_no_token() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let now = unix_time().unwrap();
        let one = token(1, "ada", (now - 1.0, now + 100.0, None));
        registry.store_access_token(&one).unwrap();
        let mut limits = RegistryLimits::default();
        limits.tokens.record_bytes = Limit::at(20);
        let options = SqlOptions::default().into_builder().limits(limits).build();
        let bounded = options.open_sql_registry(location).unwrap();
        assert!(bounded.find_access_token(&digest(1)).unwrap().is_none());
        assert!(!bounded.revoke_access_token(&id(1)).unwrap());
        assert!(registry.find_access_token(&digest(1)).unwrap().is_some());
    });
}
