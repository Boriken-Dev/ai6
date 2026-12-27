// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Stand-ins for the tests of the host and of the script providers that use it: a loopback server that records what
//! it is asked and answers what it is told, the audit log, and a lease of one secret.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use guatiao::library::ProviderError;
use guatiao::{Alloc, FromValue, Secret, Status, ToValue, Value};

use super::HostAudit;
use crate::directorates::q::secret_kind::{
    SecretAsk, SecretKeeper, SecretProvider, SecretProviderOffers, SecretRead,
};
use crate::directorates::q::{LoadoutCatalog, SecretBroker, SecretLease, SecretLeaseRequest};
use crate::directorates::registry::store::AuditRecord;

/// What a [`Standin`] answers.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
    /// Seconds to wait before answering.
    pub(crate) delay: Option<Duration>,
}

impl Reply {
    pub(crate) fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
            delay: None,
        }
    }

    pub(crate) fn redirect(to: &str) -> Self {
        Self {
            status: 302,
            headers: vec![("Location".to_owned(), to.to_owned())],
            body: Vec::new(),
            delay: None,
        }
    }

    pub(crate) fn after(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self
    }
}

/// A loopback HTTP server on an ephemeral port. Every request it gets (the head and the body) is kept in `seen`.
///
/// A `CONNECT` is answered `200` and the request that follows on the same connection is the one `answer` is asked
/// about, which is how an HTTP proxy is asked for a tunnel: both are kept.
pub(crate) struct Standin {
    /// `http://127.0.0.1:PORT`.
    pub(crate) address: String,
    pub(crate) seen: Arc<Mutex<Vec<String>>>,
}

/// Reads one request off `stream`: its head, and its body when it has a `Content-Length`.
fn read_request(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 2048];
    let (head, mut body) = loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..read]);
        if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break (
                String::from_utf8_lossy(&raw[..end]).into_owned(),
                raw[end + 4..].to_vec(),
            );
        }
    };
    let wanted = head
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .and_then(|length| length.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    while body.len() < wanted {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Some((head, body))
}

impl Standin {
    /// A server that answers each request with `answer(head)`, `head` being its request line and headers.
    pub(crate) fn start(answer: impl Fn(&str) -> Reply + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let address = format!("http://{}", listener.local_addr().expect("bound"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                // A tunnel is asked for first, and the request inside it follows.
                while let Some((head, body)) = read_request(&mut stream) {
                    kept.lock()
                        .unwrap()
                        .push(format!("{head}\n\n{}", String::from_utf8_lossy(&body)));
                    if head.starts_with("CONNECT ") {
                        let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                        continue;
                    }
                    let reply = answer(&head);
                    if let Some(delay) = reply.delay {
                        std::thread::sleep(delay);
                    }
                    let mut out = format!("HTTP/1.1 {} Stand-in\r\n", reply.status);
                    for (name, value) in &reply.headers {
                        out.push_str(&format!("{name}: {value}\r\n"));
                    }
                    out.push_str(&format!(
                        "Content-Length: {}\r\nConnection: close\r\n\r\n",
                        reply.body.len()
                    ));
                    let _ = stream.write_all(out.as_bytes());
                    let _ = stream.write_all(&reply.body);
                    let _ = stream.flush();
                    break;
                }
            }
        });
        Self { address, seen }
    }

    /// The requests kept so far, each as its head and its body.
    pub(crate) fn requests(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// An audit that keeps what it is given, and the records it keeps.
pub(crate) fn audit_log() -> (HostAudit, Arc<Mutex<Vec<AuditRecord>>>) {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let into = kept.clone();
    let audit = HostAudit::new(
        "station-test",
        move |record| {
            into.lock().unwrap().push(record.clone());
            Ok(())
        },
        || 1_800_000_000.0,
    );
    (audit, kept)
}

/// An audit whose every write fails.
pub(crate) fn failing_audit() -> HostAudit {
    HostAudit::new(
        "station-test",
        |_| Err(std::io::Error::other("the log is full")),
        || 1_800_000_000.0,
    )
}

/// The value the test secret provider reads for the key `key`.
pub(crate) fn value_of(key: &str) -> String {
    format!("value-of-{key}")
}

struct Reader;

impl SecretProvider for Reader {
    fn read(&self, ask: &Value) -> Result<Value, ProviderError> {
        let ask = SecretAsk::from_value(ask).map_err(|error| {
            ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, &error.to_string())
        })?;
        SecretRead {
            value: Secret::new(value_of(&ask.key)),
            revision: None,
        }
        .to_value_in(Alloc::wiping())
        .map_err(|error| ProviderError::new(Status::GUATIAO_ERR_INTERNAL, &error.to_string()))
    }
}

impl SecretProviderOffers for Reader {}

/// A lease of the secrets `names`, each of which reads [`value_of`] its own name, as a Station's broker would hold it
/// for one call.
pub(crate) fn lease_of(names: &[&str]) -> Arc<SecretLease> {
    let secrets: String = names
        .iter()
        .map(|name| format!("[secret.{name}]\nprovider = 'reader'\n"))
        .collect();
    let list = names
        .iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let catalog = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        &format!("[loadout.007]\nsecrets = [{list}]\n{secrets}"),
    )
    .expect("a valid test loadout");
    let keeper = Arc::new(SecretKeeper::new(Box::new(Reader)).expect("a keeper"));
    let broker = SecretBroker::new(Arc::new(catalog.clone()), move |provider| match provider {
        "reader" => Ok(keeper.clone()),
        other => Err(format!("no provider {other:?}")),
    });
    let loadout = catalog.entry("007").expect("the loadout").clone();
    let request = SecretLeaseRequest::with_ttl("station-test", "call-1", Duration::from_secs(300))
        .expect("a lease request");
    Arc::new(
        broker
            .lease(&loadout, request)
            .expect("the secrets are leased"),
    )
}
