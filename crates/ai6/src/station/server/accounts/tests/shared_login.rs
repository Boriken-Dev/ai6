//! Two accounts of two pools, over one login and over two: what a Run on one leaves for the other.

use super::*;
use crate::station::plugins::account_testing::{KIND, PROVIDER};
use crate::station::server::usage_reads::{self, Read};

/// The pools `one`, with the account `a`, and `two`, with the account `b`.
fn pools(a: &str, b: &str) -> String {
    // Only a real harness takes an account of a kind that a provider defines.
    let handler = if a.contains(PROVIDER) {
        "claude"
    } else {
        "mock-pooled"
    };
    format!(
        "[pool.one]\nhandler = \"{handler}\"\nallow_inline_credentials = true\n\
         [pool.one.account.a]\n{a}\n\
         [pool.two]\nhandler = \"{handler}\"\nallow_inline_credentials = true\n\
         [pool.two.account.b]\n{b}\n"
    )
}

fn station(root: &Path, loadouts: &str) -> DaemonState {
    let (state, _now, _logins) = pooled_state(root, "", "", loadouts);
    declare(&state);
    state
}

fn pool<'a>(state: &'a DaemonState, id: &str) -> &'a AccountPool {
    let catalog = state.station.credentials.catalog();
    catalog.and_then(|catalog| catalog.pool(id)).unwrap()
}

fn take(state: &DaemonState, id: &str, mission: &str) -> Option<AccountRef> {
    let request = claim_request(state, pool(state, id), mission);
    let now = state.clock.now() as f64;
    state.intake.claim_account(&request, now).unwrap()
}

/// Whether the one Run `a` takes at a time leaves no room on `b`; `more` stands beside the pools.
fn count_as_one(a: &str, b: &str, more: &str) -> bool {
    let root = tempfile::tempdir().unwrap();
    let a = format!("max_concurrent = 1\n{a}");
    let state = station(root.path(), &format!("{more}{}", pools(&a, b)));
    assert!(take(&state, "one", "first").is_some(), "{a}");
    take(&state, "two", "second").is_none()
}

#[test]
fn two_accounts_over_one_login_share_its_limit_and_its_places() {
    let root = tempfile::tempdir().unwrap();
    let token = "kind = \"claude-oauth-token\"\nsecret = \"same\"\n";
    let state = station(
        root.path(),
        &pools(&format!("{token}max_concurrent = 1"), token),
    );
    assert!(take(&state, "one", "first").is_some());
    assert_eq!(take(&state, "two", "second"), None, "its place is taken");
    let station_id = state.station_id.clone();
    let has_room = || {
        let AccountBook { now, accounts } = book(&state);
        best_account(&[pool(&state, "two")], &accounts, now, 500, &station_id).is_some()
    };
    assert!(!has_room(), "nor is a route chosen for it");
    // The Run that has the place moves between the two.
    assert!(take(&state, "two", "first").is_some());
    assert!(take(&state, "one", "first").is_some());
    assert!(state.intake.release_account(&station_id, "first").unwrap());
    assert!(has_room());
    assert!(take(&state, "two", "second").is_some());
    assert!(state.intake.release_account(&station_id, "second").unwrap());

    let reset = (START + 100) as f64;
    let a = AccountRef::new("one", "a");
    state.intake.limit_account(&a, reset).unwrap();
    assert_eq!(take(&state, "two", "second"), None, "the login is limited");
    assert_eq!(account(&state, "two", "b").limited_until, Some(reset));
    let b = AccountRef::new("two", "b");
    assert!(state.intake.clear_account_limit(&b).unwrap());
    assert_eq!(account(&state, "one", "a").limited_until, None);
    assert!(take(&state, "one", "first").is_some());
}

#[test]
fn accounts_count_as_one_where_their_records_name_one_login() {
    let token = |secret: &str| format!("kind = \"claude-oauth-token\"\nsecret = \"{secret}\"\n");
    let dir = |dir: &str| format!("kind = \"config-dir\"\ndir = \"{dir}\"\nenv = \"HOME_OF_IT\"\n");
    let gateway = |url: &str, key: &str| {
        format!(
            "provider = \"{PROVIDER}\"\nkind = \"{KIND}\"\n\
             settings = {{ base_url = \"{url}\", api_key = {key} }}\n"
        )
    };
    let named = "{ secret = \"key\" }";
    let one = "http://127.0.0.1:1";
    let ambient = "kind = \"harness-login\"\n".to_owned();
    let one_source = "[secret.x]\nkey = \"k\"\n[secret.y]\nkey = \"k\"\n";
    let two_sources = "[secret.x]\nkey = \"k\"\n[secret.y]\nkey = \"l\"\n";
    for (what, a, b, more, expected) in [
        ("one secret", token("same"), token("same"), "", true),
        ("two secrets", token("a"), token("b"), "", false),
        ("two names of one", token("x"), token("y"), one_source, true),
        (
            "two names of two",
            token("x"),
            token("y"),
            two_sources,
            false,
        ),
        ("one directory", dir("/srv/a"), dir("/srv/./a/"), "", true),
        ("two directories", dir("/srv/a"), dir("/srv/b"), "", false),
        (
            "one key",
            gateway(one, named),
            gateway(one, named),
            "",
            true,
        ),
        (
            "one key at two addresses",
            gateway(one, named),
            gateway("http://127.0.0.1:2", named),
            "",
            false,
        ),
        // Nothing says that these are one login, or that they are two: they count as before.
        (
            "values in the records",
            gateway(one, "\"typed\""),
            gateway(one, "\"typed\""),
            "",
            false,
        ),
        ("the harness's own", ambient.clone(), ambient, "", false),
    ] {
        assert_eq!(count_as_one(&a, &b, more), expected, "{what}");
    }
}

#[test]
fn a_name_of_a_login_tells_nothing_of_it() {
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        &pools(
            "kind = \"claude-oauth-token\"\nsecret = \"the-token\"\n",
            "kind = \"config-dir\"\ndir = \"/srv/logins/bob\"\nenv = \"HOME_OF_IT\"\n",
        ),
    );
    for (pool, name) in [("one", "a"), ("two", "b")] {
        let held = account(&state, pool, name);
        let login = held.profiles[&state.station_id].login.clone().unwrap();
        assert_eq!(login.len(), 32, "{login}");
        assert!(login.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
}

/// The provider refused the login a moment ago: what a reading through the other account finds
/// lifts nothing.
#[test]
fn a_login_just_refused_is_not_freed_by_a_reading_through_its_other_account() {
    let root = tempfile::tempdir().unwrap();
    let token = "kind = \"claude-oauth-token\"\nsecret = \"same\"\n";
    let state = station(root.path(), &pools(token, token));
    state.usage_reads.read_with(|_| {
        let mut bucket = Bucket::new("five_hour");
        bucket.limit = Some(1_000);
        bucket.used = Some(100);
        let mut report = UsageReport::new();
        report.buckets = vec![bucket];
        Read::Report(Box::new(report))
    });
    let a = AccountRef::new("one", "a");
    let reset = (START + 100) as f64;
    state.intake.limit_account(&a, reset).unwrap();
    usage_reads::after_limit(&state, &a);
    usage_reads::before_claim(&state, &[pool(&state, "two")]);
    assert_eq!(account(&state, "one", "a").limited_until, Some(reset));
    assert_eq!(take(&state, "two", "second"), None);
    // What was read once is known of both.
    for (pool, name) in [("one", "a"), ("two", "b")] {
        let windows = account(&state, pool, name).windows;
        assert_eq!(windows[0].used_permille, Some(100), "{pool}/{name}");
    }
}
