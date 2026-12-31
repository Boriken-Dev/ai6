//! What a person can sign in to, as the providers of the Stations they may use offer it.

use std::collections::{BTreeMap, BTreeSet};

use ai6::directorates::q::inline_seal::pool_sealing;
use ai6::directorates::q::pool_draft::account_names;
use ai6::providers::{ProviderEntry, SignInEntry};
use ai6::wire::link::{GUATIAO_MEDIA_TYPE, encode};
use ai6::wire::sign_in::{
    NOT_INSTALLED, SignInKeeps, SignInMethod, SignInOffers, SignInPool, SignInService,
    SignInUnavailable, SignInUnderWay,
};
use axum::body::Body;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::Response;
use guatiao::{Map, Value};

use super::held::Shelf;
use super::rights::judge;
use super::start;
use crate::{ApiError, Gateway, bearer, resolve_user};

/// `GET /v1/user/sign-in/services`: a [`SignInOffers`] in guatiao's wire form, for a person who manages the pools of
/// some Operation (`pool.manage`); 403 for anybody else.
pub(crate) async fn services(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let stored = start::pools(&gateway)
        .await
        .map_err(|_| ApiError::unavailable())?;
    let mut offers = judge(&gateway, &person, move |judge| {
        let operations = judge.managed()?;
        if operations.is_empty() {
            return Err(ApiError::forbidden());
        }
        let mut pools = Vec::new();
        for (id, record) in stored {
            let Some(sealing) = pool_sealing(&record) else {
                continue;
            };
            let may_add =
                judge.holds(&judge.to_add(&sealing.operations, sealing.outside_operations))?;
            if may_add || judge.sees(&sealing.operations)? {
                pools.push(SignInPool {
                    id,
                    handler: record.get_str("handler").unwrap_or_default().to_owned(),
                    accounts: account_names(&record),
                    operations: sealing.operations,
                    outside_operations: sealing.outside_operations,
                    may_add,
                });
            }
        }
        Ok(SignInOffers {
            services: Vec::new(),
            pools,
            operations,
            everywhere: judge.everywhere()?,
            may_keep_secrets: judge.may_keep_secrets()?,
            under_way: Vec::new(),
        })
    })
    .await?;
    let reports = crate::providers::reports(&gateway, person.clone()).await?;
    offers.services = merged(reports, |station| gateway.station_linked(station));
    if let Some(shelf) = Shelf::of(&gateway) {
        let own = tokio::task::spawn_blocking(move || shelf.of_person(&person.id))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::unavailable())?;
        offers.under_way = own
            .into_iter()
            .filter(|state| !state.ended())
            .map(|state| SignInUnderWay {
                id: state.id,
                station: state.station,
                service: state.service,
                pool: state.pool,
                account: state.account,
                ends: state.ends,
            })
            .collect();
    }
    let bytes = encode(&offers).map_err(|_| ApiError::internal())?;
    Response::builder()
        .header(CONTENT_TYPE, GUATIAO_MEDIA_TYPE)
        .header(CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|_| ApiError::internal())
}

/// The services of `reports`, each once, with the Stations it can be signed in to at now: those whose login a person
/// signs in to first, then those that take a key, each by name.
fn merged(
    reports: Vec<(String, Vec<ProviderEntry>)>,
    linked: impl Fn(&str) -> bool,
) -> Vec<SignInService> {
    let mut found: BTreeMap<String, SignInService> = BTreeMap::new();
    for (station, entries) in reports {
        // One provider may report the sign-ins of another service: the `acp` handler reports Grok's.
        let mut of_service: BTreeMap<(String, String), Vec<SignInEntry>> = BTreeMap::new();
        for entry in entries {
            for method in entry.sign_ins {
                let service = method.service.as_ref().map_or_else(
                    || (entry.id.clone(), entry.name.clone()),
                    |service| (service.id.clone(), service.title.clone()),
                );
                of_service.entry(service).or_default().push(method);
            }
        }
        for ((id, title), sign_ins) in of_service {
            let service = found.entry(id.clone()).or_insert_with(|| SignInService {
                id,
                title,
                description: String::new(),
                handlers: Vec::new(),
                methods: Vec::new(),
                unavailable: Vec::new(),
            });
            if !linked(&station) {
                service.unavailable.push(SignInUnavailable {
                    station: station.clone(),
                    method: None,
                    why: "the Station is not connected right now".to_owned(),
                });
            }
            let mut handlers: BTreeSet<String> = service.handlers.iter().cloned().collect();
            for method in sign_ins {
                service.handlers.extend(
                    method
                        .handlers
                        .iter()
                        .filter(|handler| handlers.insert((*handler).clone()))
                        .cloned(),
                );
                let at = service
                    .methods
                    .iter()
                    .position(|known| known.id == method.id)
                    .unwrap_or_else(|| {
                        service.methods.push(SignInMethod {
                            id: method.id.clone(),
                            title: method.title.clone(),
                            description: method.description.clone(),
                            steps: method.steps.clone(),
                            inputs: method
                                .inputs
                                .as_deref()
                                .cloned()
                                .unwrap_or_else(|| Value::from(Map::new())),
                            keeps: method.keeps,
                            stations: Vec::new(),
                        });
                        service.methods.len() - 1
                    });
                match method.unavailable {
                    Some(why) => service.unavailable.push(SignInUnavailable {
                        station: station.clone(),
                        method: Some(method.id),
                        why,
                    }),
                    None if linked(&station) => {
                        service.methods[at].stations.push(station.clone());
                    }
                    None => {}
                }
            }
        }
    }
    let mut services: Vec<SignInService> = found.into_values().collect();
    for service in &mut services {
        let nowhere = service
            .methods
            .iter()
            .all(|method| method.stations.is_empty());
        if nowhere && service.unavailable.iter().all(|at| at.why == NOT_INSTALLED) {
            let why = format!("{} is not installed on any Station", service.title);
            for at in &mut service.unavailable {
                at.why.clone_from(&why);
            }
        }
    }
    services.sort_by_cached_key(|service| {
        let signed_in_to = service
            .methods
            .iter()
            .any(|method| method.keeps == SignInKeeps::Login);
        (
            !signed_in_to,
            service.title.to_lowercase(),
            service.id.clone(),
        )
    });
    services
}

#[cfg(test)]
mod tests {

    use super::*;

    fn at_station(id: &str, name: &str, keeps: SignInKeeps, why: Option<&str>) -> ProviderEntry {
        let method = SignInEntry {
            id: "way".to_owned(),
            title: "A way".to_owned(),
            description: String::new(),
            steps: Vec::new(),
            inputs: None,
            kind: "kind".to_owned(),
            handlers: vec!["claude".to_owned()],
            keeps,
            service: None,
            unavailable: why.map(str::to_owned),
        };
        ProviderEntry {
            id: id.to_owned(),
            name: name.to_owned(),
            sign_ins: vec![method],
            version: String::new(),
            kinds: Vec::new(),
            library: None,
            unavailable: None,
            schema: None,
            form: None,
            schema_omitted: false,
            account_kinds: Vec::new(),
            digest: String::new(),
        }
    }

    #[test]
    fn logins_a_person_signs_in_to_come_before_keys_and_each_group_is_by_name() {
        let entries = vec![
            at_station("a_key", "Anthropic API key", SignInKeeps::Secret, None),
            at_station("codex", "Codex", SignInKeeps::Login, None),
            at_station("z_server", "another server", SignInKeeps::SignIn, None),
            at_station("claude", "Claude Code", SignInKeeps::Login, None),
        ];
        let services = merged(vec![("hq".to_owned(), entries)], |_| true);
        let titles: Vec<&str> = services.iter().map(|each| each.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Claude Code",
                "Codex",
                "another server",
                "Anthropic API key"
            ]
        );
    }

    #[test]
    fn a_service_another_provider_reports_is_listed_under_its_own_name() {
        let mut acp = at_station("acp", "ACP agent", SignInKeeps::Login, None);
        acp.sign_ins[0].service = Some(ai6::providers::SignInServiceName {
            id: "grok".to_owned(),
            title: "Grok".to_owned(),
        });
        acp.sign_ins[0].handlers = vec!["acp".to_owned()];
        let services = merged(vec![("hq".to_owned(), vec![acp])], |_| true);
        assert_eq!(services.len(), 1);
        assert_eq!(
            (services[0].id.as_str(), services[0].title.as_str()),
            ("grok", "Grok")
        );
        assert_eq!(services[0].handlers, ["acp"]);
        assert_eq!(services[0].methods[0].stations, ["hq"]);
    }

    #[test]
    fn a_program_no_station_has_is_said_once_of_them_all() {
        let claude = |why| vec![at_station("claude", "Claude Code", SignInKeeps::Login, why)];
        let none = merged(
            vec![
                ("a".to_owned(), claude(Some(NOT_INSTALLED))),
                ("b".to_owned(), claude(Some(NOT_INSTALLED))),
            ],
            |_| true,
        );
        assert!(
            none[0]
                .unavailable
                .iter()
                .all(|at| at.why == "Claude Code is not installed on any Station")
        );
        let one = merged(
            vec![
                ("a".to_owned(), claude(Some(NOT_INSTALLED))),
                ("b".to_owned(), claude(None)),
            ],
            |_| true,
        );
        assert_eq!(one[0].unavailable[0].why, NOT_INSTALLED);
    }
}
