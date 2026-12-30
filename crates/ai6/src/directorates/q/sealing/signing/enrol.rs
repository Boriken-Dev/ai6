//! Certifying a new Station's keys with M's key, as `ai6 secret-trust certify-station` does with M's key in a file.

use super::super::{SealingPublicKey, Vault, stations::station_certificate};
use super::{Certificate, PromptPublicKey, PublicKey, Purpose, StationCertificate};

/// Seconds a certificate made here holds, at most: M's own ends it earlier.
const LIFE: f64 = 90.0 * 86_400.0;

/// The keys a Station made for itself, as `ai6 secret-trust station-keys` prints them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StationKeys {
    pub station: String,
    pub sealing: String,
    pub signing: String,
    pub prompt: String,
}

impl StationKeys {
    /// Reads what `station-keys` printed: a name, a tab and a value a line.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let value = |name: &str| {
            text.lines()
                .filter_map(|line| line.split_once('\t'))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.trim().to_owned())
        };
        Some(Self {
            station: value("station")?,
            sealing: value("sealing-key")?,
            signing: value("signing-key")?,
            prompt: value("prompt-key")?,
        })
    }
}

impl Vault {
    /// Certifies `keys` with M's key from `now`, Headquarters-eligible when `headquarters`, under the serial after the one
    /// the Registry holds for that Station.
    ///
    /// # Errors
    ///
    /// This Station holds no key of M's that may certify a Station, a key is not one, or the Registry's.
    pub(crate) fn certify_new_station(
        &self,
        keys: &StationKeys,
        headquarters: bool,
        now: f64,
    ) -> Result<StationCertificate, String> {
        let signer = self
            .signer
            .as_ref()
            .filter(|signer| {
                signer
                    .certificate
                    .purposes
                    .contains(&Purpose::StationSealing)
            })
            .ok_or("this Headquarters holds no key of M's certified for station-sealing")?;
        if SealingPublicKey::parse(&keys.sealing).is_none() {
            return Err("the host's sealing key is no sealing key".to_owned());
        }
        let answers =
            PublicKey::parse(&keys.signing).ok_or("the host's signing key is no ed25519 key")?;
        let prompt =
            PromptPublicKey::parse(&keys.prompt).ok_or("the host's prompt key is no p256 key")?;
        let serial = station_certificate(self.registry(), &keys.station)
            .map_err(|error| error.to_string())?
            .map_or(1, |held| held.certificate.serial.saturating_add(1));
        let until = (now + LIFE).min(signer.certificate.not_after);
        if until <= now {
            return Err("the certificate of M's key has ended: renew it first".to_owned());
        }
        Ok(StationCertificate {
            certificate: Certificate::issue_prompt_station(
                &signer.key,
                &keys.station,
                &keys.sealing,
                &answers,
                &prompt,
                headquarters,
                serial,
                (now, until),
            ),
            issuer: Some(signer.certificate.clone()),
        })
    }
}
