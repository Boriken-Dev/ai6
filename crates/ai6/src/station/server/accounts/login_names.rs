//! Which login an account leads to, as a name every account over that login has.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};

use super::super::provided::{self, Source};
use super::*;
use crate::directorates::q::SecretDefinition;
use crate::directorates::q::secret_kind::REGISTRY_PROVIDER;

/// A digest that names the login `account` of `pool` leads to and tells nothing of it, the same
/// for every account over the login; `secrets` are the catalog's.
///
/// A credential is named by where it is read, never by its value: a secret sealed in the Registry
/// is one login on every Station, any other only on this one, and so is a `config-dir`.
/// `None` where nothing says whose login it is: one kept sealed for each account, a harness's own
/// on whatever host it runs, a credential written in the account's record, or none at all.
pub(super) fn login_of(
    state: &DaemonState,
    secrets: &[SecretDefinition],
    pool: &AccountPool,
    account: &Account,
) -> Option<String> {
    if account.keeps_login_files() {
        return None;
    }
    let place = |name: &str| place_of(&state.station_id, secrets, name);
    let parts: Vec<String> = match account.kind() {
        AccountKind::HarnessLogin => return None,
        AccountKind::ConfigDir => {
            // Without the separators and dots that do not change which directory it is.
            let dir: PathBuf = account.login_dir()?.components().collect();
            vec![
                "dir".to_owned(),
                state.station_id.clone(),
                account.variable(pool.handler()).unwrap_or_default(),
                dir.display().to_string(),
            ]
        }
        AccountKind::Provided => {
            let resolved = provided::resolve(state, pool, account).ok()?;
            let mut places = BTreeSet::new();
            for source in resolved.sources.values() {
                let Source::Secret(name) = source else {
                    return None;
                };
                places.insert(place(name)?);
            }
            if places.is_empty() {
                return None;
            }
            // One key at two addresses is two logins.
            let addresses = resolved.info.endpoints.iter().filter_map(|endpoint| {
                let key = endpoint.key.as_deref()?;
                let address = resolved.settings.get_str(key)?;
                Some(format!("{key}={}", address.trim_end_matches('/')))
            });
            let addresses: BTreeSet<String> = addresses.collect();
            places.into_iter().flatten().chain(addresses).collect()
        }
        _ => place(account.secret_name()?)?,
    };
    let mut digest = Sha256::new();
    for part in &parts {
        digest.update(part.as_bytes());
        digest.update([0]);
    }
    Some(data_encoding::HEXLOWER.encode(&digest.finalize()[..16]))
}

/// Where the secret `name` is read, in words that hold no value: two names of one source are one
/// place, called by the first of them.
fn place_of(station: &str, secrets: &[SecretDefinition], name: &str) -> Option<Vec<String>> {
    let source = secrets
        .iter()
        .find(|secret| secret.name() == name)?
        .source();
    if source.provider == REGISTRY_PROVIDER {
        let scope = source.fields.get_str("scope").unwrap_or_default();
        return Some(vec![
            "registry".to_owned(),
            source.key.clone(),
            scope.to_owned(),
        ]);
    }
    let first = secrets.iter().find(|secret| secret.source() == source)?;
    Some(vec![
        "secret".to_owned(),
        station.to_owned(),
        first.name().to_owned(),
    ])
}
