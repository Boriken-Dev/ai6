//! One outbound agent trusts the system's store and a deployment's `ca_file` together: a server
//! signed by an authority only the system's store holds, and one signed by an authority only the
//! `ca_file` holds, both verify through the same agent, and a third authority does not.
//!
//! The system's store is where the platform keeps it; on Linux `SSL_CERT_FILE` names it. This
//! file holds one test, since it sets that variable for its whole process.
#![cfg(all(target_os = "linux", feature = "http"))]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::PrivatePkcs8KeyDer;

/// A new certificate authority: its certificate (DER and PEM) and what it issues with.
struct Authority {
    der: Vec<u8>,
    pem: String,
    issuer: Issuer<'static, KeyPair>,
}

fn authority() -> Authority {
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let certificate = params.self_signed(&key).unwrap();
    Authority {
        der: certificate.der().to_vec(),
        pem: certificate.pem(),
        issuer: Issuer::new(params, key),
    }
}

/// A loopback HTTPS server with a certificate `authority` issued for 127.0.0.1, answering every
/// request 204; its origin.
fn server(authority: &Authority) -> String {
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["127.0.0.1".to_owned()])
        .unwrap()
        .signed_by(&key, &authority.issuer)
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
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let config = Arc::clone(&config);
            thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let connection = rustls::ServerConnection::new(config).unwrap();
                let mut reader = BufReader::new(rustls::StreamOwned::new(connection, stream));
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => return,
                        Ok(_) if line == "\r\n" => break,
                        Ok(_) => {}
                    }
                }
                let stream = reader.get_mut();
                let _ = stream.write_all(
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
            });
        }
    });
    origin
}

#[test]
fn the_system_store_and_the_ca_file_both_verify_through_one_agent() {
    let system = authority();
    let deployment = authority();
    let stranger = authority();
    let store = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(store.path(), &system.pem).unwrap();
    // SAFETY: the only test of this binary, and nothing else runs before these are set.
    unsafe {
        std::env::set_var("SSL_CERT_FILE", store.path());
        std::env::remove_var("SSL_CERT_DIR");
        for proxy in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
            std::env::remove_var(proxy);
        }
    }

    let agent = ai6::http::Network::trusting(std::slice::from_ref(&deployment.der)).agent(
        ureq::config::Config::builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build(),
    );
    let status = |origin: &str| {
        agent
            .get(format!("{origin}/v1/health"))
            .call()
            .map(|response| response.status().as_u16())
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        status(&server(&system)),
        Ok(204),
        "an authority of the system's store verifies beside the ca_file"
    );
    assert_eq!(
        status(&server(&deployment)),
        Ok(204),
        "the ca_file's authority verifies"
    );
    assert!(
        status(&server(&stranger)).is_err(),
        "an authority neither holds does not"
    );
}
