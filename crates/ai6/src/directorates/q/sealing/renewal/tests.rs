use std::collections::BTreeSet;
use std::sync::Arc;

use super::*;
use crate::directorates::q::sealing::stations::{PREV_COPY, encode_copy};
use crate::directorates::q::sealing::{
    Marks, PromptKey, Revocation, SealingKey, Signer, SigningKey, StationIdentity, Trust,
    previous_station_certificate, publish_revocation, publish_station_certificate,
    station_certificate, station_subject,
};
use crate::directorates::registry::store::FileRegistry;

const NOW: f64 = 1_790_000_000.0;
const DAY: f64 = 86_400.0;
const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

struct Site {
    _dir: tempfile::TempDir,
    registry: Arc<dyn RegistryBackend>,
    root: SigningKey,
    m: Arc<SigningKey>,
}

/// A Station and the keys its certificate names.
struct Enrolled {
    vault: Vault,
    sealing: String,
    answers: Arc<SigningKey>,
    prompt: Arc<PromptKey>,
}

impl Site {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            registry: Arc::new(FileRegistry::open(dir.path().join("registry"))),
            _dir: dir,
            root: SigningKey::generate(),
            m: Arc::new(SigningKey::generate()),
        }
    }

    /// M's signer, certified until `until`, its certificate where every Station reads it.
    fn signer(&self, until: f64) -> Signer {
        let certificate = Certificate::issue(
            &self.root,
            "m",
            &self.m.public_key(),
            BTreeSet::from([Purpose::StationSealing]),
            1,
            (NOW - 100.0 * DAY, until),
        );
        let copy = SealedCopy {
            key: String::new(),
            sealed: crate::directorates::q::sealing::base64_text(certificate.to_json().as_bytes()),
        };
        self.registry
            .store_sealed(
                "secret-m-certificate",
                &BTreeMap::from([("cert".to_owned(), copy)]),
                "m",
                SealedExpect::Any,
                NOW,
            )
            .unwrap();
        Signer::builder(Arc::clone(&self.m), certificate)
            .term(|| Some(1))
            .build()
    }

    /// Station `name`, known to the Registry, with a root's certificate for `window` that names its
    /// prompt key only when `named`.
    fn enrol(
        &self,
        name: &str,
        signer: Option<Signer>,
        (headquarters, named): (bool, bool),
        window: (f64, f64),
    ) -> Enrolled {
        let key = Arc::new(SealingKey::generate());
        let sealing = key.public_key().to_text();
        let answers = Arc::new(SigningKey::generate());
        let prompt = Arc::new(PromptKey::generate());
        let certificate = if named {
            Certificate::issue_prompt_station(
                &self.root,
                name,
                &sealing,
                &answers.public_key(),
                prompt.public_key(),
                headquarters,
                4,
                window,
            )
        } else {
            Certificate::issue_station(
                &self.root,
                name,
                &sealing,
                &answers.public_key(),
                headquarters,
                4,
                window,
            )
        };
        let held = StationCertificate {
            certificate,
            issuer: None,
        };
        publish_station_certificate(self.registry.as_ref(), &held, name, NOW).unwrap();
        self.registry.check_in(name, Default::default()).unwrap();
        let builder = Vault::builder(self.registry.clone(), name, key)
            .trust(
                Trust::builder(vec![self.root.public_key()])
                    .revocation_refresh(0.0)
                    .build(),
            )
            .marks(Arc::new(Marks::in_memory()))
            .clock(|| NOW)
            .identity(StationIdentity::new(Arc::clone(&answers), None).prompt(Arc::clone(&prompt)));
        let vault = match signer {
            Some(signer) => builder.signer(signer).build(),
            None => builder.build(),
        };
        Enrolled {
            vault,
            sealing,
            answers,
            prompt,
        }
    }

    fn certificate(&self, station: &str) -> Certificate {
        station_certificate(self.registry.as_ref(), station)
            .unwrap()
            .unwrap()
            .certificate
    }

    fn copies(&self, station: &str) -> BTreeMap<String, SealedCopy> {
        self.registry
            .sealed_value(&format!("{STATION_PREFIX}{station}"))
            .unwrap()
            .unwrap()
            .copies
    }
}

#[test]
fn a_station_with_m_s_key_renews_its_own_certificate_that_names_no_prompt_key() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let window = (NOW - DAY, NOW + 30.0 * DAY);
    let own = site.enrol("hq", Some(signer), (true, false), window);
    let standing = own.vault.certificate_standing(WEEK, NOW);
    let due = standing.due.expect("due");
    assert_eq!(due.serial, 4);
    assert!(due.why.contains("does not name its prompt key"), "{due:?}");
    assert_eq!(standing.unmended, None);

    assert_eq!(own.vault.renew_station("hq", NOW).unwrap(), 5);
    let taken = own.vault.own_certificate(NOW).unwrap().certificate;
    assert_eq!(taken.serial, 5);
    assert_eq!(taken.prompt, Some(own.prompt.public_key().to_base64url()));
    assert!(taken.purposes.contains(&Purpose::Headquarters));
    assert!(own.vault.prompt_parts(NOW).is_ok());
    let previous = previous_station_certificate(site.registry.as_ref(), "hq").unwrap();
    assert_eq!(previous.unwrap().certificate.serial, 4);
    assert_eq!(
        own.vault.certificate_standing(WEEK, NOW),
        CertificateStanding::default()
    );
}

#[test]
fn a_certificate_near_its_end_is_due_once_and_only_where_m_s_key_holds_longer() {
    let site = Site::new();
    let window = (NOW - 29.0 * DAY, NOW + DAY);
    let ends = moment(NOW + DAY);
    let signer = site.signer(NOW + 10.0 * DAY);
    let own = site.enrol("hq", Some(signer), (true, true), window);
    let due = own.vault.certificate_standing(WEEK, NOW).due.expect("due");
    assert!(due.why.contains(&ends), "{due:?}");
    assert_eq!(
        own.vault.certificate_standing(Duration::ZERO, NOW).due,
        None,
        "with 0 its end is not looked ahead to"
    );
    own.vault.renew_station("hq", NOW).unwrap();
    let renewed = site.certificate("hq");
    assert_eq!(renewed.not_after, NOW + 10.0 * DAY, "no longer than M's");
    // Near the end of M's own certificate there is nothing to gain by another.
    let later = NOW + 9.0 * DAY;
    assert_eq!(own.vault.certificate_standing(WEEK, later).due, None);
}

#[test]
fn a_station_whose_certificate_ended_is_put_back_in_order_when_asked() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let hq = site.enrol(
        "hq",
        Some(signer),
        (true, true),
        (NOW - DAY, NOW + 30.0 * DAY),
    );
    let ended = (NOW - 31.0 * DAY, NOW - DAY);
    let d = site.enrol("d", None, (false, false), ended);
    assert!(d.vault.own_certificate(NOW).is_err());
    // The Station says so itself, and states its prompt key.
    let due = d.vault.certificate_standing(WEEK, NOW).due.expect("due");
    assert!(due.why.contains(&moment(NOW - DAY)), "{due:?}");
    assert!(
        d.vault.renew_station("d", NOW).is_err(),
        "it has no M's key"
    );

    let mut seen = BTreeMap::new();
    assert!(hq.vault.renew_asked(&mut seen, NOW).unwrap().is_empty());
    ask_station_renewal(site.registry.as_ref(), "d", "m-charge", NOW).unwrap();
    assert!(site.copies("d").contains_key(ASK_COPY));
    let done = hq.vault.renew_asked(&mut seen, NOW).unwrap();
    let [renewed] = done.as_slice() else {
        panic!("{done:?}")
    };
    assert_eq!(
        (renewed.station.as_str(), renewed.by.as_str()),
        ("d", "m-charge")
    );
    assert_eq!(*renewed.outcome.as_ref().unwrap(), 5);

    let taken = d.vault.own_certificate(NOW).unwrap().certificate;
    assert_eq!(taken.sealing.as_deref(), Some(d.sealing.as_str()));
    assert_eq!(taken.key, d.answers.public_key().to_text());
    assert_eq!(taken.prompt, Some(d.prompt.public_key().to_base64url()));
    assert!(!taken.purposes.contains(&Purpose::Headquarters));
    assert_eq!(taken.not_after, NOW + 30.0 * DAY, "as long a life");
    assert!(!site.copies("d").contains_key(ASK_COPY), "asked for once");
    assert!(hq.vault.renew_asked(&mut seen, NOW).unwrap().is_empty());
}

#[test]
fn a_revoked_or_unknown_station_gets_no_new_certificate_and_is_not_asked_for_again() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let window = (NOW - DAY, NOW + 30.0 * DAY);
    let hq = site.enrol("hq", Some(signer), (true, true), window);
    let _d = site.enrol("d", None, (false, true), window);
    let unknown = ask_station_renewal(site.registry.as_ref(), "nobody", "m-charge", NOW);
    assert!(matches!(unknown, Err(VaultError::Uncertified(..))));

    let revoked = Revocation::issue(&site.root, &station_subject("d"), 4, NOW);
    publish_revocation(site.registry.as_ref(), &revoked, "root", NOW).unwrap();
    ask_station_renewal(site.registry.as_ref(), "d", "m-charge", NOW).unwrap();
    let mut seen = BTreeMap::new();
    let done = hq.vault.renew_asked(&mut seen, NOW).unwrap();
    let why = done[0].outcome.as_ref().unwrap_err().to_string();
    assert!(why.contains("revoked"), "{why}");
    assert_eq!(site.certificate("d").serial, 4);
    assert!(!site.copies("d").contains_key(ASK_COPY));
    assert!(hq.vault.renew_asked(&mut seen, NOW).unwrap().is_empty());
}

#[test]
fn a_certificate_from_before_a_revoked_one_is_not_renewed() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let window = (NOW - DAY, NOW + 30.0 * DAY);
    let hq = site.enrol("hq", Some(signer), (true, true), window);
    let _d = site.enrol("d", None, (false, true), window);
    let first = site.copies("d");
    assert_eq!(hq.vault.renew_station("d", NOW).unwrap(), 5);
    let revoked = Revocation::issue(&site.root, &station_subject("d"), 5, NOW);
    publish_revocation(site.registry.as_ref(), &revoked, "root", NOW).unwrap();
    // The Station puts back what it had before.
    let name = format!("{STATION_PREFIX}d");
    site.registry
        .store_sealed(&name, &first, "d", SealedExpect::Any, NOW)
        .unwrap();
    let why = hq.vault.renew_station("d", NOW).unwrap_err().to_string();
    assert!(why.contains("serial 5 is revoked"), "{why}");
    assert_eq!(site.certificate("d").serial, 4);
}

#[test]
fn a_station_whose_earlier_serial_is_revoked_is_renewed() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let window = (NOW - DAY, NOW + 30.0 * DAY);
    let hq = site.enrol("hq", Some(signer), (true, true), window);
    let _d = site.enrol("d", None, (false, true), window);
    let revoked = Revocation::issue(&site.root, &station_subject("d"), 3, NOW);
    publish_revocation(site.registry.as_ref(), &revoked, "root", NOW).unwrap();
    assert_eq!(hq.vault.renew_station("d", NOW).unwrap(), 5);
}

#[test]
fn a_previous_certificate_nobody_signed_does_not_raise_the_serial() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let window = (NOW - DAY, NOW + 30.0 * DAY);
    let hq = site.enrol("hq", Some(signer), (true, true), window);
    let _d = site.enrol("d", None, (false, true), window);
    let mut forged = site.certificate("d");
    forged.serial = u64::MAX;
    let forged = StationCertificate {
        certificate: forged,
        issuer: None,
    };
    let mut copies = site.copies("d");
    copies.insert(PREV_COPY.to_owned(), encode_copy(&forged));
    let name = format!("{STATION_PREFIX}d");
    site.registry
        .store_sealed(&name, &copies, "someone", SealedExpect::Any, NOW)
        .unwrap();
    assert_eq!(hq.vault.renew_station("d", NOW).unwrap(), 5);
}

#[test]
fn a_prompt_key_the_station_did_not_sign_is_not_certified() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let window = (NOW - DAY, NOW + 30.0 * DAY);
    let hq = site.enrol("hq", Some(signer), (true, true), window);
    let _d = site.enrol("d", None, (false, false), window);
    let mut copies = site.copies("d");
    let named = PromptKey::generate().public_key().to_base64url();
    let another = SigningKey::generate();
    copies.insert(
        PROMPT_COPY.to_owned(),
        SealedCopy {
            sealed: sign_statement(&another, &prompt_message("d", &named)),
            key: named,
        },
    );
    let name = format!("{STATION_PREFIX}d");
    site.registry
        .store_sealed(&name, &copies, "someone", SealedExpect::Any, NOW)
        .unwrap();
    hq.vault.renew_station("d", NOW).unwrap();
    let renewed = site.certificate("d");
    assert_eq!((renewed.serial, renewed.prompt), (5, None));
}

/// The keys Station `station` would print, new ones.
fn printed_keys(station: &str) -> crate::directorates::q::sealing::StationKeys {
    crate::directorates::q::sealing::StationKeys {
        station: station.to_owned(),
        sealing: SealingKey::generate().public_key().to_text(),
        signing: SigningKey::generate().public_key().to_text(),
        prompt: PromptKey::generate().public_key().to_text(),
    }
}

#[test]
fn a_new_station_s_serial_follows_its_last_certificate_and_no_forged_one() {
    let site = Site::new();
    let signer = site.signer(NOW + 90.0 * DAY);
    let window = (NOW - DAY, NOW + 30.0 * DAY);
    let hq = site.enrol("hq", Some(signer), (true, true), window);
    let serial = |station: &str| {
        let keys = printed_keys(station);
        let made = hq.vault.certify_new_station(&keys, false, NOW).unwrap();
        made.certificate.serial
    };
    assert_eq!(serial("new"), 1);
    // One whose certificate was revoked and whose record is gone.
    let revoked = Revocation::issue(&site.root, &station_subject("gone"), 7, NOW);
    publish_revocation(site.registry.as_ref(), &revoked, "root", NOW).unwrap();
    assert_eq!(serial("gone"), 8);
    let _d = site.enrol("d", None, (false, true), window);
    assert_eq!(serial("d"), 5);
    let mut forged = site.certificate("d");
    forged.serial = u64::MAX;
    let forged = StationCertificate {
        certificate: forged,
        issuer: None,
    };
    publish_station_certificate(site.registry.as_ref(), &forged, "someone", NOW).unwrap();
    assert_eq!(serial("d"), 1);
}
