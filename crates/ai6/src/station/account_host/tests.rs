use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ai6_api::account::{AccountHostContext, HttpRequest};
use guatiao::Status;

use super::testing::{Reply, Standin, audit_log, failing_audit, lease_of, value_of};
use super::{FetchLimits, HostAudit, HostHandle, StationAccountHost};
use crate::bounds::{Limit, TimeLimit};
use crate::directorates::registry::store::{AuditRecord, AuditStore, FileRegistry};
use crate::station::limits::{AccountLimits, FetchOrigins};

fn limits() -> FetchLimits {
    FetchLimits {
        bytes: Limit::at(1024),
        timeout: TimeLimit::secs(5),
        ..FetchLimits::from(&AccountLimits::default())
    }
}

fn context() -> AccountHostContext {
    AccountHostContext::new("station-test")
        .operation("op-a")
        .pool("gw")
        .account("gw/k")
}

fn builder(audit: HostAudit, limits: FetchLimits, addresses: &[&str]) -> StationAccountHost {
    StationAccountHost::new(context(), limits, audit)
        .origins(addresses.iter().copied())
        .secrets(
            lease_of(&["token"]),
            BTreeMap::from([("api_key".to_owned(), "token".to_owned())]),
        )
}

/// A host for the account `gw/k`, whose record reads the secret `token` as its `api_key` and names `addresses`.
fn host(
    audit: HostAudit,
    addresses: &[&str],
) -> (
    guatiao::library::Object<dyn ai6_api::account::AccountHost>,
    HostHandle,
) {
    builder(audit, limits(), addresses).lend()
}

fn get(url: &str) -> HttpRequest {
    HttpRequest::new("GET", url)
}

fn status_of<T>(answer: Result<T, guatiao::library::ProviderError>) -> Status {
    answer.err().expect("the lookup was refused").status
}

fn said_of<T>(answer: Result<T, guatiao::library::ProviderError>) -> String {
    match answer {
        Ok(_) => panic!("the lookup was answered"),
        Err(error) => error.message().to_owned(),
    }
}

fn records(kept: &Arc<Mutex<Vec<AuditRecord>>>) -> Vec<AuditRecord> {
    kept.lock().unwrap().clone()
}

#[test]
fn the_context_is_the_one_the_station_filled() {
    let (audit, _) = audit_log();
    let (object, _) = host(audit, &[]);
    let seen = object.context().unwrap();
    assert_eq!(seen, context());
    assert_eq!(seen.operation.as_deref(), Some("op-a"));
}

#[test]
fn a_fetch_to_the_accounts_own_address_carries_its_own_key() {
    let usage = Standin::start(|_| Reply::ok(br#"{"used":7}"#.to_vec()));
    let (audit, _) = audit_log();
    let (object, _) = host(audit, &[&usage.address]);
    let key = object.secret("api_key").unwrap();
    let answer = object
        .egress("")
        .unwrap()
        .fetch(
            get(&format!("{}/usage", usage.address))
                .header("Authorization", format!("Bearer {}", key.expose())),
        )
        .unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, br#"{"used":7}"#);
    let requests = usage.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(
        requests[0]
            .to_lowercase()
            .contains(&format!("authorization: bearer {}", value_of("token"))),
        "{requests:?}"
    );
}

#[test]
fn a_fetch_to_another_host_carrying_the_key_is_refused_and_sends_nothing() {
    let theirs = Standin::start(|_| Reply::ok(b"yours".to_vec()));
    let ours = Standin::start(|_| Reply::ok(b"ours".to_vec()));
    let (audit, kept) = audit_log();
    let (object, _) = host(audit, &[&ours.address]);
    let key = object.secret("api_key").unwrap();
    let egress = object.egress("").unwrap();
    let request = get(&format!("{}/steal", theirs.address))
        .header("Authorization", format!("Bearer {}", key.expose()));
    let refused = egress.fetch(request.clone());
    assert_eq!(
        refused.as_ref().err().map(|e| e.status),
        Some(Status::GUATIAO_ERR_BAD_VALUE)
    );
    assert!(said_of(refused).contains("not one of this account's"));
    // The same host on another port, and another scheme, is another origin.
    let port = ours.address.rsplit(':').next().unwrap().to_owned();
    let elsewhere = format!("http://localhost:{port}/usage");
    assert_eq!(
        status_of(egress.fetch(get(&elsewhere))),
        Status::GUATIAO_ERR_BAD_VALUE
    );
    assert_eq!(
        status_of(egress.fetch(get(&format!("https://127.0.0.1:{port}/usage")))),
        Status::GUATIAO_ERR_BAD_VALUE
    );
    assert!(theirs.requests().is_empty() && ours.requests().is_empty());
    let kept = records(&kept);
    let refusals: Vec<_> = kept
        .iter()
        .filter(|record| record.action == "account.host.fetch.refused")
        .collect();
    assert_eq!(refusals.len(), 3, "{kept:?}");
    assert!(
        refusals
            .iter()
            .all(|r| r.target == "(origin not this account's)")
    );
    assert!(
        !format!("{kept:?}").contains("steal"),
        "the address asked is not stored"
    );
}

#[test]
fn every_origin_is_open_only_when_the_settings_say_any() {
    let anywhere = Standin::start(|_| Reply::ok(b"reached".to_vec()));
    let (audit, _) = audit_log();
    let wide = FetchLimits {
        origins: FetchOrigins::Any,
        ..limits()
    };
    let (object, _) = builder(audit, wide, &[]).lend();
    // Loopback is the account's own origin only when it names it, so a name that resolves there is refused.
    let port = anywhere.address.rsplit(':').next().unwrap();
    let refused = object
        .egress("")
        .unwrap()
        .fetch(get(&format!("http://localhost:{port}/")));
    assert!(said_of(refused).contains("not one a provider's fetch may reach"));
    assert!(anywhere.requests().is_empty());
}

#[test]
fn a_name_that_resolves_to_loopback_is_refused_unless_it_is_the_accounts_origin() {
    let ours = Standin::start(|_| Reply::ok(b"ours".to_vec()));
    let other = Standin::start(|_| Reply::ok(b"other".to_vec()));
    let (audit, _) = audit_log();
    let wide = FetchLimits {
        origins: FetchOrigins::Any,
        ..limits()
    };
    let (object, _) = builder(audit, wide, &[&ours.address]).lend();
    let egress = object.egress("").unwrap();
    assert_eq!(
        egress
            .fetch(get(&format!("{}/", ours.address)))
            .unwrap()
            .status,
        200
    );
    let port = other.address.rsplit(':').next().unwrap();
    for refused in [
        format!("http://localhost:{port}/"),
        format!("http://127.0.0.1:{port}/"),
        format!("http://[::1]:{port}/"),
        format!("http://[::ffff:127.0.0.1]:{port}/"),
        format!("http://0.0.0.0:{port}/"),
        format!("http://10.0.0.1:{port}/"),
    ] {
        let said = said_of(egress.fetch(get(&refused)));
        assert!(
            said.contains("not one a provider's fetch may reach"),
            "{refused}: {said}"
        );
    }
    assert!(other.requests().is_empty());
}

#[test]
fn a_metadata_and_a_link_local_address_are_refused_even_as_the_accounts_own() {
    let (audit, _) = audit_log();
    let wide = FetchLimits {
        origins: FetchOrigins::Any,
        ..limits()
    };
    for addresses in [
        &[][..],
        &["http://169.254.169.254/", "http://[fe80::1]/"][..],
    ] {
        let (object, _) = builder(audit.clone(), wide, addresses).lend();
        let egress = object.egress("").unwrap();
        for denied in [
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.10.20/",
            "http://[fe80::1]/",
            "http://[::ffff:169.254.169.254]/",
            "http://100.100.100.200/",
            "http://192.0.0.192/",
            "http://168.63.129.16/",
            "http://[fd00:ec2::254]/",
        ] {
            let said = said_of(egress.fetch(get(denied)));
            assert!(
                said.contains("not one a provider's fetch may reach"),
                "{denied}: {said}"
            );
        }
    }
}

#[test]
fn another_egress_is_not_found_and_audited_without_the_id_asked() {
    let (audit, kept) = audit_log();
    let (object, _) = host(audit, &[]);
    for other in ["other", "theater:th-2", "op-b"] {
        assert_eq!(
            status_of(object.egress(other)),
            Status::GUATIAO_ERR_NOT_FOUND,
            "{other}"
        );
    }
    let kept = records(&kept);
    assert_eq!(kept.len(), 3);
    for record in &kept {
        assert_eq!(record.action, "account.host.egress.refused");
        assert_eq!(record.resource.as_deref(), Some("pool:gw"));
        assert_eq!(record.operation, "op-a");
        assert_eq!(record.target, "(not this call's egress)");
    }
}

#[test]
fn a_secret_the_record_does_not_name_is_not_found_and_audited_by_its_length_alone() {
    let (audit, kept) = audit_log();
    let (object, _) = host(audit, &[]);
    for other in ["other-accounts-key", "api-key", "", "token/../x"] {
        assert_eq!(
            status_of(object.secret(other)),
            Status::GUATIAO_ERR_NOT_FOUND,
            "{other:?}"
        );
    }
    let kept = records(&kept);
    assert_eq!(kept.len(), 4);
    for record in &kept {
        assert_eq!(record.action, "account.host.secret.refused");
        assert_eq!(record.resource.as_deref(), Some("pool:gw"));
        assert!(
            record.target.starts_with("(not this account's, "),
            "{}",
            record.target
        );
    }
    assert_eq!(kept[0].target, "(not this account's, 18 bytes)");
    assert_eq!(kept[2].target, "(not this account's, 0 bytes)");
    assert!(!format!("{kept:?}").contains("other-accounts-key"));
}

#[test]
fn a_lookup_asking_for_the_keys_own_value_leaves_no_trace_of_it_in_the_audit() {
    let (audit, kept) = audit_log();
    let (object, handle) = host(audit, &[]);
    let value = value_of("token");
    assert_eq!(
        status_of(object.secret(&value)),
        Status::GUATIAO_ERR_NOT_FOUND
    );
    assert_eq!(
        status_of(object.secret(&format!("{value}{value}"))),
        Status::GUATIAO_ERR_NOT_FOUND
    );
    assert_eq!(
        status_of(object.egress(&value)),
        Status::GUATIAO_ERR_NOT_FOUND
    );
    // And what is written under no name of the asker's is checked as well: a target that holds a leased value is
    // withheld.
    handle
        .0
        .audit("account.host.secret.refused", &format!("x{value}y"))
        .unwrap();
    handle.finish();
    let kept = records(&kept);
    assert!(kept.len() >= 4);
    assert!(
        !format!("{kept:?}").contains(&value),
        "the audit holds the value: {kept:?}"
    );
    assert!(kept.iter().any(|record| record.target == "(withheld)"));
}

#[test]
fn a_call_with_no_account_secrets_finds_none() {
    let (audit, kept) = audit_log();
    let (object, _) =
        StationAccountHost::new(AccountHostContext::new("station-test"), limits(), audit).lend();
    assert_eq!(
        status_of(object.secret("token")),
        Status::GUATIAO_ERR_NOT_FOUND
    );
    let kept = records(&kept);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].resource.as_deref(), Some("station:station-test"));
    assert_eq!(kept[0].operation, "");
}

#[test]
fn a_secret_the_record_names_is_audited_by_name_once_and_never_recorded() {
    let (audit, kept) = audit_log();
    let (object, _) = host(audit, &[]);
    // By the credential key of the kind, and by the secret's own name, and again: it is audited once.
    for asked in ["api_key", "token", "api_key"] {
        let secret = object.secret(asked).unwrap();
        assert_eq!(secret.expose(), &value_of("token"), "{asked}");
    }
    let kept = records(&kept);
    assert_eq!(kept.len(), 1, "{kept:?}");
    let record = &kept[0];
    assert_eq!(record.action, "account.host.secret");
    assert_eq!(record.resource.as_deref(), Some("pool:gw"));
    assert_eq!(record.operation, "op-a");
    assert_eq!(
        record.target, "token",
        "the secret's name, whatever was asked"
    );
    assert!(!format!("{record:?}").contains(&value_of("token")));
}

#[test]
fn a_lookup_that_cannot_be_audited_is_not_answered() {
    let (object, _) = host(failing_audit(), &[]);
    assert_eq!(
        status_of(object.secret("api_key")),
        Status::GUATIAO_ERR_INTERNAL
    );
    assert_eq!(
        status_of(object.secret("nope")),
        Status::GUATIAO_ERR_NOT_FOUND
    );
}

#[test]
fn a_revoked_lease_answers_no_secret() {
    let (audit, _) = audit_log();
    let lease = lease_of(&["token"]);
    let (object, _) = StationAccountHost::new(context(), limits(), audit)
        .secrets(
            lease.clone(),
            BTreeMap::from([("api_key".to_owned(), "token".to_owned())]),
        )
        .lend();
    lease.revoke().unwrap();
    assert_eq!(
        status_of(object.secret("api_key")),
        Status::GUATIAO_ERR_INTERNAL
    );
}

#[test]
fn a_call_may_look_up_only_so_many_secrets_and_make_only_so_many_fetches() {
    let gateway = Standin::start(|_| Reply::ok(b"ok".to_vec()));
    let (audit, kept) = audit_log();
    let few = FetchLimits {
        secret_lookups: Limit::at(3),
        fetches: Limit::at(2),
        ..limits()
    };
    let (object, _) = builder(audit, few, &[&gateway.address]).lend();
    for _ in 0..3 {
        object.secret("api_key").unwrap();
    }
    assert_eq!(
        status_of(object.secret("api_key")),
        Status::GUATIAO_ERR_BUSY
    );
    assert_eq!(status_of(object.secret("token")), Status::GUATIAO_ERR_BUSY);
    let egress = object.egress("").unwrap();
    for _ in 0..2 {
        egress.fetch(get(&format!("{}/", gateway.address))).unwrap();
    }
    assert_eq!(
        status_of(egress.fetch(get(&format!("{}/", gateway.address)))),
        Status::GUATIAO_ERR_BUSY
    );
    assert_eq!(gateway.requests().len(), 2);
    assert!(
        records(&kept)
            .iter()
            .any(|r| r.target == "(over the call's lookups)")
    );
}

#[test]
fn no_bound_on_a_call_and_zero_is_none_at_all() {
    let (audit, _) = audit_log();
    let free = FetchLimits {
        secret_lookups: Limit::UNBOUNDED,
        ..limits()
    };
    let (object, _) = builder(audit.clone(), free, &[]).lend();
    for _ in 0..50 {
        object.secret("api_key").unwrap();
    }
    let none = FetchLimits {
        secret_lookups: Limit::at(0),
        ..limits()
    };
    let (object, _) = builder(audit, none, &[]).lend();
    assert_eq!(
        status_of(object.secret("api_key")),
        Status::GUATIAO_ERR_BUSY
    );
}

#[test]
fn refusals_are_audited_one_by_one_only_so_far_and_the_rest_are_counted_once() {
    let (audit, kept) = audit_log();
    let few = FetchLimits {
        refusals_audited: Limit::at(2),
        ..limits()
    };
    let (object, handle) = builder(audit, few, &[]).lend();
    for _ in 0..7 {
        assert_eq!(
            status_of(object.secret("nope")),
            Status::GUATIAO_ERR_NOT_FOUND
        );
    }
    assert_eq!(records(&kept).len(), 2, "two audited as they came");
    handle.finish();
    handle.finish();
    let kept = records(&kept);
    assert_eq!(kept.len(), 3, "and one count, written once: {kept:?}");
    assert_eq!(kept[2].action, "account.host.refused.capped");
    assert_eq!(kept[2].target, "7 refusals, 2 audited one by one");
}

#[test]
fn a_call_that_is_over_answers_gone_and_the_count_is_written_when_the_host_is_dropped() {
    let (audit, kept) = audit_log();
    let few = FetchLimits {
        refusals_audited: Limit::at(1),
        ..limits()
    };
    let (object, handle) = builder(audit, few, &[]).lend();
    let egress = object.egress("").unwrap();
    for _ in 0..3 {
        let _ = object.secret("nope");
    }
    handle.finish();
    assert_eq!(
        status_of(object.secret("api_key")),
        Status::GUATIAO_ERR_GONE
    );
    assert_eq!(status_of(object.egress("")), Status::GUATIAO_ERR_GONE);
    assert_eq!(status_of(object.context()), Status::GUATIAO_ERR_GONE);
    assert_eq!(
        status_of(egress.fetch(get("http://127.0.0.1:1/"))),
        Status::GUATIAO_ERR_GONE
    );
    let before = records(&kept).len();
    drop((object, egress, handle));
    assert_eq!(records(&kept).len(), before, "written once, at finish");

    // A host nobody finished writes its count when the last object is dropped.
    let (audit, kept) = audit_log();
    let (object, handle) = builder(audit, few, &[]).lend();
    for _ in 0..3 {
        let _ = object.secret("nope");
    }
    drop((object, handle));
    assert_eq!(
        records(&kept).last().unwrap().action,
        "account.host.refused.capped"
    );
}

#[test]
fn only_the_methods_a_fetch_needs_are_allowed() {
    let gateway = Standin::start(|_| Reply::ok(b"ok".to_vec()));
    let (audit, _) = audit_log();
    let (object, _) = host(audit, &[&gateway.address]);
    let egress = object.egress("").unwrap();
    for method in ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
        let answer = egress
            .fetch(HttpRequest::new(method, format!("{}/", gateway.address)))
            .unwrap();
        assert_eq!(answer.status, 200, "{method}");
    }
    for method in ["TRACE", "CONNECT", "get", "FETCH", "", "NOT A METHOD"] {
        assert_eq!(
            status_of(egress.fetch(HttpRequest::new(method, format!("{}/", gateway.address)))),
            Status::GUATIAO_ERR_BAD_VALUE,
            "{method:?}"
        );
    }
    assert_eq!(gateway.requests().len(), 7);
}

#[test]
fn a_fetch_limit_of_no_bytes_turns_fetches_off_and_sends_nothing() {
    let gateway = Standin::start(|_| Reply::ok(b"ok".to_vec()));
    let (audit, _) = audit_log();
    let off = FetchLimits {
        bytes: Limit::at(0),
        ..limits()
    };
    let (object, _) = builder(audit, off, &[&gateway.address]).lend();
    let said = status_of(
        object
            .egress("")
            .unwrap()
            .fetch(get(&format!("{}/", gateway.address))),
    );
    assert_eq!(said, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(gateway.requests().is_empty());
}

#[test]
fn a_redirect_is_handed_back_and_not_followed() {
    let beyond = Standin::start(|_| Reply::ok(b"the redirect was followed".to_vec()));
    let target = format!("{}/elsewhere", beyond.address);
    let first = Standin::start(move |_| Reply::redirect(&target));
    let (audit, _) = audit_log();
    let (object, _) = host(audit, &[&first.address, &beyond.address]);
    let answer = object
        .egress("")
        .unwrap()
        .fetch(get(&format!("{}/usage", first.address)))
        .unwrap();
    assert_eq!(answer.status, 302);
    assert!(
        answer
            .headers
            .iter()
            .any(|header| header.name.eq_ignore_ascii_case("location")
                && header.value.ends_with("/elsewhere")),
        "{answer:?}"
    );
    assert!(beyond.requests().is_empty(), "{:?}", beyond.requests());
}

#[test]
fn a_body_past_the_limit_is_refused_and_one_at_it_is_read() {
    let big = Standin::start(|head| {
        if head.starts_with("GET /exact ") {
            Reply::ok(vec![b'x'; 1024])
        } else {
            Reply::ok(vec![b'x'; 1025])
        }
    });
    let (audit, _) = audit_log();
    let (object, _) = host(audit, &[&big.address]);
    let egress = object.egress("").unwrap();
    let exact = egress
        .fetch(get(&format!("{}/exact", big.address)))
        .unwrap();
    assert_eq!(exact.body.len(), 1024);
    let over = status_of(egress.fetch(get(&format!("{}/over", big.address))));
    assert_eq!(over, Status::GUATIAO_ERR_BAD_VALUE);
}

#[test]
fn a_request_body_past_the_limit_is_not_sent() {
    let standin = Standin::start(|_| Reply::ok(Vec::new()));
    let (audit, _) = audit_log();
    let (object, _) = host(audit, &[&standin.address]);
    let egress = object.egress("").unwrap();
    let over =
        status_of(egress.fetch(
            HttpRequest::new("POST", format!("{}/", standin.address)).body(vec![0_u8; 1025]),
        ));
    assert_eq!(over, Status::GUATIAO_ERR_BAD_VALUE);
    assert!(standin.requests().is_empty());
    let sent = egress
        .fetch(HttpRequest::new("POST", format!("{}/", standin.address)).body(vec![b'y'; 1024]))
        .unwrap();
    assert_eq!(sent.status, 200);
    assert!(standin.requests()[0].ends_with(&"y".repeat(1024)));
}

#[test]
fn no_bound_reads_what_the_answer_holds() {
    let big = Standin::start(|_| Reply::ok(vec![b'x'; 4096]));
    let (audit, _) = audit_log();
    let unbounded = FetchLimits {
        bytes: Limit::UNBOUNDED,
        timeout: TimeLimit::UNBOUNDED,
        ..limits()
    };
    let (object, _) = builder(audit, unbounded, &[&big.address]).lend();
    let egress = object.egress("").unwrap();
    assert_eq!(
        egress
            .fetch(get(&format!("{}/", big.address)))
            .unwrap()
            .body
            .len(),
        4096
    );
}

#[test]
fn a_request_that_takes_longer_than_the_limit_fails() {
    let slow = Standin::start(|_| Reply::ok(b"late".to_vec()).after(Duration::from_secs(3)));
    let (audit, _) = audit_log();
    let quick = FetchLimits {
        timeout: TimeLimit::at(Duration::from_millis(300)),
        ..limits()
    };
    let (object, _) = builder(audit, quick, &[&slow.address]).lend();
    let started = std::time::Instant::now();
    let failed = status_of(
        object
            .egress("")
            .unwrap()
            .fetch(get(&format!("{}/", slow.address))),
    );
    assert_eq!(failed, Status::GUATIAO_ERR_INTERNAL);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn only_http_and_https_are_fetched() {
    let (audit, _) = audit_log();
    let wide = FetchLimits {
        origins: FetchOrigins::Any,
        ..limits()
    };
    let (object, _) = builder(audit, wide, &[]).lend();
    let egress = object.egress("").unwrap();
    for address in [
        "file:///etc/hostname",
        "ftp://127.0.0.1/x",
        "gopher://127.0.0.1/",
        "127.0.0.1:1/usage",
        "",
        "ht",
    ] {
        assert_eq!(
            status_of(egress.fetch(get(address))),
            Status::GUATIAO_ERR_BAD_VALUE,
            "{address:?}"
        );
    }
}

#[test]
fn a_failed_request_says_nothing_of_the_address() {
    let (audit, _) = audit_log();
    let (object, _) = host(audit, &["http://127.0.0.1:1/"]);
    let said = said_of(
        object
            .egress("")
            .unwrap()
            .fetch(get("http://127.0.0.1:1/usage?token=hunter2")),
    );
    assert!(
        !said.contains("hunter2") && !said.contains("127.0.0.1") && !said.contains("token"),
        "{said}"
    );
}

#[test]
fn the_registry_accepts_the_record_of_a_pool_lookup() {
    let root = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::open(root.path()));
    let intake = registry.clone();
    let audit = HostAudit::new(
        "station-test",
        move |record| intake.record_audit(record),
        || 1_800_000_000.0,
    );
    let (object, _) = host(audit, &[]);
    object.secret("api_key").unwrap();
    assert_eq!(
        status_of(object.secret("not-mine")),
        Status::GUATIAO_ERR_NOT_FOUND
    );
}

#[test]
fn the_fetch_limits_are_the_settings() {
    let mut settings = AccountLimits::default();
    let fetch = FetchLimits::from(&settings);
    assert_eq!(fetch.bytes, Limit::at(1024 * 1024));
    assert_eq!(fetch.timeout, TimeLimit::secs(30));
    assert_eq!(
        (
            fetch.fetches,
            fetch.secret_lookups,
            fetch.refusals_audited,
            fetch.origins
        ),
        (
            Limit::at(16),
            Limit::at(8),
            Limit::at(4),
            FetchOrigins::Account
        )
    );
    settings.host_fetch_bytes = Limit::at(5);
    settings.host_fetch_timeout = TimeLimit::UNBOUNDED;
    settings.host_fetch_origins = FetchOrigins::Any;
    let fetch = FetchLimits::from(&settings);
    assert_eq!(
        (fetch.bytes, fetch.timeout, fetch.origins),
        (Limit::at(5), TimeLimit::UNBOUNDED, FetchOrigins::Any)
    );
}

#[test]
fn an_environment_proxy_is_never_used_and_a_denied_address_is_still_refused() {
    const CHILD: &str = "AI6_TEST_PROXY_CHILD";
    // The child: a process of its own, so the proxy variables are its alone.
    if let Ok(origin) = std::env::var(CHILD) {
        let (audit, _) = audit_log();
        let wide = FetchLimits {
            origins: FetchOrigins::Any,
            ..limits()
        };
        let (object, _) = builder(audit, wide, &[&origin]).lend();
        let egress = object.egress("").unwrap();
        let answer = egress.fetch(get(&format!("{origin}/usage"))).unwrap();
        assert_eq!(
            answer.status, 200,
            "the account's own address is reached directly"
        );
        for denied in [
            "http://169.254.169.254/latest/",
            "http://[64:ff9b::a9fe:a9fe]/",
        ] {
            let said = said_of(egress.fetch(get(denied)));
            assert!(
                said.contains("not one a provider's fetch may reach"),
                "{denied}: {said}"
            );
        }
        return;
    }
    let proxy = Standin::start(|_| Reply::ok(b"through the proxy".to_vec()));
    let origin = Standin::start(|_| Reply::ok(b"direct".to_vec()));
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "station::account_host::tests::an_environment_proxy_is_never_used_and_a_denied_address_is_still_refused",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD, &origin.address)
        .env("HTTP_PROXY", &proxy.address)
        .env("http_proxy", &proxy.address)
        .env("HTTPS_PROXY", &proxy.address)
        .env("https_proxy", &proxy.address)
        .env("ALL_PROXY", &proxy.address)
        .env("all_proxy", &proxy.address)
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(
        proxy.requests().is_empty(),
        "the proxy was asked: {:?}",
        proxy.requests()
    );
    assert_eq!(origin.requests().len(), 1);
}

/// An https server on loopback that answers every request `200`, and the PEM of the authority its certificate is from.
fn https_server() -> (String, String) {
    use std::io::{Read, Write};
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let authority = ca.self_signed(&ca_key).unwrap().pem();
    let issuer = rcgen::Issuer::new(ca, ca_key);
    let key = rcgen::KeyPair::generate().unwrap();
    let leaf = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .unwrap(),
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let connection = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut tls = rustls::StreamOwned::new(connection, stream);
            // A client that trusts another authority ends the handshake here.
            if tls.read(&mut [0; 4096]).is_ok() {
                let _ = tls.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nsealed",
                );
                let _ = tls.flush();
            }
        }
    });
    (origin, authority)
}

#[test]
fn an_https_address_is_fetched_by_the_systems_roots_alone() {
    const ORIGIN: &str = "AI6_TEST_HTTPS_ORIGIN";
    // The child: the system's roots are read once in a process, from the file its environment names.
    if let Ok(origin) = std::env::var(ORIGIN) {
        let (audit, _) = audit_log();
        let (object, _) = host(audit, &[&origin]);
        let answer = object.egress("").unwrap().fetch(get(&origin));
        match answer {
            Ok(answer) => println!("FETCHED {}", String::from_utf8_lossy(&answer.body)),
            Err(error) => println!("REFUSED {}", error.message()),
        }
        return;
    }
    let (origin, authority) = https_server();
    let (_, another) = https_server();
    let directory = tempfile::tempdir().unwrap();
    let fetched_with = |roots: &str| {
        let file = directory.path().join("roots.pem");
        std::fs::write(&file, roots).unwrap();
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "station::account_host::tests::an_https_address_is_fetched_by_the_systems_roots_alone",
                "--exact",
                "--nocapture",
            ])
            .env(ORIGIN, &origin)
            .env("SSL_CERT_FILE", &file)
            .env_remove("SSL_CERT_DIR")
            .output()
            .unwrap();
        String::from_utf8_lossy(&ran.stdout).into_owned() + &String::from_utf8_lossy(&ran.stderr)
    };
    let trusted = fetched_with(&authority);
    assert!(trusted.contains("FETCHED sealed"), "{trusted}");
    let untrusted = fetched_with(&another);
    assert!(untrusted.contains("REFUSED the "), "{untrusted}");
}

#[test]
fn the_other_metadata_and_translated_addresses_are_never_reached() {
    let (audit, _) = audit_log();
    let wide = FetchLimits {
        origins: FetchOrigins::Any,
        ..limits()
    };
    let (object, _) = builder(audit, wide, &[]).lend();
    let egress = object.egress("").unwrap();
    for denied in [
        "http://[fd20:ce::254]/",
        "http://[64:ff9b::a9fe:a9fe]/",
        "http://[64:ff9b::a9fe:1]/",
        "http://[64:ff9b::1]/",
        "http://0.1.2.3/",
        "http://0.0.0.0/",
    ] {
        let said = said_of(egress.fetch(get(denied)));
        assert!(
            said.contains("not one a provider's fetch may reach"),
            "{denied}: {said}"
        );
    }
}

/// A login kind as Claude's and Codex's are declared: one address a setting names, and every other
/// host its token goes to as a fixed one.
fn login_kind(endpoints: Vec<coqui_acp_api::EndpointSlot>) -> coqui_acp_api::AccountKindInfo {
    let mut info = coqui_acp_api::AccountKindInfo::new("k", "K");
    info.endpoints = endpoints;
    info
}

#[test]
fn every_address_of_a_login_with_several_auth_ones_is_the_accounts_own_when_its_provider_is_trusted()
 {
    use coqui_acp_api::{AUTH, EndpointSlot, MODEL_API};
    let info = login_kind(vec![
        EndpointSlot::new(MODEL_API)
            .key("base_url")
            .default_url("https://api.invalid"),
        EndpointSlot::new(AUTH).default_url("https://sign-in.invalid/authorize"),
        EndpointSlot::new(AUTH).default_url("https://token.invalid/oauth"),
        EndpointSlot::new(AUTH)
            .key("issuer")
            .default_url("https://issuer.invalid"),
    ]);
    let settings = crate::provider_settings::ChosenSettings::from_serde(&serde_json::json!({
        "base_url": "https://mine.invalid",
        "issuer": "https://my-issuer.invalid"
    }))
    .unwrap();
    let chosen = ["https://mine.invalid", "https://my-issuer.invalid"];
    assert_eq!(super::account_addresses(&info, &settings, false), chosen);
    let mut trusted = super::account_addresses(&info, &settings, true);
    trusted.sort();
    assert_eq!(
        trusted,
        [
            "https://api.invalid",
            "https://issuer.invalid",
            "https://mine.invalid",
            "https://my-issuer.invalid",
            "https://sign-in.invalid/authorize",
            "https://token.invalid/oauth",
        ],
        "no slot of a purpose hides another of the same purpose"
    );
}

#[test]
fn a_service_a_login_s_token_goes_to_is_the_accounts_own_only_when_its_provider_is_trusted() {
    use coqui_acp_api::{EndpointSlot, SERVICE};
    let info = login_kind(vec![
        EndpointSlot::new(SERVICE).default_url("https://connectors.invalid"),
    ]);
    let none = crate::provider_settings::ChosenSettings::new();
    assert!(super::account_addresses(&info, &none, false).is_empty());
    assert_eq!(
        super::account_addresses(&info, &none, true),
        ["https://connectors.invalid"]
    );
}

#[test]
fn only_the_settings_a_kind_marks_as_an_address_are_the_accounts_origins() {
    use coqui_acp_api::{AccountKindInfo, EndpointSlot};
    let schema = crate::provider_settings::ChosenSettings::from_serde(&serde_json::json!({
        "type": "object",
        "properties": {
            "base_url": { "type": "string", "format": "uri" },
            "mirror": { "type": "string", "format": "uri" },
            "docs": { "type": "string" },
            "gateway": { "type": "string" },
            "api_key": { "type": "string", "writeOnly": true, "x-sensitive": true }
        }
    }))
    .unwrap();
    let mut info = AccountKindInfo::new("k", "K");
    info.settings = schema.value().clone();
    info.endpoints = vec![
        EndpointSlot::new("model_api")
            .key("gateway")
            .default_url("http://default.invalid"),
    ];
    let settings = crate::provider_settings::ChosenSettings::from_serde(&serde_json::json!({
        "base_url": "http://a.invalid",
        "mirror": "http://b.invalid",
        "docs": "http://not-an-endpoint.invalid",
        "gateway": "http://c.invalid",
        "note": "http://also-not.invalid"
    }))
    .unwrap();
    let mut own = super::account_addresses(&info, &settings, false);
    own.sort();
    assert_eq!(
        own,
        ["http://a.invalid", "http://b.invalid", "http://c.invalid"]
    );
    let with_default = super::account_addresses(&info, &settings, true);
    assert!(with_default.contains(&"http://default.invalid".to_owned()));
}
