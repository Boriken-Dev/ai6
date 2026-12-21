//! `ai6ctl run secret-prompts answer RUN`: this machine is the person's device for a Run's secret
//! prompts. It holds a P-256 device key, gets the gateway's certificate for it, claims the Run, and
//! answers each prompt: a requested value is typed at the terminal without echo, sealed to the
//! key only the Station holds for that request, and signed; a shown value is opened and printed.
//!
//! A value is read from the terminal, never from an argument or the environment, and is held in
//! memory only until it is sealed. What the gateway and the Registry carry is ciphertext.

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ai6::wire::secret_prompts::{
    AcpMessage, AnswerRequest, ClaimRequest, DeviceChainDocument, DeviceNonce, DeviceRequest,
    PromptKind, PromptView, PromptsView, device_proof_message, p256_spki, prompt_answer_message,
};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use coqui_acp::FieldKind;
use coqui_acp::secret::{
    DEFAULT_LIFETIME, Form, IdentityId, Limits, Method, Prover, Receiver, RequestParams,
    RequestReply, Sealed, ShowDeliver, ShowDone, ShowOpen, ShowOpened, Verifier,
};
use reqwest::{Client, Method as Http, Url};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

use crate::access::exchange_typed;
use crate::plain;

/// The person's device: a P-256 key kept in a file only its owner can read.
pub(crate) struct Device {
    pair: EcdsaKeyPair,
    spki: Vec<u8>,
}

impl Device {
    /// The key in `path`, made there when the file is not.
    ///
    /// # Errors
    ///
    /// The words to report: the file cannot be read or made, or holds no key.
    pub(crate) fn open_or_create(path: &Path) -> Result<Self, String> {
        let rng = SystemRandom::new();
        let pkcs8 = match std::fs::read_to_string(path) {
            Ok(text) => {
                ai6::private_file::tighten(path)
                    .map_err(|error| format!("{}: {}", path.display(), error.kind()))?;
                URL_SAFE_NO_PAD
                    .decode(text.trim())
                    .map_err(|_| format!("{} holds no device key", path.display()))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let made = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
                    .map_err(|_| "no key could be made".to_owned())?;
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|error| format!("{}: {}", parent.display(), error.kind()))?;
                }
                ai6::private_file::create_new(
                    path,
                    format!("{}\n", URL_SAFE_NO_PAD.encode(made.as_ref())).as_bytes(),
                )
                .map_err(|error| format!("{}: {}", path.display(), error.kind()))?;
                made.as_ref().to_vec()
            }
            Err(error) => return Err(format!("{}: {}", path.display(), error.kind())),
        };
        Self::from_pkcs8(&pkcs8, &rng)
    }

    fn from_pkcs8(pkcs8: &[u8], rng: &SystemRandom) -> Result<Self, String> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8, rng)
            .map_err(|_| "the device key is not a P-256 key".to_owned())?;
        let point: [u8; 65] = pair
            .public_key()
            .as_ref()
            .try_into()
            .map_err(|_| "the device key is not a P-256 key".to_owned())?;
        Ok(Self {
            spki: p256_spki(&point),
            pair,
        })
    }

    /// A fresh key held in memory, for a test.
    #[cfg(test)]
    pub(crate) fn generate() -> Self {
        let rng = SystemRandom::new();
        let made = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        Self::from_pkcs8(made.as_ref(), &rng).unwrap()
    }

    /// The key as a SubjectPublicKeyInfo.
    pub(crate) fn spki(&self) -> &[u8] {
        &self.spki
    }

    fn sign(&self, message: &[u8]) -> Result<[u8; 64], String> {
        let signature = self
            .pair
            .sign(&SystemRandom::new(), message)
            .map_err(|_| "the device key could not sign".to_owned())?;
        signature
            .as_ref()
            .try_into()
            .map_err(|_| "the device key made no 64-byte signature".to_owned())
    }

    fn prover(self: &std::sync::Arc<Self>) -> Result<Prover, String> {
        let signer = std::sync::Arc::clone(self);
        Prover::signing(self.spki.clone(), move |message| {
            signer
                .sign(message)
                .map_err(|_| coqui_acp::secret::Error::Key("the device key cannot sign"))
        })
        .map_err(|error| error.to_string())
    }
}

/// Local key operations for a desktop frontend. Signatures and public keys are binary on stdout;
/// the message to sign comes from stdin. No gateway credentials or private key leave this process.
pub(crate) fn device_key(path: &Path, sign: bool) -> Result<(), String> {
    let message = if sign {
        let mut message = Vec::new();
        std::io::stdin()
            .read_to_end(&mut message)
            .map_err(|_| "could not read the message")?;
        Some(message)
    } else {
        None
    };
    let value = device_response(path, message.as_deref())?;
    std::io::stdout()
        .write_all(&value)
        .map_err(|_| "could not write the device response".to_owned())
}

/// The device's SubjectPublicKeyInfo (91 bytes), or with a `message` its 64-byte signature of it.
fn device_response(path: &Path, message: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let device = Device::open_or_create(path)?;
    Ok(match message {
        Some(message) => device.sign(message)?.to_vec(),
        None => device.spki().to_vec(),
    })
}

/// Where a typed value comes from: the terminal, or a test.
pub(crate) trait Typing {
    /// A value that is not secret.
    fn plain(&mut self, name: &str, title: &str) -> Result<String, String>;
    /// A secret, which is not echoed or kept.
    fn secret(&mut self, name: &str, title: &str) -> Result<String, String>;
    /// Shows what the Agent says and the values shown to the person.
    fn show(&mut self, line: &str);
}

/// The terminal: a secret is read with no echo.
pub(crate) struct Terminal;

impl Typing for Terminal {
    fn plain(&mut self, name: &str, title: &str) -> Result<String, String> {
        eprint!("{} ({}): ", plain(title), plain(name));
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|_| "could not read standard input".to_owned())?;
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }

    fn secret(&mut self, name: &str, title: &str) -> Result<String, String> {
        rpassword::prompt_password(format!("{} ({}, not shown): ", plain(title), plain(name)))
            .map_err(|_| "could not read the value from the terminal".to_owned())
    }

    fn show(&mut self, line: &str) {
        println!("{line}");
    }
}

/// What this device trusts and answers as.
pub(crate) struct Answerer {
    pub(crate) device: std::sync::Arc<Device>,
    /// The prompt keys of the Stations this person trusts, as `ai6 secret-trust station-keys`
    /// prints them (`p256:` and unpadded base64url). A prompt from another key is refused.
    pub(crate) stations: Vec<Vec<u8>>,
}

/// Parses a `p256:` key as `ai6 secret-trust station-keys` prints it.
///
/// # Errors
///
/// The words to report when the text is no such key.
pub(crate) fn parse_station_key(text: &str) -> Result<Vec<u8>, String> {
    let body = text
        .strip_prefix("p256:")
        .ok_or("a Station key is `p256:` and an unpadded base64url key")?;
    let spki = URL_SAFE_NO_PAD
        .decode(body)
        .map_err(|_| "a Station key is `p256:` and an unpadded base64url key".to_owned())?;
    if spki.len() != 91 {
        return Err("a Station key is a 91-byte P-256 SubjectPublicKeyInfo".to_owned());
    }
    Ok(spki)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// A plain value as its question's kind takes it, in the answer's JSON.
#[derive(serde::Serialize)]
#[serde(untagged)]
enum Plain {
    Integer(i64),
    Number(f64),
    Boolean(bool),
    Text(String),
}

/// What `text` typed at the terminal is, by the kind its question says it takes; text that does
/// not read as that kind stays text, for the Agent's side to refuse.
fn typed(kind: &FieldKind, text: String) -> Plain {
    match kind {
        FieldKind::Integer { .. } => text
            .trim()
            .parse()
            .map_or(Plain::Text(text), Plain::Integer),
        FieldKind::Number { .. } => text.trim().parse().map_or(Plain::Text(text), Plain::Number),
        FieldKind::Boolean { .. } => {
            Plain::Boolean(matches!(text.trim(), "true" | "yes" | "y" | "1"))
        }
        _ => Plain::Text(text),
    }
}

/// The part of a Station's certificate a device pins: the prompt key it names.
#[derive(serde::Deserialize)]
struct CertificateKeys {
    certificate: PromptKeyOf,
}

#[derive(serde::Deserialize)]
struct PromptKeyOf {
    prompt: String,
}

impl Answerer {
    fn trusted(&self, prompt: &PromptView) -> Result<(IdentityId, Verifier), String> {
        let prompt_key = serde_json::from_str::<CertificateKeys>(prompt.certificate.as_str())
            .map(|keys| keys.certificate.prompt)
            .map_err(|_| "the prompt's Station certificate names no prompt key")?;
        let spki = parse_station_key(&prompt_key)?;
        if !self.stations.contains(&spki) {
            return Err(format!(
                "the Station's prompt key {} is not one you trust: add it with --station-key",
                plain(&prompt_key)
            ));
        }
        let verifier = Verifier::builder(self.device.prover()?.id())
            .trust_spki(&spki)
            .build();
        Ok((IdentityId::of(&spki), verifier))
    }

    /// The answer to one prompt: the JSON text of the reply and nothing else.
    ///
    /// # Errors
    ///
    /// The words to report: the Station is not trusted, the message is malformed, or nothing was
    /// typed.
    pub(crate) fn answer(
        &self,
        prompt: &PromptView,
        typing: &mut dyn Typing,
        opened: &mut BTreeMap<String, (Receiver, String)>,
    ) -> Result<String, String> {
        let (station, verifier) = self.trusted(prompt)?;
        // typed-boundary: free-form a message in coqui-acp's secret protocol, read by the crate's own `from_value`
        let message: serde_json::Value = serde_json::from_str(prompt.message.as_str())
            .map_err(|_| "the prompt's message is not JSON".to_owned())?;
        let prover = self.device.prover()?;
        match prompt.kind {
            PromptKind::Request => {
                let params = RequestParams::from_value(&message).map_err(|e| e.to_string())?;
                let form = Form::parse_text(&params.context.schema, &Limits::new())
                    .map_err(|e| e.to_string())?;
                typing.show(&format!(
                    "The Agent asks: {}",
                    plain(&params.context.message)
                ));
                let collector = verifier
                    .collector(
                        &station,
                        Method::Request,
                        &params.context,
                        &params.recipient,
                        now(),
                    )
                    .map_err(|e| e.to_string())?;
                let mut plain_values: BTreeMap<&str, Plain> = BTreeMap::new();
                let mut sealed: BTreeMap<String, Sealed> = BTreeMap::new();
                for field in &form.fields {
                    let name = field.field.name.as_str();
                    let title = field.field.title.as_deref().unwrap_or(name);
                    if field.secret {
                        let value = zeroize::Zeroizing::new(typing.secret(name, title)?);
                        sealed.insert(
                            name.to_owned(),
                            collector.seal(name, &value).map_err(|e| e.to_string())?,
                        );
                    } else {
                        let text = typing.plain(name, title)?;
                        plain_values.insert(name, typed(&field.field.kind, text));
                    }
                }
                let plain_text = serde_json::to_string(&plain_values).map_err(|e| e.to_string())?;
                let auth = collector
                    .authenticate(&prover, &plain_text, &sealed, now(), DEFAULT_LIFETIME)
                    .map_err(|e| e.to_string())?;
                Ok(RequestReply::Accept {
                    plain: plain_text,
                    sealed,
                    auth,
                }
                .to_value()
                .to_string())
            }
            PromptKind::ShowOpen => {
                let open = ShowOpen::from_value(&message).map_err(|e| e.to_string())?;
                let receiver = Receiver::new(
                    Method::Show,
                    &open.context,
                    &Limits::new(),
                    &prover,
                    &station,
                    now(),
                    DEFAULT_LIFETIME,
                )
                .map_err(|e| e.to_string())?;
                let recipient = receiver.recipient().clone();
                typing.show(&format!(
                    "The Agent will show: {}",
                    plain(&open.context.message)
                ));
                opened.insert(
                    open.context.request_id.clone(),
                    (receiver, open.context.values.clone().unwrap_or_default()),
                );
                Ok(ShowOpened::Ready(recipient).to_value().to_string())
            }
            PromptKind::ShowDeliver => {
                let deliver = ShowDeliver::from_value(&message).map_err(|e| e.to_string())?;
                let (receiver, plain_text) = opened
                    .remove(&deliver.request_id)
                    .ok_or("no opening of this show is waiting")?;
                let values = receiver
                    .open_values(
                        &verifier,
                        &station,
                        &plain_text,
                        &deliver.sealed,
                        &deliver.auth,
                        now(),
                    )
                    .map_err(|e| e.to_string())?;
                for (name, value) in &values.secrets {
                    typing.show(&format!("{}: {}", plain(name), value.expose_str()));
                }
                Ok(ShowDone::Shown.to_value().to_string())
            }
            _ => Err("this prompt asks for something this ai6ctl does not know".to_owned()),
        }
    }

    /// The body that posts `text` as the answer to `prompt` of `run`, signed by the device.
    ///
    /// # Errors
    ///
    /// The words to report.
    pub(crate) fn signed(
        &self,
        run: &str,
        prompt: &PromptView,
        text: String,
    ) -> Result<AnswerRequest, String> {
        let signature = self.device.sign(&prompt_answer_message(
            run,
            &prompt.request_id,
            prompt.generation,
            &text,
        ))?;
        Ok(AnswerRequest {
            answer: AcpMessage::from_text(text).map_err(|e| e.to_string())?,
            signature: URL_SAFE_NO_PAD.encode(signature),
        })
    }
}

fn path(server: &Url, segments: &[&str]) -> Result<Url, String> {
    let mut url = server.clone();
    url.path_segments_mut()
        .map_err(|_| "Universal Exports URL cannot contain path segments".to_owned())?
        .extend(segments);
    Ok(url)
}

/// The default place of the device key: `ai6ctl/device.key` in the user's configuration directory.
#[must_use]
pub(crate) fn default_device_key() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    };
    base.map(|base| base.join("ai6ctl").join("device.key"))
}

/// Everything `answer` is told.
pub(crate) struct AnswerArgs {
    pub(crate) answerer: Answerer,
    pub(crate) person: String,
    pub(crate) gateway_key: String,
    /// Seconds between reads of the Run's prompts.
    pub(crate) poll: f64,
    /// Answer what waits now and return, instead of staying until the Run ends.
    pub(crate) once: bool,
}

/// Gets the gateway's certificate for the device, claims `run`, and answers its prompts.
///
/// # Errors
///
/// The words to report.
pub(crate) async fn answer(
    client: &Client,
    server: &Url,
    token: &str,
    run: &str,
    args: AnswerArgs,
    typing: &mut dyn Typing,
) -> Result<(), String> {
    let nonce: DeviceNonce = exchange_typed(
        client,
        token,
        Http::GET,
        path(server, &["v1", "user", "secret-prompts", "device"])?,
        None,
        None::<&()>,
    )
    .await?;
    let proof = args.answerer.device.sign(&device_proof_message(
        &nonce.nonce,
        &args.person,
        &args.gateway_key,
        args.answerer.device.spki(),
    ))?;
    let chain: DeviceChainDocument = exchange_typed(
        client,
        token,
        Http::POST,
        path(server, &["v1", "user", "secret-prompts", "device"])?,
        None,
        Some(&DeviceRequest {
            nonce: nonce.nonce,
            device: URL_SAFE_NO_PAD.encode(args.answerer.device.spki()),
            proof: URL_SAFE_NO_PAD.encode(proof),
        }),
    )
    .await?;
    let claimed: PromptsView = exchange_typed(
        client,
        token,
        Http::POST,
        path(
            server,
            &["v1", "user", "runs", run, "secret-prompts", "claim"],
        )?,
        None,
        Some(&ClaimRequest {
            chain,
            generation: None,
        }),
    )
    .await?;
    typing.show(&format!(
        "claimed Run {} (generation {})",
        plain(&claimed.run_id),
        claimed.generation
    ));
    let mut opened = BTreeMap::new();
    loop {
        let view: PromptsView = exchange_typed(
            client,
            token,
            Http::GET,
            path(server, &["v1", "user", "runs", run, "secret-prompts"])?,
            None,
            None::<&()>,
        )
        .await?;
        if view.claim.as_ref().is_none_or(|claim| !claim.yours) {
            return Err(format!(
                "the claim of Run {} is no longer yours{}",
                plain(run),
                view.ended
                    .map_or_else(String::new, |ended| format!(" ({})", ended.reason.as_str()))
            ));
        }
        for prompt in &view.prompts {
            let text = args.answerer.answer(prompt, typing, &mut opened)?;
            let body = args.answerer.signed(run, prompt, text)?;
            let _: serde::de::IgnoredAny = exchange_typed(
                client,
                token,
                Http::POST,
                path(
                    server,
                    &[
                        "v1",
                        "user",
                        "runs",
                        run,
                        "secret-prompts",
                        &prompt.request_id,
                        "answer",
                    ],
                )?,
                None,
                Some(&body),
            )
            .await?;
        }
        if args.once && view.prompts.is_empty() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs_f64(args.poll.max(0.2))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai6::wire::secret_prompts::StationCertificateDocument;
    use coqui_acp::secret::unprotected;
    use serde_json::Value;

    /// Types what a test says and keeps what it was shown.
    struct Typed {
        secret: String,
        plain: String,
        shown: Vec<String>,
        asked_secret: Vec<String>,
    }

    impl Typing for Typed {
        fn plain(&mut self, _: &str, _: &str) -> Result<String, String> {
            Ok(self.plain.clone())
        }
        fn secret(&mut self, name: &str, _: &str) -> Result<String, String> {
            self.asked_secret.push(name.to_owned());
            Ok(self.secret.clone())
        }
        fn show(&mut self, line: &str) {
            self.shown.push(line.to_owned());
        }
    }

    const VALUE: &str = "Tr0ub4dor&3-stand-in";

    #[test]
    fn a_requested_value_is_sealed_to_the_station_and_no_plain_value_is_posted() {
        // The Station's side: a prompt key and a receiver for one request.
        let station = unprotected::ecdsa_p256(&(1..=32).collect::<Vec<u8>>()).unwrap();
        let device = std::sync::Arc::new(Device::generate());
        let answerer = Answerer {
            device: device.clone(),
            stations: vec![station.spki().to_vec()],
        };
        let schema = serde_json::json!({
            "type": "object",
            "properties": {"user": {"type": "string"}, "password": {"type": "string", "writeOnly": true}},
            "required": ["user", "password"]
        })
        .to_string();
        let context = coqui_acp::secret::Context {
            session_id: "run-1/1".to_owned(),
            request_id: uuid_text(),
            message: "The password, please.".to_owned(),
            schema: schema.clone(),
            form: None,
            values: None,
        };
        let device_id = IdentityId::of(device.spki());
        let receiver = Receiver::new(
            Method::Request,
            &context,
            &Limits::new(),
            &station,
            &device_id,
            now(),
            DEFAULT_LIFETIME,
        )
        .unwrap();
        let params = RequestParams {
            context: context.clone(),
            recipient: receiver.recipient().clone(),
        };
        let station_key = format!("p256:{}", URL_SAFE_NO_PAD.encode(station.spki()));
        let prompt = PromptView {
            request_id: context.request_id.clone(),
            kind: PromptKind::Request,
            station: "worker".to_owned(),
            certificate: StationCertificateDocument::from_text(
                serde_json::json!({"certificate": {"prompt": station_key}}).to_string(),
            )
            .unwrap(),
            generation: 1,
            message: AcpMessage::from_text(params.to_value().to_string()).unwrap(),
            posted: 0.0,
            until: 0.0,
        };
        let mut typing = Typed {
            secret: VALUE.to_owned(),
            plain: "deploy".to_owned(),
            shown: Vec::new(),
            asked_secret: Vec::new(),
        };
        let text = answerer
            .answer(&prompt, &mut typing, &mut BTreeMap::new())
            .unwrap();
        // What is posted holds the value in no form, and the secret field was typed with no echo.
        for form in [
            VALUE.to_owned(),
            URL_SAFE_NO_PAD.encode(VALUE),
            base64::engine::general_purpose::STANDARD.encode(VALUE),
            VALUE
                .bytes()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        ] {
            assert!(!text.contains(&form), "the answer carries the value");
        }
        assert_eq!(typing.asked_secret, ["password"]);
        let body = answerer.signed("run-1", &prompt, text.clone()).unwrap();
        assert_eq!(body.answer.as_str(), text);
        // The Station opens it: this is the receiver of the request, and the value is the typed one.
        let reply =
            RequestReply::from_value(&serde_json::from_str::<Value>(&text).unwrap(), |name| {
                name == "password"
            })
            .unwrap();
        let RequestReply::Accept {
            plain,
            sealed,
            auth,
        } = reply
        else {
            panic!("the answer is not an acceptance");
        };
        let verifier = Verifier::builder(station.id())
            .trust_spki(device.spki())
            .build();
        let opened = receiver
            .open_values(&verifier, &device_id, &plain, &sealed, &auth, now())
            .unwrap();
        assert_eq!(opened.secrets["password"].expose_str(), VALUE);
    }

    #[test]
    fn a_prompt_from_a_station_that_is_not_trusted_is_refused_before_anything_is_typed() {
        let device = std::sync::Arc::new(Device::generate());
        let answerer = Answerer {
            device,
            stations: Vec::new(),
        };
        let other = unprotected::ecdsa_p256(&(40..72).collect::<Vec<u8>>()).unwrap();
        let prompt = PromptView {
            request_id: uuid_text(),
            kind: PromptKind::Request,
            station: "worker".to_owned(),
            certificate: StationCertificateDocument::from_text(
                serde_json::json!({"certificate": {"prompt": format!("p256:{}", URL_SAFE_NO_PAD.encode(other.spki()))}}).to_string(),
            )
            .unwrap(),
            generation: 1,
            message: AcpMessage::from_text("{}").unwrap(),
            posted: 0.0,
            until: 0.0,
        };
        let mut typing = Typed {
            secret: VALUE.to_owned(),
            plain: String::new(),
            shown: Vec::new(),
            asked_secret: Vec::new(),
        };
        let refused = answerer
            .answer(&prompt, &mut typing, &mut BTreeMap::new())
            .unwrap_err();
        assert!(refused.contains("not one you trust"), "{refused}");
        assert!(typing.asked_secret.is_empty(), "nothing was typed");
    }

    #[test]
    fn a_station_key_is_p256_and_a_key() {
        assert!(parse_station_key("ed25519:AAAA").is_err());
        assert!(parse_station_key("p256:AAAA").is_err());
    }

    #[test]
    fn the_desktop_device_key_is_kept_in_its_file_and_signs_what_it_is_given() {
        use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret-prompts").join("device.key");
        let spki = device_response(&path, None).unwrap();
        assert_eq!(spki.len(), 91, "a P-256 SubjectPublicKeyInfo");
        assert_eq!(
            device_response(&path, None).unwrap(),
            spki,
            "the key is kept"
        );
        let signature = device_response(&path, Some(b"a statement")).unwrap();
        assert_eq!(signature.len(), 64);
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &spki[26..])
            .verify(b"a statement", &signature)
            .expect("the signature is the device key's");
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(
            !file.contains(&URL_SAFE_NO_PAD.encode(&spki)),
            "the file holds the private key, not the public one"
        );
        std::fs::write(&path, "not a key").unwrap();
        assert!(
            device_response(&path, None)
                .unwrap_err()
                .contains("holds no device key")
        );
    }

    fn uuid_text() -> String {
        "0d9f3a46-5c1e-4c9a-8a52-1c5a2b6f9e10".to_owned()
    }
}
