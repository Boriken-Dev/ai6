//! The accounts' move with their claims, their tables, the clock they are judged by, and that a
//! thousand random steps answer as the Registry of files does.

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use coqui_db::Value;

use super::db::SCHEMA_VERSION;
use super::moves_tests::{
    columns, forget, has_table, insert, int, killed_at, make_earlier, make_version_4,
    make_version_5, make_version_6, opened_together, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::q::{Account, AccountKind, AccountPool, PoolStrategy};
use crate::directorates::registry::accounts::{
    AccountClaimRequest, AccountProfile, AccountRef, AccountState, AccountStore, AccountUse,
    LoginRequestAction, QuotaWindow,
};
use crate::directorates::registry::store::FileRegistry;

const TTL: Duration = Duration::from_secs(60);

/// This process's clock, which is the database's to within a second or so.
fn clock() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn insert_account(location: &str, pool: &str, account: &str, record: &str) {
    insert(
        &raw(location),
        "INSERT INTO ai6_accounts (pool, account, record, revision) VALUES ($1, $2, $3, 1)",
        &[pool.into(), account.into(), record.into()],
    );
}

fn insert_state(location: &str, state: &AccountState) {
    let record = serde_json::to_string(state).unwrap();
    let account = &state.account;
    insert_account(location, &account.pool, &account.account, &record);
}

/// An account with every field one can hold, its claims lapsing around `now`, and one with none it
/// can do without.
fn accounts(now: f64) -> [AccountState; 2] {
    let past = 1_766_000_000.123_456_7;
    let profile = serde_json::json!({
        "handler": "claude", "kind": "anthropic-api-key", "provider": "anthropic_accounts",
        "settings": {"base_url": "https://proxy.example", "retries": 3, "ratio": 0.5},
        "notices": ["it bills by the token"], "operations": ["G", "H"], "priority": -2,
        "max_concurrent": 3, "labels": {"plan": "max"}, "sealed_login": true
    });
    let full = serde_json::json!({
        "account": {"pool": "team", "account": "a.1_x-y"},
        "profiles": {"s-1": profile, "s-2": {"handler": "claude", "kind": "harness-login",
            "operations": [], "priority": 0, "max_concurrent": null}},
        "active": [
            {"station": "s-1", "mission": "m-live", "since": past, "expires": now + 3_000.5,
             "operation": "G"},
            {"station": "s-1", "mission": "m-lapsed", "since": past, "expires": now - 1.0},
            {"station": "s-2", "mission": "assistant--0a1b", "since": past,
             "expires": now + 2_000.25}],
        "windows": [
            {"name": "five_hour", "used_permille": 640, "resets_at": now + 600.123_456_7,
             "status": "allowed_warning", "models": ["opus"], "observed_at": past},
            {"name": "weekly", "used_permille": null, "resets_at": null, "observed_at": past}],
        "limited_until": now + 7_200.000_000_2, "sign_in_needed": "401 \"é\"",
        "last_used": past, "daily_tokens": {"2026-12-24": 12, "2026-12-25": u64::MAX},
        "login": {"stations": ["s-1", "s-2"], "revision": 7, "expires_at": 1e12,
            "renewed_at": past, "checked_at": past, "lease": {"station": "s-2",
            "until": now + 30.000_000_2}, "failures": 2, "next_try": now + 90.0, "warned_at": past,
            "needs_person": "its refresh token ended", "last_result": "failed: 500",
            "last_attempt_at": past, "requests": [
                {"action": "add_station", "station": "s-3", "by": "ada", "at": past},
                {"action": "sign_out_and_forget", "by": "bob", "at": 2.5}]},
        "usage_request": {"by": "ada", "at": past, "done_at": past + 1.0, "result": "read",
            "truncated": 4}
    });
    let bare = serde_json::json!({
        "account": {"pool": "route-0123", "account": "login"}, "limited_until": null,
        "last_used": null
    });
    [full, bare].map(|value| serde_json::from_value(value).unwrap())
}

fn sorted(mut state: AccountState) -> AccountState {
    state
        .active
        .sort_by(|left, right| left.mission.cmp(&right.mission));
    state
}

/// `state` as a move after `now` leaves it, with the starts `found` gives its claims: those that
/// had not lapsed, begun at the move. The end of a login past the years kept is the last second
/// of them.
fn moved(state: &AccountState, found: &AccountState, now: f64) -> AccountState {
    let (mut state, begun) = (sorted(state.clone()), sorted(found.clone()).active);
    state.active.retain(|claim| claim.expires >= now);
    assert_eq!(state.active.len(), begun.len());
    for (claim, found) in state.active.iter_mut().zip(&begun) {
        assert!(found.since >= now - 60.0, "{found:?}");
        assert!((claim.expires - found.expires).abs() < 1e-5, "{found:?}");
        (claim.since, claim.expires) = (found.since, found.expires);
    }
    if let Some(login) = &mut state.login {
        login.expires_at = Some(253_402_300_799.0);
    }
    state
}

/// Moves accounts of the database `make` leaves at `location` there, back and there again.
fn there_and_back(location: &str, make: fn(&str)) {
    make(location);
    let version = || int(&raw(location), "SELECT max(version) FROM ai6_schema");
    let from = version();
    let now = clock();
    let [full, bare] = accounts(now);
    insert_state(location, &full);
    insert_state(location, &bare);
    let registry = SqlRegistry::open(location).unwrap();
    let found = registry.accounts().unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0], bare);
    let expected = moved(&full, &found[1], now);
    assert_eq!(sorted(found[1].clone()), expected);
    assert!(!has_table(&raw(location), "ai6_accounts"));

    // What is done since goes back with it: a Run that ended, one that came, a limit.
    assert!(registry.release_account("s-2", "assistant--0a1b").unwrap());
    let pool = AccountPool::new("route-0123", "acp")
        .account(Account::new("login", AccountKind::HarnessLogin));
    let request = AccountClaimRequest::new(&pool, "s-3", "m-new", TTL);
    assert!(registry.claim_account(&request, 0.0).unwrap().is_some());
    registry
        .limit_account(&full.account, now + 9_000.0)
        .unwrap();
    let after = registry.accounts().unwrap();
    drop(registry);
    SqlOptions::default().move_back(location).unwrap();
    assert_eq!(version(), from);
    for state in &after {
        let asked = format!(
            "SELECT record FROM ai6_accounts WHERE pool = '{}'",
            state.account.pool
        );
        let kept: AccountState = serde_json::from_str(&text(location, &asked)).unwrap();
        assert_eq!(&kept, state);
    }
    for table in ["ai6_rec_accounts", "seats", "seat_accounts"] {
        let left = int(&raw(location), &format!("SELECT count(*) FROM {table}"));
        assert_eq!(left, 0, "{table}");
    }
    let again = SqlRegistry::open(location).unwrap().accounts().unwrap();
    for (state, again) in after.iter().zip(again) {
        assert_eq!(sorted(again.clone()), moved(state, &again, now));
    }
}

#[test]
fn accounts_kept_as_text_move_from_schema_6_with_their_live_claims_and_back() {
    on_each_database(|location| there_and_back(location, make_version_6));
}

#[test]
fn accounts_kept_as_text_move_from_schema_5_with_their_live_claims_and_back() {
    on_each_database(|location| there_and_back(location, make_version_5));
}

#[test]
fn accounts_kept_as_text_move_from_schema_4_with_their_live_claims_and_back() {
    on_each_database(|location| there_and_back(location, make_version_4));
}

#[test]
fn accounts_kept_as_text_move_from_schema_2_with_their_live_claims_and_back() {
    on_each_database(|location| there_and_back(location, make_earlier));
}

#[test]
fn a_run_two_stations_claimed_for_moves_with_the_claim_that_lapses_last() {
    on_each_database(|location| {
        make_version_6(location);
        let now = clock();
        let account = |name: &str, claims: serde_json::Value| {
            let state = serde_json::json!({
                "account": {"pool": "team", "account": name}, "active": claims,
                "limited_until": null, "last_used": null
            });
            insert_account(location, "team", name, &state.to_string());
        };
        let claim = |station: &str, mission: &str, left: f64| {
            serde_json::json!({"station": station, "mission": mission, "since": now,
                "expires": now + left})
        };
        account(
            "a",
            serde_json::json!([claim("s-1", "m", 500.0), claim("s-2", "n", 500.0)]),
        );
        account(
            "b",
            serde_json::json!([claim("s-2", "m", 900.0), claim("s-1", "n", 100.0)]),
        );
        let found = SqlRegistry::open(location).unwrap().accounts().unwrap();
        let on = |state: &AccountState| {
            let claims = state.active.iter();
            claims
                .map(|claim| (claim.mission.clone(), claim.station.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(on(&found[0]), [("n".to_owned(), "s-2".to_owned())]);
        assert_eq!(on(&found[1]), [("m".to_owned(), "s-2".to_owned())]);
    });
}

#[test]
fn an_account_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_version_6(location);
        let good = serde_json::to_string(&accounts(clock())[0]).unwrap();
        for (from, to) in [
            ("\"revision\":7", "\"revision\":\"hunter2\""),
            ("\"account\":\"a.1_x-y\"", "\"account\":\"hunter2\""),
            ("\"mission\":\"m-live\"", "\"mission\":\"\""),
        ] {
            let planted = good.replacen(from, to, 1);
            assert_ne!(planted, good);
            insert_account(location, "team", "a.1_x-y", &planted);
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            for part in ["\"team\"", "\"a.1_x-y\"", "ai6_accounts"] {
                assert!(said.contains(part), "{part}: {said}");
            }
            assert!(!said.contains("hunter2"), "{said}");
            let database = raw(location);
            assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 6);
            assert_eq!(int(&database, "SELECT count(*) FROM ai6_accounts"), 1);
            insert(&database, "DELETE FROM ai6_accounts", &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn a_move_from_schema_6_that_is_killed_changes_nothing_and_processes_together_move_once() {
    on_each_database(|location| {
        make_version_6(location);
        let now = clock();
        for n in 0..40 {
            let state = serde_json::json!({
                "account": {"pool": "team", "account": format!("a{n:02}")},
                "active": [{"station": "s", "mission": format!("m{n}"), "since": now,
                    "expires": now + 3_000.0}], "limited_until": null, "last_used": null
            });
            insert_account(location, "team", &format!("a{n:02}"), &state.to_string());
        }
        killed_at(location, 30);
        let database = raw(location);
        assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 6);
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_accounts"), 40);
        for table in ["ai6_rec_accounts", "seats", "seat_accounts"] {
            let left = int(&database, &format!("SELECT count(*) FROM {table}"));
            assert_eq!(left, 0, "{table}");
        }
        assert!(has_table(&database, "ai6_kept_briefs"));
        opened_together(location);
        let found = SqlRegistry::open(location).unwrap().accounts().unwrap();
        assert_eq!(found.len(), 40);
        assert!(found.iter().all(|state| state.active.len() == 1));
        let version = int(&database, "SELECT max(version) FROM ai6_schema");
        assert_eq!(version, SCHEMA_VERSION);
        assert!(!has_table(&database, "ai6_kept_briefs"), "it went");
    });
}

#[test]
fn an_account_has_a_column_for_each_field_and_its_claims_are_seats() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let held = columns(&raw(location), "ai6_rec_accounts");
        for column in [
            "pool",
            "account",
            "limited_until",
            "sign_in_needed",
            "last_used",
            "login_revision",
            "login_lease_station",
            "login_lease_until",
            "login_next_try",
            "usage_request_at",
        ] {
            assert!(held.iter().any(|name| name == column), "{column}: {held:?}");
        }
        for none in ["record", "active"] {
            assert!(!held.iter().any(|name| name == none), "{none}");
        }
        assert!(has_table(&raw(location), "seats"));
    });
}

fn pool(accounts: &[(&str, Option<usize>)]) -> AccountPool {
    accounts
        .iter()
        .fold(AccountPool::new("team", "claude"), |pool, (name, most)| {
            let account = Account::new(*name, AccountKind::ClaudeOauthToken);
            pool.account(match most {
                Some(most) => account.max_concurrent(*most),
                None => account,
            })
        })
}

fn run(mission: impl Into<String>, account: Option<AccountRef>) -> AccountUse {
    AccountUse {
        mission: mission.into(),
        account,
        operation: None,
    }
}

#[test]
fn a_stations_own_clock_decides_nothing() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let account = AccountRef::new("team", "a");
        let pool = pool(&[("a", Some(1))]);
        let ask = |mission: &str, now: f64| {
            let request = AccountClaimRequest::new(&pool, "s", mission, TTL);
            registry.claim_account(&request, now).unwrap()
        };
        let clock = clock();
        registry.limit_account(&account, clock + 600.0).unwrap();
        assert_eq!(ask("m1", clock + 1e6), None, "still limited");
        assert!(registry.clear_account_limit(&account).unwrap());
        assert!(ask("m1", clock - 1e6).is_some());
        assert_eq!(ask("m2", clock + 1e6), None, "the claim has not lapsed");
        // A Station an hour ahead or behind renews to the same end.
        for skew in [3_600.0, -3_600.0] {
            let held = &mut || vec![run("m1", Some(account.clone()))];
            registry
                .renew_account_claims("s", held, TTL, clock + skew)
                .unwrap();
            let book = registry.account_book(clock + skew).unwrap();
            assert!((book.now - clock).abs() < 60.0, "the database's clock");
            let claim = &book.accounts[0].active[0];
            assert!((claim.expires - book.now - 60.0).abs() < 5.0, "{claim:?}");
        }
    });
}

/// A Station asks before each Run, and one far from its database waits for each question.
#[test]
fn the_account_book_is_two_questions() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let empty = registry.account_book(0.0).unwrap();
        assert_eq!(empty.accounts, []);
        assert!((empty.now - clock()).abs() < 60.0, "the database's clock");

        let pool = pool(&[("a", Some(3)), ("b", None), ("idle", None)]);
        for (account, mission, operation) in [
            ("a", "m2", Some("G")),
            ("a", "m1", None),
            ("b", "m3", None),
            ("a", "slept", None),
        ] {
            let request = AccountClaimRequest::new(&pool, "s", mission, TTL)
                .operation(operation.map(str::to_owned))
                .only(account);
            assert!(registry.claim_account(&request, 0.0).unwrap().is_some());
        }
        registry
            .limit_account(&AccountRef::new("team", "idle"), clock() + 600.0)
            .unwrap();
        registry.age_claims(&["slept"], TTL * 2);

        let mut book = None;
        let sent = statements_of(&registry, || {
            book = Some(registry.account_book(0.0).unwrap());
        });
        assert_eq!(sent, 2);
        let book = book.unwrap();
        let names: Vec<&str> = book
            .accounts
            .iter()
            .map(|state| state.account.account.as_str())
            .collect();
        assert_eq!(names, ["a", "b", "idle"]);
        assert!(book.accounts[2].is_limited(book.now));
        let on_a: Vec<&str> = book.accounts[0]
            .active
            .iter()
            .map(|claim| claim.mission.as_str())
            .collect();
        assert_eq!(on_a, ["m2", "m1"], "one that lapsed is not on it");
        assert_eq!(book.accounts[0].active[0].operation.as_deref(), Some("G"));
    });
}

#[test]
fn a_claim_waits_for_no_other_write_of_the_registry() {
    on_each_database(|location| {
        // SQLite admits one writer whatever it writes.
        if location.starts_with("sqlite") {
            return;
        }
        let registry = SqlRegistry::open(location).unwrap();
        let pool = pool(&[("a", None)]);
        raw(location)
            .write(|tx| {
                tx.execute(
                    "UPDATE ai6_clock SET revision = revision + 1 WHERE name = 'registry'",
                    &[],
                )?;
                let request = AccountClaimRequest::new(&pool, "s", "m1", TTL);
                assert!(registry.claim_account(&request, 0.0).unwrap().is_some());
                assert!(registry.release_account("s", "m1").unwrap());
                registry
                    .limit_account(&AccountRef::new("team", "a"), clock())
                    .unwrap();
                Ok::<_, coqui_db::Error>(())
            })
            .unwrap();
    });
}

#[test]
fn a_claim_a_renewal_and_the_board_send_the_statements_they_need() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let names: Vec<String> = (0..20).map(|n| format!("a{n:02}")).collect();
        let accounts: Vec<(&str, Option<usize>)> =
            names.iter().map(|name| (name.as_str(), Some(2))).collect();
        let pool = pool(&accounts);
        for n in 0..30 {
            let request = AccountClaimRequest::new(&pool, "s", format!("m{n}"), TTL);
            assert!(registry.claim_account(&request, 0.0).unwrap().is_some());
        }
        let uses: Vec<AccountUse> = (0..30).map(|n| run(format!("m{n}"), None)).collect();
        // However many accounts and Runs there are.
        let request = AccountClaimRequest::new(&pool, "s", "one-more", TTL);
        let claimed = statements_of(&registry, || {
            registry.claim_account(&request, 0.0).unwrap().unwrap();
        });
        let renewed = statements_of(&registry, || {
            registry
                .renew_account_claims("s", &mut || uses.clone(), TTL, 0.0)
                .unwrap();
        });
        let read = statements_of(&registry, || {
            assert_eq!(registry.accounts().unwrap().len(), 20);
        });
        assert!(
            claimed <= 18 && renewed <= 9 && read <= 4,
            "{claimed} statements for a claim, {renewed} for a renewal, {read} for the board"
        );
        eprintln!("{claimed} for a claim, {renewed} for a renewal, {read} for the board");
    });
}

/// A small generator, so that a failure is repeated by its seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % 1_000_003).unwrap() % sides
    }
}

/// Who is on each account, and its record without the times each backend takes from its own clock.
fn board(registry: &dyn AccountStore, now: f64) -> BTreeMap<String, String> {
    let accounts = registry.account_book(now).unwrap().accounts;
    accounts
        .into_iter()
        .map(|state| {
            let mut on_it: Vec<String> = state
                .live_claims(now)
                .map(|claim| format!("{}/{}/{:?}", claim.station, claim.mission, claim.operation))
                .collect();
            on_it.sort();
            let kept = (
                state.limited_until,
                &state.windows,
                &state.sign_in_needed,
                on_it,
            );
            (state.account.to_string(), format!("{kept:?}"))
        })
        .collect()
}

#[test]
fn a_thousand_random_steps_answer_as_the_registry_of_files_does() {
    on_each_database(|location| {
        let folder = tempfile::tempdir().unwrap();
        let sql = SqlRegistry::open(location).unwrap();
        let files = FileRegistry::open(folder.path());
        for seed in [3, 77] {
            random_steps(&sql, &files, seed, 500);
        }
    });
}

/// Declares the accounts of [`random_steps`], each over the login `login` gives it.
fn lead(registry: &dyn AccountStore, login: impl Fn(&str) -> Option<String>) {
    let pool = pool(&CAPS);
    for (name, _) in CAPS {
        let mut profile = AccountProfile::of(&pool, name, Vec::new()).unwrap();
        profile.login = login(name);
        registry
            .declare_account(&AccountRef::new("team", name), "s0", &profile)
            .unwrap();
    }
}

/// The oracle is a Registry that is told of no login, which counts as every build before did.
#[test]
fn accounts_that_each_have_a_login_of_their_own_behave_as_they_did() {
    on_each_database(|location| {
        let folder = tempfile::tempdir().unwrap();
        let sql = SqlRegistry::open(location).unwrap();
        let files = FileRegistry::open(folder.path());
        lead(&sql, |name| Some(format!("login-of-{name}")));
        lead(&files, |_| None);
        random_steps(&sql, &files, 11, 500);
    });
}

#[test]
fn accounts_over_one_login_answer_as_the_registry_of_files_does() {
    on_each_database(|location| {
        let folder = tempfile::tempdir().unwrap();
        let sql = SqlRegistry::open(location).unwrap();
        let files = FileRegistry::open(folder.path());
        for registry in [&sql as &dyn AccountStore, &files] {
            lead(registry, |name| {
                Some(if name > "b" { "m" } else { "l" }.to_owned())
            });
        }
        random_steps(&sql, &files, 23, 500);
    });
}

/// A database of the build before has no table of logins, and gets one when this build opens it;
/// what that build reads of an account says nothing of its login.
#[test]
fn a_database_of_an_earlier_build_gets_the_table_of_logins_and_its_accounts_go_on() {
    on_each_database(|location| {
        const LOGINS: &str = "ai6_rec_account_logins";
        let account = AccountRef::new("team", "a");
        let request =
            |mission: &str| AccountClaimRequest::new(&pool(&[("a", Some(1))]), "s", mission, TTL);
        let registry = SqlRegistry::open(location).unwrap();
        lead(&registry, |_| Some("name-of-it".to_owned()));
        let of_it = "SELECT count(*) FROM ai6_rec_account_logins WHERE login = 'name-of-it'";
        assert_eq!(int(&raw(location), of_it), 4);
        let kept = raw(location)
            .read_one(
                "SELECT profiles FROM ai6_rec_accounts WHERE account = 'a'",
                &[],
            )
            .unwrap();
        let Some(Value::Bytes(kept)) = kept[0].get(0) else {
            panic!("the profiles are bytes: {kept:?}");
        };
        let known = b"claude-oauth-token".as_slice();
        let holds = |text: &[u8]| kept.windows(text.len()).any(|part| part == text);
        assert!(holds(known) && !holds(b"name-of-it"));
        assert!(
            registry
                .claim_account(&request("m1"), 0.0)
                .unwrap()
                .is_some()
        );
        drop(registry);

        raw(location)
            .write(|tx| {
                tx.batch(&format!("DROP TABLE {LOGINS}"))?;
                forget(tx, "ai6_records_account_logins")
            })
            .unwrap();
        // A handle that makes no table goes on as the build before does.
        let lacking = SqlOptions::default().into_builder().migrate(false).build();
        let lacking = lacking.open_sql_registry(location).unwrap();
        assert_eq!(lacking.accounts().unwrap().len(), 4);
        assert_eq!(lacking.claim_account(&request("m2"), 0.0).unwrap(), None);
        lacking.limit_account(&account, clock() + 600.0).unwrap();
        assert!(lacking.clear_account_limit(&account).unwrap());
        lacking.withdraw_account(&account, "s0").unwrap();
        assert!(!has_table(&raw(location), LOGINS));
        drop(lacking);

        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(
            int(&raw(location), "SELECT max(version) FROM ai6_schema"),
            SCHEMA_VERSION,
            "an earlier build still opens it"
        );
        assert_eq!(registry.accounts().unwrap()[0].active.len(), 1);
        lead(&registry, |_| Some("name-of-it".to_owned()));
        assert_eq!(int(&raw(location), of_it), 4);
        assert_eq!(
            registry.accounts().unwrap()[3].runs_on_login(clock()),
            1,
            "the Run the earlier build put on another account over it"
        );
    });
}

const CAPS: [(&str, Option<usize>); 4] =
    [("a", Some(1)), ("b", Some(2)), ("c", Some(3)), ("d", None)];

fn random_steps(sql: &SqlRegistry, files: &FileRegistry, seed: u64, steps: usize) {
    let caps = CAPS;
    let strategies = [
        PoolStrategy::Headroom,
        PoolStrategy::RoundRobin,
        PoolStrategy::Priority,
    ];
    let mut dice = Dice(seed);
    let (mut taken, mut refused) = (0, 0);
    for step in 0..steps {
        let name = caps[dice.roll(4)].0;
        let account = AccountRef::new("team", name);
        let station = format!("s{}", dice.roll(4));
        let mission = format!("m{}", dice.roll(9));
        let what = dice.roll(12);
        let now = sql.account_book(0.0).unwrap().now;
        match what {
            0..=4 => {
                let pool = pool(&caps).strategy(strategies[dice.roll(3)]);
                let mut request = AccountClaimRequest::new(&pool, &station, &mission, TTL)
                    .operation((dice.roll(2) == 0).then(|| "G".to_owned()));
                match dice.roll(6) {
                    0 => request = request.prefer(name),
                    1 => request = request.excluding(name),
                    2 => request = request.only(name),
                    3 => request = request.only(name).in_use(),
                    _ => {}
                }
                let ours = sql.claim_account(&request, 0.0).unwrap();
                // Accounts are ordered by when they were last used: the same instant for both.
                let at = ours.as_ref().map_or(now, |chosen| {
                    let after = sql.accounts().unwrap();
                    let used = after.iter().find(|state| state.account == *chosen);
                    used.unwrap().last_used.unwrap()
                });
                let theirs = files.claim_account(&request, at).unwrap();
                assert_eq!(ours, theirs, "seed {seed}, step {step}: {request:?}");
                if ours.is_some() {
                    taken += 1;
                } else {
                    refused += 1;
                }
            }
            5 | 6 => {
                let on_it = |state: &AccountState| {
                    state
                        .live_claims(now)
                        .any(|claim| claim.station == station && claim.mission == mission)
                };
                let live = files.accounts().unwrap().iter().any(on_it);
                let ours = sql.release_account(&station, &mission).unwrap();
                let theirs = files.release_account(&station, &mission).unwrap();
                // One that lapsed is gone sooner or later: nobody counts it meanwhile.
                assert!(!live || (ours && theirs), "seed {seed}, step {step}");
            }
            7 => {
                let uses: Vec<AccountUse> = (0..dice.roll(4))
                    .map(|_| {
                        let mission = format!("m{}", dice.roll(9));
                        let known = dice.roll(3) > 0;
                        let on_it = AccountRef::new("team", caps[dice.roll(4)].0);
                        run(mission, known.then_some(on_it))
                    })
                    .collect();
                sql.renew_account_claims(&station, &mut || uses.clone(), TTL, 0.0)
                    .unwrap();
                files
                    .renew_account_claims(&station, &mut || uses.clone(), TTL, now)
                    .unwrap();
            }
            8 => {
                let by = TTL + Duration::from_secs(1);
                sql.age_claims(&[&mission], by);
                files.age_claims(&[&mission], by);
            }
            9 => {
                let until = now + [600.0, -600.0][dice.roll(2)];
                if dice.roll(2) == 0 {
                    sql.limit_account(&account, until).unwrap();
                    files.limit_account(&account, until).unwrap();
                } else {
                    sql.clear_account_limit(&account).unwrap();
                    files.clear_account_limit(&account).unwrap();
                }
            }
            10 => {
                let used = u16::try_from(dice.roll(1_001)).unwrap();
                let window = QuotaWindow::new("five_hour", now)
                    .used_permille(used)
                    .resets_at(now + [600.0, -600.0][dice.roll(2)]);
                sql.report_quota(&account, std::slice::from_ref(&window))
                    .unwrap();
                files.report_quota(&account, &[window]).unwrap();
            }
            _ if dice.roll(3) == 0 => {
                sql.mark_sign_in_needed(&account, "401").unwrap();
                files.mark_sign_in_needed(&account, "401").unwrap();
            }
            _ => {
                sql.clear_sign_in_needed(&account).unwrap();
                files.clear_sign_in_needed(&account).unwrap();
            }
        }
        assert_eq!(
            board(sql, now),
            board(files, now),
            "seed {seed}, step {step}, act {what}"
        );
    }
    assert!(
        taken > 50 && refused > 20,
        "{taken} taken, {refused} refused"
    );
}

#[test]
fn what_is_kept_of_a_login_is_kept_whole() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let [full, _] = accounts(clock());
        let mut kept = full.login.clone();
        kept.as_mut().unwrap().expires_at = Some(1_798_000_000.123_456_7);
        let after = registry
            .change_login(&full.account, &mut |login| login.clone_from(&kept))
            .unwrap();
        assert_eq!(after, kept);
        let read = registry.accounts().unwrap().remove(0).login;
        assert_eq!(read, kept);
        let asked = &read.unwrap().requests;
        assert_eq!(asked[1].action, LoginRequestAction::SignOutAndForget);
        registry
            .change_login(&full.account, &mut |login| *login = None)
            .unwrap();
        assert_eq!(registry.accounts().unwrap()[0].login, None);
        let none = raw(location)
            .read_one("SELECT login_revision FROM ai6_rec_accounts", &[])
            .unwrap();
        assert!(matches!(none[0].get(0), Some(Value::Null)));
    });
}

#[test]
fn a_limit_with_no_reset_is_marked_by_the_clock_the_limits_are_judged_by() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let account = AccountRef::new("team", "a");
        let (fallback, horizon) = (Duration::from_secs(600), Duration::from_secs(86_400));
        let ahead = |until: f64| until - clock();
        // A Station an hour ahead or behind marks the same span: the database's clock decides.
        for skew in [3_600.0, -3_600.0] {
            let until = registry
                .limit_account_for(&account, None, fallback, horizon, clock() + skew)
                .unwrap();
            assert!(
                (ahead(until) - 600.0).abs() < 30.0,
                "{skew}: {}",
                ahead(until)
            );
            registry.clear_account_limit(&account).unwrap();
        }
        // A reset the provider named stays as named while it is ahead, cut to the horizon;
        // one that is past takes the fallback.
        let named = clock() + 7_200.0;
        let until = registry
            .limit_account_for(&account, Some(named), fallback, horizon, 0.0)
            .unwrap();
        assert!((until - named).abs() < 0.001);
        registry.clear_account_limit(&account).unwrap();
        let until = registry
            .limit_account_for(
                &account,
                Some(named),
                fallback,
                Duration::from_secs(60),
                0.0,
            )
            .unwrap();
        assert!((ahead(until) - 60.0).abs() < 30.0);
        registry.clear_account_limit(&account).unwrap();
        let until = registry
            .limit_account_for(&account, Some(clock() - 5.0), fallback, horizon, 0.0)
            .unwrap();
        assert!(
            (ahead(until) - 600.0).abs() < 30.0,
            "a past reset takes the fallback"
        );
    });
}

#[test]
fn the_registry_clock_is_the_databases_whatever_the_station_says() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for skew in [600.0, -600.0, 0.0] {
            let at = registry.registry_clock(clock() + skew).unwrap();
            assert!(
                (at - clock()).abs() < 30.0,
                "{skew}: the Station's clock is not asked: {}",
                at - clock()
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let files = FileRegistry::open(dir.path());
        assert_eq!(
            files.registry_clock(1_790_000_000.0).unwrap(),
            1_790_000_000.0
        );
    });
}
