//! What a person can sign in to, as the providers of the Stations they may use offer it.

use std::collections::{BTreeMap, BTreeSet};

use ai6::directorates::q::inline_seal::pool_sealing;
use ai6::directorates::q::pool_draft::account_names;
use ai6::providers::ProviderEntry;
use ai6::wire::link::{GUATIAO_MEDIA_TYPE, encode};
use ai6::wire::sign_in::{
    SignInMethod, SignInOffers, SignInPool, SignInService, SignInUnavailable, SignInUnderWay,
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

/// The services of `reports`, each once, with the Stations it can be signed in to at now.
fn merged(
    reports: Vec<(String, Vec<ProviderEntry>)>,
    linked: impl Fn(&str) -> bool,
) -> Vec<SignInService> {
    let mut found: BTreeMap<String, SignInService> = BTreeMap::new();
    for (station, entries) in reports {
        for entry in entries
            .into_iter()
            .filter(|entry| !entry.sign_ins.is_empty())
        {
            let service = found
                .entry(entry.id.clone())
                .or_insert_with(|| SignInService {
                    id: entry.id.clone(),
                    title: entry.name.clone(),
                    description: String::new(),
                    handlers: Vec::new(),
                    methods: Vec::new(),
                    unavailable: Vec::new(),
                });
            if !linked(&station) {
                service.unavailable.push(SignInUnavailable {
                    station: station.clone(),
                    method: None,
                    why: "it is not linked to a gateway".to_owned(),
                });
            }
            let mut handlers: BTreeSet<String> = service.handlers.iter().cloned().collect();
            for method in entry.sign_ins {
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
                                .as_ref()
                                .map(|schema| Value::clone(schema))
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
    found.into_values().collect()
}
