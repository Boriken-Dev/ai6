//! The gateway's TLS trust and the operator's certificate, shared by HTTP and attachments.

use std::str::FromStr;
use std::sync::Arc;

use coqui_sslcontext::{
    ClientCertificates, Identity, IdentityQuery, Pin, Selector, SelectorBuilder, Tls, Trust,
};
use reqwest::Url;
use rustls::ClientConfig;
use rustls::pki_types::CertificateDer;

#[derive(Debug, Clone)]
pub(crate) enum ClientCertificate {
    Auto,
    None,
    Query(IdentityQuery),
}

impl FromStr for ClientCertificate {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        match value {
            "auto" => Ok(Self::Auto),
            "none" => Ok(Self::None),
            "" => Err("client_cert must be auto, none, a thumbprint or a subject query".to_owned()),
            query => {
                let hex: String = query.chars().filter(|&c| c != ':' && c != ' ').collect();
                let builder = IdentityQuery::builder();
                let builder =
                    if matches!(hex.len(), 40 | 64) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                        builder.thumbprint(query)
                    } else {
                        builder.subject(query)
                    };
                Ok(Self::Query(builder.build()))
            }
        }
    }
}

fn ambiguous(candidates: &[Identity]) -> String {
    let names = candidates
        .iter()
        .map(|identity| {
            let info = identity.info();
            let thumbprint: String = info
                .sha1()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!(
                "{} (thumbprint {}, keystore {})",
                crate::plain(info.subject()),
                thumbprint,
                crate::plain(identity.label())
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("several client certificates match: {names}; select one with --client-cert")
}

fn system_selector() -> SelectorBuilder {
    // At this revision system_sources does not forward its PIN source to PKCS#11.
    // Give the discovered module the keystore's own PIN entry explicitly.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut builder = Selector::builder();
        if let Some(source) = coqui_sslcontext::Pkcs11Source::discover(&Default::default()) {
            builder = builder.source(source.pin(Pin::Keystore).build());
        }
        builder
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    Selector::system_builder(Pin::Keystore)
}

fn identities(selection: ClientCertificate) -> Result<ClientCertificates, String> {
    match selection {
        ClientCertificate::None => Ok(ClientCertificates::None),
        ClientCertificate::Auto => {
            // The system selector's browser policies and remembered choices can pick one of
            // several candidates. Only the gateway's CA list and a sole match decide here.
            let selector = system_selector()
                .browser_policy(false)
                .remember(false)
                .chooser(Arc::new(|request, candidates| {
                    if request.authorities().is_empty() {
                        return None;
                    }
                    match candidates.len() {
                        1 => Some(0),
                        _ => {
                            // rustls's resolver can only return a certificate or none.
                            // Exiting here also prevents a request to a gateway whose TLS
                            // accepts clients without a certificate after an ambiguous choice.
                            eprintln!("ai6ctl: {}", ambiguous(candidates));
                            std::process::exit(1);
                        }
                    }
                }))
                .build();
            Ok(ClientCertificates::Selector(Arc::new(selector)))
        }
        ClientCertificate::Query(query) => {
            let candidates: Vec<_> = system_selector()
                .build()
                .find(&query)
                .into_iter()
                .filter(|identity| identity.info().client_auth())
                .collect();
            match candidates.as_slice() {
                [] => Err("no client certificate matches --client-cert".to_owned()),
                [identity] => Ok(ClientCertificates::Identity(identity.clone())),
                _ => Err(ambiguous(&candidates)),
            }
        }
    }
}

pub(crate) fn config(
    server: &Url,
    authorities: Vec<Vec<u8>>,
    selection: ClientCertificate,
) -> Result<Arc<ClientConfig>, String> {
    // The system's roots, and the gateway's own authorities beside them when the operator names
    // some; with none, the operating system verifies.
    let trust = if authorities.is_empty() {
        Trust::System
    } else {
        Trust::Roots(
            rustls_native_certs::load_native_certs()
                .certs
                .into_iter()
                .chain(authorities.into_iter().map(CertificateDer::from))
                .collect(),
        )
    };
    let certificates = if server.scheme() == "https" {
        identities(selection)?
    } else {
        ClientCertificates::None
    };
    let tls = Tls::builder()
        .trust(trust)
        .client_certificates(certificates)
        .alpn([b"http/1.1".to_vec()])
        .build()
        .map_err(|error| format!("could not initialize TLS: {error}"))?;
    tls.client_config(server.host_str().unwrap_or_default())
        .map_err(|error| format!("could not initialize TLS: {error}"))
}
