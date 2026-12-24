// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The gateway's link keys: as the text of a secret, and in files only this user can open.

use std::path::Path;

use ai6::directorates::m::provider_secrets::Zeroizing;
use cabuya::auth::{Identity, Method};

/// The key written as PKCS#8 PEM text, which is what a secret holds.
///
/// # Errors
///
/// When the key is of a method this release cannot write.
pub fn identity_text(key: &Identity) -> Result<Zeroizing<String>, cabuya::Error> {
    match key {
        Identity::WebCrypto(secret) => secret.to_pkcs8_pem().map_err(|error| error.to_string()),
        Identity::Noise(secret) => secret.to_pkcs8_pem().map_err(|error| error.to_string()),
        _ => Err("a key of a method this release cannot write".to_owned()),
    }
    .map(|text| Zeroizing::new(text.as_str().to_owned()))
    .map_err(cabuya::Error::Identity)
}

/// The key a secret holds, of `method`: PKCS#8 PEM text of either method's key. A key of another
/// method is refused. The message never quotes the text.
///
/// # Errors
///
/// When the text is no private key, or is one of another method.
pub fn identity_from_text(text: &str, method: Method) -> Result<Identity, cabuya::Error> {
    let found = match coqui_peer_noise::Identity::from_pkcs8_pem(text) {
        Ok(key) => Identity::Noise(key),
        Err(_) => match coqui_peer_webcrypto::Identity::from_pkcs8_pem(text) {
            Ok(key) => Identity::WebCrypto(key),
            Err(_) => {
                return Err(cabuya::Error::Identity(
                    "the secret holds no private key of either method".to_owned(),
                ));
            }
        },
    };
    found.of_method(method)
}

/// The link key at `path`, a new one of `method` written there when there is none, with no access
/// but this user's: the library's own write leaves a file on Windows with its directory's access
/// list. The directory is made when it is missing. A key of another method is refused, never
/// replaced.
///
/// # Errors
///
/// As [`Identity::open_or_create`].
pub(crate) fn open_link_key(path: &Path, method: Method) -> Result<Identity, cabuya::Error> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            cabuya::Error::Identity(format!("the key file's directory cannot be made: {error}"))
        })?;
    }
    ai6::private_file::open_or_create(
        path,
        || {
            Identity::read(path)?
                .map(|found| found.of_method(method))
                .transpose()
        },
        || {
            let key = Identity::generate(method)?;
            let text = identity_text(&key)?;
            Ok((key, text))
        },
        |error| cabuya::Error::Identity(format!("the key file cannot be written: {error}")),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn a_new_link_key_is_private_and_the_same_key_opens_again() {
        let dir = crate::controls::tests::CaseDir::new();
        let path = dir.path().join("keys").join("link-identity");
        let made = open_link_key(&path, Method::Noise).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            open_link_key(&path, Method::Noise).unwrap().peer_id(),
            made.peer_id()
        );
    }

    #[test]
    fn a_key_of_another_method_is_refused_and_kept() {
        let dir = crate::controls::tests::CaseDir::new();
        let path = dir.path().join("link-identity");
        let made = open_link_key(&path, Method::Noise).unwrap();
        assert!(open_link_key(&path, Method::WebCrypto).is_err());
        assert_eq!(
            open_link_key(&path, Method::Noise).unwrap().peer_id(),
            made.peer_id()
        );
    }
}
