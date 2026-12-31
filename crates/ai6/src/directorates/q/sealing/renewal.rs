// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! New certificates for Stations that have one: whoever holds M's key signs the same name, keys and
//! purposes again, with the prompt key the Station states, and leaves it where the first one was
//! published. The Station takes the newest of its certificates the next time it looks.
//!
//! What a Station states and what is asked for stand beside the certificate, in the Registry's
//! record of it.

use std::collections::BTreeMap;
use std::time::Duration;

use super::signing::{PublicKey, sign_statement};
use super::stations::{
    COPY, STATION_PREFIX, decode_copy, publish_station_rotation, station_certificate_revision,
};
use super::{
    Certificate, PromptPublicKey, Purpose, StationCertificate, Vault, VaultError, station_subject,
};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::sealed::{SealedCopy, SealedExpect, SealedRecord};
use crate::wire::CertificateDue;
use crate::wire::times::moment;

/// The copy that holds a Station's prompt key, signed with the key it signs its answers with.
pub(super) const PROMPT_COPY: &str = "prompt";
/// The copy that asks for a new certificate; it names who asked.
pub(super) const ASK_COPY: &str = "renew";

fn prompt_message(station: &str, key: &str) -> Vec<u8> {
    format!("ai6-station-prompt-key-v1\0{station}\0{key}").into_bytes()
}

/// How a Station's own certificate stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CertificateStanding {
    /// It is to be renewed, and M's key may do it.
    pub due: Option<CertificateDue>,
    /// It names no prompt key and M's key may not renew it: the command, and who can run it.
    pub unmended: Option<String>,
}

/// A renewal that was asked for and tried.
#[derive(Debug)]
pub struct Renewed {
    /// The Station.
    pub station: String,
    /// Who asked.
    pub by: String,
    /// The new certificate's serial, or why there is none.
    pub outcome: Result<u64, VaultError>,
}

/// Asks whoever holds M's key for a new certificate of `station`, in `by`'s name. One already asked
/// for stays asked for.
///
/// # Errors
///
/// [`VaultError::Uncertified`] for a Station the Registry does not know or that has no certificate
/// to renew; the Registry's.
pub fn ask_station_renewal(
    registry: &dyn RegistryBackend,
    station: &str,
    by: &str,
    now: f64,
) -> Result<(), VaultError> {
    let refused = |why: &str| VaultError::Uncertified(station.to_owned(), why.to_owned());
    if !registry
        .stations(Duration::MAX)
        .map_err(VaultError::Registry)?
        .iter()
        .any(|known| known.station() == station)
    {
        return Err(refused("the Registry knows no such Station"));
    }
    let name = format!("{STATION_PREFIX}{station}");
    let mut last = VaultError::Conflict { held: None };
    for _ in 0..registry.limits().sealed.tries() {
        let record = registry
            .sealed_value(&name)?
            .filter(|record| decode_copy(record, COPY).is_some())
            .ok_or_else(|| refused("the Registry holds no certificate of it to renew"))?;
        if record.copies.contains_key(ASK_COPY) {
            return Ok(());
        }
        let mut copies = record.copies.clone();
        copies.insert(
            ASK_COPY.to_owned(),
            SealedCopy {
                key: by.to_owned(),
                sealed: String::new(),
            },
        );
        let expect = SealedExpect::Revision(record.revision);
        match registry
            .store_sealed(&name, &copies, by, expect, now)
            .map_err(VaultError::from)
        {
            Ok(_) => return Ok(()),
            Err(error @ VaultError::Conflict { .. }) => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}

impl Vault {
    /// How this Station's own certificate stands at `now`. It is to be renewed when it has ended,
    /// names no prompt key though the Station holds one, or ends within `before` (or within half of
    /// its own life, when that is shorter). A Station whose certificate does not name its prompt key
    /// states the key in the Registry, for whoever renews it.
    pub fn certificate_standing(&self, before: Duration, now: f64) -> CertificateStanding {
        let Some(identity) = self.identity.as_ref().filter(|_| self.trust().pins_roots()) else {
            return CertificateStanding::default();
        };
        let held = self.own_certificate(now).ok().or_else(|| {
            let ended = self.renewable_certificate(now).ok()??;
            let certificate = &ended.certificate;
            (!self
                .trust()
                .is_revoked(&certificate.subject, certificate.serial))
            .then_some(ended)
        });
        let Some(held) = held else {
            return CertificateStanding::default();
        };
        let certificate = &held.certificate;
        let unnamed = identity
            .prompt_key()
            .map(|key| key.public_key())
            .filter(|key| certificate.prompt.as_deref() != Some(key.to_base64url().as_str()));
        if let Some(key) = unnamed
            && let Err(error) = self.state_prompt_key(key, now)
        {
            tracing::warn!(%error, "this Station's prompt key was not stated in the Registry");
        }
        let left = held
            .issuer
            .as_ref()
            .map_or(certificate.not_after, |issuer| {
                issuer.not_after.min(certificate.not_after)
            })
            - now;
        let ends = now + left;
        let life = certificate.not_after - certificate.not_before;
        let near = left <= before.as_secs_f64().min(life / 2.0);
        let why = if left <= 0.0 {
            format!("the certificate of this Station ended at {}", moment(ends))
        } else if unnamed.is_some() {
            "the certificate of this Station does not name its prompt key, so no Run here can ask \
             a person for a secret"
                .to_owned()
        } else if near {
            format!("the certificate of this Station ends at {}", moment(ends))
        } else {
            return CertificateStanding::default();
        };
        // One M's key would sign no longer than it holds now is not renewed for its end alone.
        let mends = self.m_certifies_until(now).is_some_and(|until| {
            (unnamed.is_some() && left > 0.0) || until.min(now + life) > ends.max(now)
        });
        if mends {
            CertificateStanding {
                due: Some(CertificateDue {
                    serial: certificate.serial,
                    why,
                }),
                unmended: None,
            }
        } else {
            CertificateStanding {
                due: None,
                unmended: self.unnamed_prompt_key(&held),
            }
        }
    }

    /// Until when M's key certifies Stations, as this Station knows it: with the key itself, or by
    /// the certificate kept beside it in the Registry. `None` when it may not now.
    fn m_certifies_until(&self, now: f64) -> Option<f64> {
        let held = match &self.signer {
            Some(signer) => signer.certificate().clone(),
            None => super::signing::m_certificate(self.registry.as_ref()).ok()??,
        };
        self.trust()
            .certified(&held, Purpose::StationSealing, now)
            .ok()?;
        Some(held.not_after)
    }

    /// Leaves `key` beside this Station's certificate, signed, when it is not there yet.
    fn state_prompt_key(&self, key: &PromptPublicKey, now: f64) -> Result<(), VaultError> {
        let Some(identity) = &self.identity else {
            return Ok(());
        };
        let name = format!("{STATION_PREFIX}{}", self.station);
        let Some(record) = self.registry.sealed_value(&name)? else {
            return Ok(());
        };
        let named = key.to_base64url();
        let stated = SealedCopy {
            sealed: sign_statement(identity.key(), &prompt_message(&self.station, &named)),
            key: named,
        };
        if record.copies.get(PROMPT_COPY) == Some(&stated) {
            return Ok(());
        }
        let mut copies = record.copies.clone();
        copies.insert(PROMPT_COPY.to_owned(), stated);
        let expect = SealedExpect::Revision(record.revision);
        self.registry
            .store_sealed(&name, &copies, &self.station, expect, now)?;
        Ok(())
    }

    /// Signs `station` a new certificate with M's key and publishes it, the one before kept beside
    /// it: the same name, keys and purposes, the prompt key the Station states, as long a life,
    /// within that of M's own certificate. One that has ended is renewed too; a revoked one, or one
    /// from before a revoked one, is not.
    /// Returns the new serial.
    ///
    /// # Errors
    ///
    /// [`VaultError::NoSigner`] without M's key, [`VaultError::Uncertified`] with why it is not
    /// renewed, [`VaultError::Conflict`] when the record changed meanwhile; the Registry's.
    pub fn renew_station(&self, station: &str, now: f64) -> Result<u64, VaultError> {
        let signer = self.signer.as_ref().ok_or(VaultError::NoSigner)?;
        let refused = |why: String| VaultError::Uncertified(station.to_owned(), why);
        let trust = self.trust();
        trust.refresh_revocations(self.registry.as_ref(), now)?;
        trust
            .certified(signer.certificate(), Purpose::StationSealing, now)
            .map_err(|why| refused(format!("M's key may not renew it: {why}")))?;
        let record = self
            .registry
            .sealed_value(&format!("{STATION_PREFIX}{station}"))?;
        let (held, previous, expect) =
            station_certificate_revision(self.registry.as_ref(), station)?;
        let (record, held) = record.zip(held).ok_or_else(|| {
            refused("the Registry holds no certificate of it to renew".to_owned())
        })?;
        let keys = trust
            .certified_station_with(station, &held, false, now, false, true)
            .map_err(refused)?;
        let old = &held.certificate;
        // The Registry's record can be put back to a certificate from before the revoked one.
        if let Some(revoked) = trust.last_revoked(&station_subject(station))
            && revoked >= old.serial
        {
            return Err(refused(format!(
                "its serial {revoked} is revoked, and the certificate held, {}, is from before it",
                old.serial
            )));
        }
        let headquarters = old.purposes.contains(&Purpose::Headquarters);
        let prompt = stated_prompt_key(station, &record, &keys.answers).or(keys.prompt);
        // Anyone can write the one before: it counts only when it is a certificate of this Station.
        let previous = previous.filter(|previous| {
            trust
                .certified_station_with(station, previous, false, now, false, true)
                .is_ok()
        });
        let serial = previous
            .map_or(0, |previous| previous.certificate.serial)
            .max(old.serial)
            .checked_add(1)
            .ok_or_else(|| refused("it has the highest serial there is".to_owned()))?;
        let until = (now + (old.not_after - old.not_before)).min(signer.certificate().not_after);
        let renewed = signer.certify_station(
            (station, &keys.sealing, &keys.answers, prompt.as_ref()),
            headquarters,
            serial,
            (now, until),
        );
        trust
            .certified_station(station, &renewed, headquarters, now)
            .map_err(refused)?;
        publish_station_rotation(
            self.registry.as_ref(),
            &renewed,
            Some(&held),
            expect,
            &self.station,
            now,
        )?;
        Ok(serial)
    }

    /// Renews what was asked for since the last look, whose revisions `seen` keeps. One that cannot
    /// be renewed is no longer asked for. Nothing without M's key.
    ///
    /// # Errors
    ///
    /// The Registry's, reading what is asked for.
    pub fn renew_asked(
        &self,
        seen: &mut BTreeMap<String, u64>,
        now: f64,
    ) -> Result<Vec<Renewed>, VaultError> {
        if self.signer.is_none() {
            return Ok(Vec::new());
        }
        let mut revisions = self
            .registry
            .sealed_revisions()
            .map_err(VaultError::Registry)?;
        revisions.retain(|name, _| name.starts_with(STATION_PREFIX));
        let mut done = Vec::new();
        for (name, revision) in &revisions {
            if seen.get(name) == Some(revision) {
                continue;
            }
            let Some(record) = self.registry.sealed_value(name)? else {
                continue;
            };
            let Some(asked) = record.copies.get(ASK_COPY) else {
                continue;
            };
            let station = name[STATION_PREFIX.len()..].to_owned();
            let outcome = self.renew_station(&station, now);
            if matches!(outcome, Err(VaultError::Conflict { .. })) {
                // Another holder of M's key was first, or the Station wrote: looked at again.
                continue;
            }
            if outcome.is_err() {
                let mut copies = record.copies.clone();
                copies.remove(ASK_COPY);
                let expect = SealedExpect::Revision(record.revision);
                self.registry
                    .store_sealed(name, &copies, &self.station, expect, now)?;
            }
            done.push(Renewed {
                station,
                by: asked.key.clone(),
                outcome,
            });
        }
        *seen = revisions;
        Ok(done)
    }
}

/// The prompt key `station` states in `record`, when `answers`, the key its certificate names,
/// signed it.
fn stated_prompt_key(
    station: &str,
    record: &SealedRecord,
    answers: &PublicKey,
) -> Option<PromptPublicKey> {
    let stated = record.copies.get(PROMPT_COPY)?;
    let signature = super::envelope::unhex(&stated.sealed)?;
    answers
        .verify(&prompt_message(station, &stated.key), &signature)
        .then(|| PromptPublicKey::from_base64url(&stated.key))?
}

impl super::Signer {
    /// Station `station`'s certificate over its sealing key, answers key and prompt key, signed
    /// with this signer's key and carrying this signer's own certificate.
    fn certify_station(
        &self,
        (station, sealing, answers, prompt): (&str, &str, &PublicKey, Option<&PromptPublicKey>),
        headquarters: bool,
        serial: u64,
        window: (f64, f64),
    ) -> StationCertificate {
        StationCertificate {
            certificate: match prompt {
                Some(prompt) => Certificate::issue_prompt_station(
                    self.key(),
                    station,
                    sealing,
                    answers,
                    prompt,
                    headquarters,
                    serial,
                    window,
                ),
                None => Certificate::issue_station(
                    self.key(),
                    station,
                    sealing,
                    answers,
                    headquarters,
                    serial,
                    window,
                ),
            },
            issuer: Some(self.certificate().clone()),
        }
    }
}

#[cfg(test)]
mod tests;
