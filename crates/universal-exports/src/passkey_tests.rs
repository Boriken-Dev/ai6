//! The passkey provider over the Registry's tables: a ceremony one gateway begins is finished by
//! another sharing the Registry, and what the Registry keeps of a passkey is sealed.

#[path = "../tests/passkey_support/mod.rs"]
mod device;

use std::sync::Arc;

use ai6::{
    AccountPut, Accounts, Attempt, Authenticator, Directory, FileRegistry, Lookup, RegistryBackend,
    UnexPasskey, Verdict,
};
use coqui_access::{ChallengeRequest, Challenger};

use crate::FactorSealer;
use device::{Device, ORIGIN};

fn sealer() -> Arc<FactorSealer> {
    Arc::new(FactorSealer::new(Some("a sealing key of enough bytes....."), 8).unwrap())
}

#[allow(clippy::field_reassign_with_default)]
fn settings() -> UnexPasskey {
    let mut settings = UnexPasskey::default();
    settings.enabled = true;
    settings
}

/// Two gateways: each builds its own provider over the one Registry.
fn gateways(
    registry: &Arc<dyn RegistryBackend>,
) -> (
    Arc<coqui_access_passkey::Passkeys>,
    Arc<coqui_access_passkey::Passkeys>,
) {
    let sealer = sealer();
    let build = || crate::passkey_provider(registry, &settings(), ORIGIN, &sealer).unwrap();
    (build(), build())
}

fn challenge_request() -> ChallengeRequest {
    ChallengeRequest {
        method: Some("passkey".to_owned()),
        ..ChallengeRequest::default()
    }
}

async fn ceremony_across_two_gateways(registry: Arc<dyn RegistryBackend>) {
    let (first, second) = gateways(&registry);
    let mut device = Device::new();

    // A registration begun at the first gateway is finished at the second.
    let options = first
        .put(AccountPut {
            name: "id-alice".to_owned(),
            display_name: Some("Alice".to_owned()),
            ..AccountPut::default()
        })
        .unwrap()
        .secret
        .unwrap();
    let answer = device.register(ORIGIN, &options).await.unwrap();
    second
        .put(AccountPut {
            name: "id-alice".to_owned(),
            secret: Some(answer),
            ..AccountPut::default()
        })
        .unwrap();

    // What the Registry keeps of the passkey is sealed.
    let kept = registry.factor_documents("passkey").unwrap();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].1.contains("aes256gcm1:"), "the key is in the clear");

    // A sign-in challenge issued at the first gateway is answered at the second, once.
    let challenge = first.challenge(challenge_request()).unwrap();
    let answer = device
        .authenticate(ORIGIN, &challenge.options)
        .await
        .unwrap();
    let attempt = |challenge: &str, answer: &str| Attempt {
        method: Some("passkey".to_owned()),
        challenge: Some(challenge.to_owned()),
        secret: Some(answer.to_owned()),
        ..Attempt::default()
    };
    let Verdict::Valid(lookup) = second
        .authenticate(attempt(&challenge.challenge, &answer))
        .unwrap()
    else {
        panic!("the second gateway did not find the ceremony the first began");
    };
    let person = second
        .lookup(Lookup {
            by: lookup.by,
            value: lookup.value,
            ..Lookup::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(person.name, "id-alice");
    assert_eq!(
        first
            .authenticate(attempt(&challenge.challenge, &answer))
            .unwrap(),
        Verdict::Unknown,
        "a challenge is taken once, at whichever gateway answers it"
    );
}

/// Two gateways on one file Registry, and two on one SQLite Registry.
#[tokio::test(flavor = "multi_thread")]
async fn a_passkey_ceremony_begun_on_one_gateway_finishes_on_another() {
    let root = crate::controls::tests::CaseDir::new();
    ceremony_across_two_gateways(Arc::new(FileRegistry::open(root.path()))).await;
    #[cfg(feature = "cli")]
    {
        let root = crate::controls::tests::CaseDir::new();
        let path = format!("sqlite:{}", root.path().join("registry.db").display());
        ceremony_across_two_gateways(Arc::new(ai6::SqlRegistry::open(&path).unwrap())).await;
    }
}

#[test]
fn the_settings_name_words_the_provider_knows() {
    let registry: Arc<dyn RegistryBackend> = Arc::new(FileRegistry::open(
        crate::controls::tests::CaseDir::new().path(),
    ));
    let mut refused = settings();
    refused.user_verification = Some("sometimes".to_owned());
    let error =
        crate::passkey_provider(&registry, &refused, ORIGIN, &sealer()).expect_err("a bad word");
    assert!(error.contains("user_verification"), "{error}");
    // Left out, the relying party and its origin are the gateway's own.
    assert!(crate::passkey_provider(&registry, &settings(), ORIGIN, &sealer()).is_ok());
}
