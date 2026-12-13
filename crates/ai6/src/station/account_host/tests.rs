use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ai6_api::account::{AccountHostContext, HttpRequest};
use guatiao::Status;

use super::testing::{Reply, Standin, audit_log, failing_audit, lease_of, value_of};
use super::{FetchLimits, StationAccountHost};
use crate::bounds::{Limit, TimeLimit};
use crate::directorates::m::theaters::Egress as TheaterEgress;
use crate::directorates::registry::store::{AuditRecord, AuditStore, FileRegistry};

fn limits() -> FetchLimits {
    FetchLimits {
        bytes: Limit::at(1024),
        timeout: TimeLimit::secs(5),
    }
}

fn context() -> AccountHostContext {
    AccountHostContext::new("station-test")
        .operation("op-a")
        .pool("gw")
        .account("gw/k")
}

/// A host for the account `gw/k`, whose record reads the secret `token` as its `api_key`.
fn host(audit: super::HostAudit) -> StationAccountHost {
    StationAccountHost::new(context(), limits(), audit).secrets(
        lease_of(&["token"]),
        BTreeMap::from([("api_key".to_owned(), "token".to_owned())]),
    )
}

fn get(url: &str) -> HttpRequest {
    HttpRequest::new("GET", url)
}

fn status_of<T>(answer: Result<T, guatiao::library::ProviderError>) -> Status {
    answer.err().expect("the lookup was refused").status
}

fn records(kept: &Arc<Mutex<Vec<AuditRecord>>>) -> Vec<AuditRecord> {
    kept.lock().unwrap().clone()
}

#[test]
fn the_context_is_the_one_the_station_filled() {
    let (audit, _) = audit_log();
    let object = host(audit).object();
    let seen = object.context().unwrap();
    assert_eq!(seen, context());
    assert_eq!(seen.operation.as_deref(), Some("op-a"));
}

#[test]
fn a_call_for_the_station_fetches_directly_with_the_accounts_own_key() {
    let usage = Standin::start(|_| Reply::ok(br#"{"used":7}"#.to_vec()));
    let (audit, _) = audit_log();
    let object = host(audit).object();
    let key = object.secret("api_key").unwrap();
    let egress = object.egress("").unwrap();
    let answer = egress
        .fetch(
            get(&format!("{}/usage", usage.address))
                .header("Authorization", format!("Bearer {}", key.expose())),
        )
        .unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, br#"{"used":7}"#);
    let requests = usage.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(requests[0].starts_with("GET /usage "), "{requests:?}");
    assert!(
        requests[0]
            .to_lowercase()
            .contains(&format!("authorization: bearer {}", value_of("token"))),
        "{requests:?}"
    );
}

#[test]
fn a_call_for_a_run_goes_out_through_its_theaters_proxy() {
    let proxy = Standin::start(|_| Reply::ok(b"via the proxy".to_vec()));
    let (audit, _) = audit_log();
    let object = host(audit)
        .in_theater("th-1", TheaterEgress::Proxy(proxy.address.clone()))
        .object();
    assert_eq!(
        object.context().unwrap().egress.as_deref(),
        Some("theater:th-1")
    );
    // The call's own egress is named by "" and by the context's own id.
    for own in ["", "theater:th-1"] {
        let answer = object
            .egress(own)
            .unwrap()
            .fetch(get("http://127.0.0.1:1/usage"))
            .unwrap();
        assert_eq!(answer.body, b"via the proxy");
    }
    // An HTTP proxy is asked for a tunnel to the address, and the request goes through it.
    let requests = proxy.requests();
    assert_eq!(requests.len(), 4, "{requests:?}");
    for pair in requests.chunks(2) {
        assert!(pair[0].starts_with("CONNECT 127.0.0.1:1 "), "{requests:?}");
        assert!(pair[1].starts_with("GET /usage "), "{requests:?}");
    }
}

#[test]
fn another_egress_is_not_found_and_audited() {
    let (audit, kept) = audit_log();
    let object = host(audit)
        .in_theater("th-1", TheaterEgress::Direct)
        .object();
    for other in ["other", "theater:th-2", "op-b", "Theater:th-1"] {
        assert_eq!(
            status_of(object.egress(other)),
            Status::GUATIAO_ERR_NOT_FOUND,
            "{other}"
        );
    }
    let kept = records(&kept);
    assert_eq!(kept.len(), 4);
    for record in &kept {
        assert_eq!(record.action, "account.host.egress.refused");
        assert_eq!(record.resource.as_deref(), Some("pool:gw"));
        assert_eq!(record.operation, "op-a");
    }
    assert_eq!(kept[1].target, "theater:th-2");
}

#[test]
fn a_call_with_no_theater_has_only_the_stations_own_egress() {
    let (audit, kept) = audit_log();
    let object = host(audit).object();
    assert!(object.egress("").is_ok());
    assert_eq!(
        status_of(object.egress("theater:th-1")),
        Status::GUATIAO_ERR_NOT_FOUND
    );
    assert_eq!(records(&kept).len(), 1);
}

#[test]
fn a_secret_the_record_does_not_name_is_not_found_and_audited() {
    let (audit, kept) = audit_log();
    let object = host(audit).object();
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
        assert!(!record.target.is_empty());
    }
    assert_eq!(kept[0].target, "other-accounts-key");
    assert_eq!(kept[2].target, "(blank)");
}

#[test]
fn a_call_with_no_account_secrets_finds_none() {
    let (audit, kept) = audit_log();
    let object =
        StationAccountHost::new(AccountHostContext::new("station-test"), limits(), audit).object();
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
fn a_secret_the_record_names_is_leased_audited_by_name_and_never_recorded() {
    let (audit, kept) = audit_log();
    let object = host(audit).object();
    // By the credential key of the kind, and by the secret's own name.
    for asked in ["api_key", "token"] {
        let secret = object.secret(asked).unwrap();
        assert_eq!(secret.expose(), &value_of("token"), "{asked}");
    }
    let kept = records(&kept);
    assert_eq!(kept.len(), 2);
    for record in &kept {
        assert_eq!(record.action, "account.host.secret");
        assert_eq!(record.resource.as_deref(), Some("pool:gw"));
        assert_eq!(record.operation, "op-a");
        assert_eq!(
            record.target, "token",
            "the secret's name, whatever was asked"
        );
        assert!(
            !format!("{record:?}").contains(&value_of("token")),
            "no value in the record"
        );
    }
}

#[test]
fn a_lookup_that_cannot_be_audited_is_not_answered() {
    let object = host(failing_audit()).object();
    assert_eq!(
        status_of(object.secret("api_key")),
        Status::GUATIAO_ERR_INTERNAL
    );
    // A refusal stays a refusal when its record cannot be written.
    assert_eq!(
        status_of(object.secret("nope")),
        Status::GUATIAO_ERR_NOT_FOUND
    );
}

#[test]
fn a_revoked_lease_answers_no_secret() {
    let (audit, _) = audit_log();
    let lease = lease_of(&["token"]);
    let object = StationAccountHost::new(context(), limits(), audit)
        .secrets(
            lease.clone(),
            BTreeMap::from([("api_key".to_owned(), "token".to_owned())]),
        )
        .object();
    lease.revoke().unwrap();
    assert_eq!(
        status_of(object.secret("api_key")),
        Status::GUATIAO_ERR_INTERNAL
    );
}

#[test]
fn an_isolated_theater_refuses_every_fetch() {
    let standin = Standin::start(|_| Reply::ok(b"reached".to_vec()));
    let (audit, _) = audit_log();
    let object = host(audit)
        .in_theater("th-1", TheaterEgress::Isolated)
        .object();
    let refused = status_of(
        object
            .egress("")
            .unwrap()
            .fetch(get(&format!("{}/usage", standin.address))),
    );
    assert_eq!(refused, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(standin.requests().is_empty(), "nothing went out");
}

#[test]
fn a_redirect_is_handed_back_and_not_followed() {
    let beyond = Standin::start(|_| Reply::ok(b"the redirect was followed".to_vec()));
    let target = format!("{}/elsewhere", beyond.address);
    let first = Standin::start(move |_| Reply::redirect(&target));
    let (audit, _) = audit_log();
    let answer = host(audit)
        .object()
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
    let egress = host(audit).object().egress("").unwrap();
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
    let egress = host(audit).object().egress("").unwrap();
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
    };
    let egress = StationAccountHost::new(context(), unbounded, audit)
        .object()
        .egress("")
        .unwrap();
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
        bytes: Limit::at(1024),
        timeout: TimeLimit::at(Duration::from_millis(300)),
    };
    let egress = StationAccountHost::new(context(), quick, audit)
        .object()
        .egress("")
        .unwrap();
    let started = std::time::Instant::now();
    let failed = status_of(egress.fetch(get(&format!("{}/", slow.address))));
    assert_eq!(failed, Status::GUATIAO_ERR_INTERNAL);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn only_http_and_https_are_fetched() {
    let (audit, _) = audit_log();
    let egress = host(audit).object().egress("").unwrap();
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
    assert_eq!(
        status_of(egress.fetch(HttpRequest::new("NOT A METHOD", "http://127.0.0.1:1/"))),
        Status::GUATIAO_ERR_BAD_VALUE
    );
}

#[test]
fn the_registry_accepts_the_record_of_a_pool_lookup() {
    let root = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::open(root.path()));
    let intake = registry.clone();
    let audit = super::HostAudit::new(
        "station-test",
        move |record| intake.record_audit(record),
        || 1_800_000_000.0,
    );
    let object = host(audit).object();
    object.secret("api_key").unwrap();
    assert_eq!(
        status_of(object.secret("not-mine")),
        Status::GUATIAO_ERR_NOT_FOUND
    );
}

#[test]
fn the_fetch_limits_are_the_settings() {
    let mut settings = crate::station::limits::AccountLimits::default();
    let fetch = FetchLimits::from(&settings);
    assert_eq!(fetch.bytes, Limit::at(1024 * 1024));
    assert_eq!(fetch.timeout, TimeLimit::secs(30));
    settings.host_fetch_bytes = Limit::at(5);
    settings.host_fetch_timeout = TimeLimit::UNBOUNDED;
    let fetch = FetchLimits::from(&settings);
    assert_eq!(
        (fetch.bytes, fetch.timeout),
        (Limit::at(5), TimeLimit::UNBOUNDED)
    );
}

#[test]
fn a_failed_request_through_a_theaters_proxy_does_not_say_where_the_proxy_is() {
    let (audit, _) = audit_log();
    let object = host(audit)
        .in_theater(
            "th-1",
            TheaterEgress::Proxy("http://operator:proxy-pass-9@127.0.0.1:1".to_owned()),
        )
        .object();
    let refused = object
        .egress("")
        .unwrap()
        .fetch(get("http://127.0.0.1:2/usage"))
        .expect_err("nothing listens at the proxy");
    assert_eq!(refused.status, Status::GUATIAO_ERR_INTERNAL);
    let said = refused.message().to_owned();
    assert!(
        !said.contains("proxy-pass-9") && !said.contains("operator") && !said.contains("127.0.0.1"),
        "{said}"
    );
}
