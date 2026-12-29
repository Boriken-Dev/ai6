//! Who reaches a Station's host, and how: the grants to its Bohío node and the client keys
//! people enrol, through the gateway.
//!
//! * `GET|POST /v1/user/stations/{id}/host/grants` and `DELETE .../grants/{grant}` need
//!   `station.host.grant` on `station:<id>` (a grant to every Station's node, on every Station in
//!   the Registry). A grant of `exec`, `shell`, `session`, `forward.*` or `power` is judged by the
//!   policy in force: reported with the answer, or refused by the rule.
//! * `GET|POST /v1/user/me/bohio-keys` and `DELETE .../{key}`: a person enrols the Bohío client
//!   key their own client holds. It stays pending until a node sees it complete a handshake.
//!
//! Every change is audited before it is made. A person's key reaches a node only while the
//! gateway's latest answer says the person holds `station.host` on that Station: [`HostChecks`]
//! asks again every `[unex.gateway] host_recheck`.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ai6::AuditRecord;
use ai6::RegistryBackend;
use ai6::directorates::m::theaters::{NodeAccess, Theater, TheaterAccess};
use ai6::directorates::registry::node_grants::{
    BohioKey, Enrolled, HostAnswer, KeyRemoved, NodeGrant, NodeGrantStore as _, NodeScope,
    NodeSubject, seal,
};
use ai6::directorates::registry::node_seal::SignerSealer;
use ai6::station::node::grant::{permission, permission_names};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, Gateway, actor_of, authorize_resource_action, bearer, resolve_signed_in,
    resolve_user, unix_timestamp,
};

/// What a person's Bohío key audits against: the person's own account.
const ACCOUNTS: &str = ai6::CONFIG_ACCOUNTS;

/// What a grant says, as a person writes it.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HostGrantRequest {
    /// The grant's ID; made when left out.
    #[serde(default)]
    pub id: Option<String>,
    /// The node it is for: `*` for every Station's, or `station:<id>` of the route's Station;
    /// the route's Station when left out.
    #[serde(default)]
    pub node: Option<NodeScope>,
    /// Who it is to: `headquarters`, `station:<id>` or `person:<id>`.
    pub subject: NodeSubject,
    /// Bohío's permission names.
    pub allow: Vec<String>,
    /// The directories file operations are confined to.
    #[serde(default)]
    pub fs_roots: Vec<String>,
    /// The programs `exec` and `shell` may start; none lets them start any.
    #[serde(default)]
    pub programs: Vec<String>,
    /// Where `forward.connect` may reach, as Bohío writes the rules; none allows nothing.
    #[serde(default)]
    pub forward_connect: Vec<String>,
    /// What `forward.listen` may bind, as Bohío writes the rules; none allows nothing.
    #[serde(default)]
    pub forward_listen: Vec<String>,
    /// Seconds from now until the grant ends; it does not end when left out.
    #[serde(default)]
    pub expires_in: Option<f64>,
}

/// The grants a Station's node answers by.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostGrantsView {
    /// The Station.
    pub station: String,
    /// Its grants, and those to every Station's node.
    pub grants: Vec<NodeGrant>,
    /// Every permission a grant may name, in Bohío's order.
    pub permissions: Vec<String>,
}

/// A grant that was made, with what the policy in force reports of it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostGrantMade {
    /// The grant.
    pub grant: NodeGrant,
    /// What the policy in force reports of it: where it is outside the policy, as data.
    pub findings: Vec<ai6::wire::SettingFinding>,
}

/// A Bohío client key to enrol.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BohioKeyRequest {
    /// The key's ID, `sha256:` and 64 hex digits, as the client prints it.
    pub id: String,
    /// What to call it.
    #[serde(default)]
    pub label: Option<String>,
}

/// A person's Bohío client keys.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BohioKeysView {
    /// The keys.
    pub keys: Vec<BohioKey>,
}

/// What signs the grants, answers and keys this gateway writes: the key `AI6_EXPORTS_SECRET_REQUESTER`
/// names, certified by a root for `host-grants`. Without one nothing is written, because no node would
/// believe it: whoever can write the Registry can write a document, and only this key makes one count.
pub(crate) fn sealer_of(gateway: &Gateway) -> Result<SignerSealer, ApiError> {
    gateway
        .secret_requester
        .as_ref()
        .map(|(signer, _)| SignerSealer(signer.clone()))
        .ok_or_else(|| {
            ApiError::refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "this gateway holds no key to sign host documents with: set \
                 AI6_EXPORTS_SECRET_REQUESTER to a key certified for host-grants"
                    .to_owned(),
            )
        })
}

fn signing_failed(why: &str) -> ApiError {
    ApiError::refused(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("this gateway cannot sign host documents: {why}"),
    )
}

fn registry_of(gateway: &Gateway) -> Result<Arc<dyn RegistryBackend>, ApiError> {
    gateway.registry.clone().ok_or_else(ApiError::unavailable)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

/// Whether `text` may stand in a record: not empty, within `most` bytes (`[text]
/// host_grant_bytes`), with no control characters.
fn plain(text: &str, most: ai6::Limit) -> bool {
    !text.is_empty() && most.allows(text.len()) && !text.chars().any(char::is_control)
}

async fn audit(
    gateway: &Gateway,
    person: &ai6::Person,
    resource: &str,
    action: &str,
    target: &str,
) -> Result<(), ApiError> {
    let registry = registry_of(gateway)?;
    let record = AuditRecord {
        id: format!("host-{}", Uuid::new_v4().simple()),
        actor: actor_of(person),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(resource.to_owned()),
        target: ai6::bounds::one_line_cut(target, gateway.config.unex().text.roster_target_bytes),
        at: unix_timestamp()?,
    };
    blocking(move || registry.record_audit(&record)).await
}

/// Every Station the Registry knows, by ID.
async fn known_stations(gateway: &Gateway) -> Result<Vec<String>, ApiError> {
    let registry = registry_of(gateway)?;
    let mut ids: Vec<String> = blocking(move || {
        registry.stations(Duration::MAX).map(|all| {
            all.iter()
                .map(|station| station.station().to_owned())
                .collect()
        })
    })
    .await?;
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// The Stations a grant to `scope` touches, each of which the person must hold `action` on.
async fn stations_of(gateway: &Gateway, scope: &NodeScope) -> Result<Vec<String>, ApiError> {
    match scope {
        NodeScope::Station(id) => Ok(vec![id.clone()]),
        NodeScope::Every => {
            let ids = known_stations(gateway).await?;
            if ids.is_empty() {
                return Err(ApiError::refused(
                    StatusCode::CONFLICT,
                    "no Station is in the Registry to grant on".to_owned(),
                ));
            }
            Ok(ids)
        }
    }
}

/// Holds `station.host.grant` on every Station `scope` touches, or `403`.
async fn may_grant(
    gateway: &Gateway,
    person: &ai6::Person,
    scope: &NodeScope,
) -> Result<(), ApiError> {
    for station in stations_of(gateway, scope).await? {
        authorize_resource_action(
            gateway,
            person.clone(),
            format!("station:{station}"),
            "station.host.grant",
        )
        .await?;
    }
    Ok(())
}

async fn ensure_known(gateway: &Gateway, station: &str) -> Result<(), ApiError> {
    let registry = registry_of(gateway)?;
    let wanted = station.to_owned();
    let known = blocking(move || {
        Ok(registry
            .stations(Duration::MAX)?
            .iter()
            .any(|held| held.station() == wanted))
    })
    .await?;
    if known {
        Ok(())
    } else {
        Err(ApiError::not_found())
    }
}

/// `GET /v1/user/stations/{station_id}/host/grants`: the grants that apply to the Station's
/// node. Needs `station.host.grant` on the Station.
pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station): Path<String>,
) -> Result<Json<HostGrantsView>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person,
        format!("station:{station}"),
        "station.host.grant",
    )
    .await?;
    let registry = registry_of(&gateway)?;
    let wanted = station.clone();
    let mut grants = blocking(move || {
        Ok(registry
            .node_grants()?
            .into_iter()
            .filter(|grant| grant.node.covers(&wanted))
            .collect::<Vec<_>>())
    })
    .await?;
    grants.sort_by(|one, other| one.id.cmp(&other.id));
    Ok(Json(HostGrantsView {
        station,
        grants,
        permissions: permission_names().into_iter().map(str::to_owned).collect(),
    }))
}

/// What a grant request asks, checked: Bohío's permission names, plain text, a future end.
fn check(request: &HostGrantRequest, most: ai6::Limit) -> Result<(), ApiError> {
    if request.allow.is_empty() {
        return Err(ApiError::invalid("a grant must allow something".to_owned()));
    }
    for name in &request.allow {
        permission(name).map_err(ApiError::invalid)?;
    }
    if let Some(id) = &request.id
        && !plain(id, most)
    {
        return Err(ApiError::invalid(
            "the grant's ID is not plain text".to_owned(),
        ));
    }
    if !request
        .fs_roots
        .iter()
        .chain(&request.programs)
        .chain(&request.forward_connect)
        .chain(&request.forward_listen)
        .all(|entry| plain(entry, most))
    {
        return Err(ApiError::invalid(
            "a directory, program or forward rule is not plain text".to_owned(),
        ));
    }
    if request
        .expires_in
        .is_some_and(|seconds| !seconds.is_finite() || seconds <= 0.0)
    {
        return Err(ApiError::invalid(
            "expires_in is a positive number of seconds".to_owned(),
        ));
    }
    Ok(())
}

/// What the policy in force says of the grant: findings to report, or the refusal.
async fn judged(
    gateway: &Gateway,
    allow: &[String],
) -> Result<Vec<ai6::wire::SettingFinding>, ApiError> {
    let (gateway, allow) = (gateway.clone(), allow.to_vec());
    let judged = blocking(move || {
        let policy = gateway.effective_policy().map_err(std::io::Error::other)?;
        Ok(policy.judge_node_grant(&allow))
    })
    .await?;
    match judged {
        Ok(findings) => Ok(findings.iter().map(|finding| finding.to_wire()).collect()),
        Err(refusal) => Err(ApiError::refused(StatusCode::FORBIDDEN, refusal)),
    }
}

/// `POST /v1/user/stations/{station_id}/host/grants`: makes a grant. Needs `station.host.grant`
/// on the Station, or on every Station for a grant to every node. The policy in force judges
/// what the grant reaches; the record is audited first.
pub(crate) async fn create(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station): Path<String>,
    Json(request): Json<HostGrantRequest>,
) -> Result<(StatusCode, Json<HostGrantMade>), ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let scope = request
        .node
        .clone()
        .unwrap_or_else(|| NodeScope::Station(station.clone()));
    if scope != NodeScope::Every && scope != NodeScope::Station(station.clone()) {
        return Err(ApiError::invalid(
            "a grant is for this Station's node or for every Station's".to_owned(),
        ));
    }
    may_grant(&gateway, &person, &scope).await?;
    check(&request, gateway.config.unex().text.host_grant_bytes)?;
    if let NodeScope::Station(id) = &scope {
        ensure_known(&gateway, id).await?;
    }
    let findings = judged(&gateway, &request.allow).await?;
    let now = unix_timestamp()?;
    let id = request
        .id
        .clone()
        .unwrap_or_else(|| format!("grant-{}", Uuid::new_v4().simple()));
    let mut grant = NodeGrant::new(
        &id,
        scope.clone(),
        request.subject.clone(),
        request.allow.clone(),
        format!("person:{}", person.id),
        now,
    );
    grant.fs_roots = request.fs_roots.clone();
    grant.programs = request.programs.clone();
    grant.forward_connect = request.forward_connect.clone();
    grant.forward_listen = request.forward_listen.clone();
    grant.expires_at = request.expires_in.map(|seconds| now + seconds);
    let grant = seal(grant, &sealer_of(&gateway)?, now).map_err(|why| signing_failed(&why))?;
    audit(
        &gateway,
        &person,
        &format!("station:{station}"),
        "station.host.grant",
        &format!(
            "{id}: {} to {} on {scope}{}",
            request.allow.join(","),
            grant.subject,
            grant
                .expires_at
                .map(|end| format!(", until {end}"))
                .unwrap_or_default()
        ),
    )
    .await?;
    let registry = registry_of(&gateway)?;
    let held = grant.clone();
    if !blocking(move || registry.put_node_grant_once(&held)).await? {
        audit(
            &gateway,
            &person,
            &format!("station:{station}"),
            "station.host.grant.refused",
            &format!("{id}: the ID was used"),
        )
        .await?;
        return Err(ApiError::refused(
            StatusCode::CONFLICT,
            format!("a grant {id:?} was made before; a grant's ID is not used again"),
        ));
    }
    if let Err(error) = refresh_answers(&gateway).await {
        tracing::warn!(status = %error.status, "the answers of who may reach a Station host were not refreshed");
    }
    Ok((StatusCode::CREATED, Json(HostGrantMade { grant, findings })))
}

/// `DELETE /v1/user/stations/{station_id}/host/grants/{grant}`: takes a grant away, which ends
/// what it allows at the node's next re-check. Audited first.
pub(crate) async fn revoke(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((station, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station}"),
        "station.host.grant",
    )
    .await?;
    let registry = registry_of(&gateway)?;
    let (wanted, found) = (station.clone(), id.clone());
    let held = blocking({
        let registry = registry.clone();
        move || registry.node_grant(&found)
    })
    .await?
    .filter(|grant| grant.node.covers(&wanted))
    .ok_or_else(ApiError::not_found)?;
    may_grant(&gateway, &person, &held.node).await?;
    audit(
        &gateway,
        &person,
        &format!("station:{station}"),
        "station.host.revoke",
        &format!("{id}: {} to {}", held.allow.join(","), held.subject),
    )
    .await?;
    let (by, at) = (format!("person:{}", person.id), unix_timestamp()?);
    let sealer = sealer_of(&gateway)?;
    if blocking(move || registry.revoke_node_grant(&id, &by, at, Some(&sealer))).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

/// `GET /v1/user/me/bohio-keys`: the Bohío client keys the signed-in person enrolled.
pub(crate) async fn keys(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<BohioKeysView>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let registry = registry_of(&gateway)?;
    let mut keys = blocking(move || {
        Ok(registry
            .bohio_keys()?
            .into_iter()
            .filter(|key| key.person == person.id)
            .collect::<Vec<_>>())
    })
    .await?;
    keys.sort_by(|one, other| one.id.cmp(&other.id));
    Ok(Json(BohioKeysView { keys }))
}

/// `POST /v1/user/me/bohio-keys`: enrols the key a person's own Bohío client holds. It is
/// pending until a node sees it complete a handshake within `[unex.gateway] bohio_key_proof_wait`
/// seconds; one key belongs to one person. A person's own sign-in is needed, not an API key.
pub(crate) async fn enrol(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Json(request): Json<BohioKeyRequest>,
) -> Result<(StatusCode, Json<BohioKey>), ApiError> {
    let person = resolve_signed_in(&gateway, bearer(&headers)?).await?;
    let most = gateway.config.unex().text.host_grant_bytes;
    if request
        .label
        .as_deref()
        .is_some_and(|label| !plain(label, most))
    {
        return Err(ApiError::invalid("the label is not plain text".to_owned()));
    }
    let now = unix_timestamp()?;
    let wait = gateway.config.unex().gateway.bohio_key_proof_wait.0;
    let key = BohioKey::pending(
        &request.id,
        &person.id,
        request.label.clone(),
        now,
        now + wait.as_secs_f64(),
    );
    // A malformed ID is refused before anything is audited.
    if !key_id_is_well_formed(&request.id) {
        return Err(ApiError::invalid(
            "a key's ID is `sha256:` and 64 hex digits".to_owned(),
        ));
    }
    let key = seal(key, &sealer_of(&gateway)?, now).map_err(|why| signing_failed(&why))?;
    // A key that is a Station's node or repair key is that Station's, not a person's: enrolling
    // it first would put the person's name on what the Station does.
    let held_by_station = {
        let registry = registry_of(&gateway)?;
        let id = request.id.clone();
        blocking(move || {
            Ok(registry
                .station_nodes()?
                .iter()
                .any(|node| node.node_id == id || node.repair_id == id))
        })
        .await?
    };
    if held_by_station {
        return Err(ApiError::refused(
            StatusCode::CONFLICT,
            "this key cannot be enrolled".to_owned(),
        ));
    }
    let own = {
        let registry = registry_of(&gateway)?;
        let (owner, id) = (person.id.clone(), request.id.clone());
        blocking(move || {
            Ok(registry
                .bohio_keys()?
                .iter()
                .filter(|held| held.person == owner && held.id != id && held.stands(now))
                .count())
        })
        .await?
    };
    if own >= gateway.config.unex().gateway.host_keys_per_person as usize {
        return Err(ApiError::refused(
            StatusCode::CONFLICT,
            "this person holds as many Bohío client keys as the gateway allows".to_owned(),
        ));
    }
    audit(
        &gateway,
        &person,
        ACCOUNTS,
        "station.host.key.enrol",
        &request.id,
    )
    .await?;
    let registry = registry_of(&gateway)?;
    let held = key.clone();
    match blocking(move || registry.enrol_bohio_key(&held, now)).await? {
        Enrolled::Made => Ok((StatusCode::CREATED, Json(key))),
        Enrolled::Kept => {
            let registry = registry_of(&gateway)?;
            let id = request.id;
            let held = blocking(move || registry.bohio_key(&id)).await?;
            Ok((StatusCode::OK, Json(held.ok_or_else(ApiError::not_found)?)))
        }
        Enrolled::HeldByAnother => Err(ApiError::refused(
            StatusCode::CONFLICT,
            "this key cannot be enrolled".to_owned(),
        )),
    }
}

fn key_id_is_well_formed(id: &str) -> bool {
    id.strip_prefix("sha256:").is_some_and(|digits| {
        digits.len() == 64 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// `DELETE /v1/user/me/bohio-keys/{key}`: takes one of the person's own keys away. A key held
/// by another person is `404`, as one nobody holds.
pub(crate) async fn forget(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let registry = registry_of(&gateway)?;
    let held = blocking({
        let (registry, id) = (registry.clone(), id.clone());
        move || registry.bohio_key(&id)
    })
    .await?
    .filter(|key| key.person == person.id)
    .ok_or_else(ApiError::not_found)?;
    audit(
        &gateway,
        &person,
        ACCOUNTS,
        "station.host.key.remove",
        &held.id,
    )
    .await?;
    let owner = person.id.clone();
    let (sealer, at) = (sealer_of(&gateway)?, unix_timestamp()?);
    match blocking(move || registry.remove_bohio_key(&id, &owner, at, Some(&sealer))).await? {
        KeyRemoved::Removed => Ok(StatusCode::NO_CONTENT),
        KeyRemoved::Unknown | KeyRemoved::HeldByAnother => Err(ApiError::not_found()),
    }
}

/// Asks, for each person who enrolled a Bohío client key and holds a grant to a Station's node,
/// whether the person holds `station.host` on that Station now, and keeps each answer in the
/// Registry for `[unex.gateway] host_answer_life`. A person the directory no longer knows is
/// answered no; a node accepts no key of a person with no standing answer.
///
/// # Errors
///
/// The Registry cannot be read or written, or the access providers are not configured.
pub(crate) async fn refresh_answers(gateway: &Gateway) -> Result<(), ApiError> {
    let registry = registry_of(gateway)?;
    let limits = gateway.config.unex().gateway.clone();
    let (keys, grants, stations) = blocking({
        let registry = registry.clone();
        move || {
            Ok((
                registry.bohio_keys()?,
                registry.node_grants()?,
                registry.stations(Duration::MAX)?,
            ))
        }
    })
    .await?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    for grant in &grants {
        let NodeSubject::Person(person) = &grant.subject else {
            continue;
        };
        if !keys.iter().any(|key| &key.person == person) {
            continue;
        }
        for station in stations
            .iter()
            .filter(|held| grant.node.covers(held.station()))
        {
            let pair = (person.clone(), station.station().to_owned());
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    }
    let now = unix_timestamp()?;
    // With no one to answer for there is nothing to sign: a gateway that holds no signing key is
    // quiet until a grant needs one, and says why only then.
    let sealer = if pairs.is_empty() {
        None
    } else {
        Some(sealer_of(gateway)?)
    };
    for (person_id, station) in pairs {
        let sealer = sealer.as_ref().ok_or_else(ApiError::internal)?;
        let allowed = match crate::person_by_id(gateway, person_id.clone()).await {
            Ok(person) => {
                crate::resource_action_allowed(
                    gateway,
                    person,
                    format!("station:{station}"),
                    "station.host",
                )
                .await?
            }
            Err(_) => false,
        };
        let answer = HostAnswer::new(
            person_id,
            station,
            allowed,
            now,
            now + limits.host_answer_life.0.as_secs_f64(),
        );
        let answer = seal(answer, sealer, now).map_err(|why| signing_failed(&why))?;
        let registry = registry.clone();
        blocking(move || registry.put_host_answer(&answer)).await?;
    }
    let sweep = registry.clone();
    blocking(move || sweep.drop_lapsed_host_answers(now)).await?;
    Ok(())
}

/// Whether the gateway's loop of [`refresh_answers`] runs.
#[derive(Debug, Default)]
pub(crate) struct HostChecks {
    started: AtomicBool,
}

impl HostChecks {
    /// Starts the loop once, when there is a Registry and a runtime to run it on.
    pub(crate) fn start(&self, gateway: &Gateway) {
        if gateway.registry.is_none() || gateway.access.is_none() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let gateway = gateway.clone();
        runtime.spawn(async move {
            // This loop holds a handle of its own, so it ends when none but its own is left:
            // a gateway that was dropped must be able to end (its relay stops with it).
            let alone = |gateway: &Gateway| Arc::strong_count(&gateway.host_checks) <= 1;
            let mut asked: Option<std::time::Instant> = None;
            while !alone(&gateway) {
                let recheck = gateway.config.unex().gateway.host_recheck.0;
                if asked.is_none_or(|at| at.elapsed() >= recheck) {
                    asked = Some(std::time::Instant::now());
                    if let Err(error) = refresh_answers(&gateway).await {
                        tracing::warn!(status = %error.status, "who may reach a Station host was not checked");
                    }
                }
                tokio::time::sleep(recheck.min(Duration::from_millis(500))).await;
            }
        });
    }
}

/// A Station that is to place work on another Station's host, and the host.
type Wanted = (String, String);

/// What the grants made for the Theater `key` of `scope` are issued by.
fn theater_issuer(scope: &ai6::ConfigScope, key: &str) -> String {
    match scope {
        ai6::ConfigScope::Station(station) => format!("theater:{key}@{station}"),
        _ => format!("theater:{key}"),
    }
}

/// The grants a Theater record asks of the nodes: `(host, Station)` for each Station that manages
/// the Theater when its `access` names another Station's host (every Station of the Registry, for a
/// Theater of every Station; the host's own is left out). `definition` is none for a record being
/// removed, which asks for none.
pub(crate) async fn theater_wants(
    gateway: &Gateway,
    scope: &ai6::ConfigScope,
    key: &str,
    definition: Option<&ai6::StoredRecord>,
) -> Result<Vec<Wanted>, ApiError> {
    let Some(host) =
        definition.and_then(|definition| ai6::Theaters::host_station_of(key, definition.value()))
    else {
        return Ok(Vec::new());
    };
    let managing = match scope {
        ai6::ConfigScope::Station(station) => vec![station.clone()],
        _ => known_stations(gateway).await?,
    };
    Ok(managing
        .into_iter()
        .filter(|station| *station != host)
        .map(|station| (host.clone(), station))
        .collect())
}

/// The Theaters whose nodes carry the link to `theater`, as far as `declared` names them.
fn carriers(declared: &ai6::Theaters, theater: &Theater) -> Vec<Theater> {
    let mut found: Vec<Theater> = Vec::new();
    let mut at = theater.clone();
    while let TheaterAccess::Node(NodeAccess {
        through: Some(next),
        ..
    }) = &at.access
    {
        let Some(carrier) = declared.find(next) else {
            break;
        };
        if found.iter().any(|seen| seen.id == carrier.id) {
            break;
        }
        found.push(carrier.clone());
        at = carrier;
    }
    found
}

/// The Theaters each Station that manages records of `scope` declares, with `written` stored: its
/// own over those of every Station. The first is of no Station's own.
async fn declared_with(
    gateway: &Gateway,
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
    written: &ai6::Theaters,
) -> Result<Vec<ai6::Theaters>, ApiError> {
    let stations = match scope {
        ai6::ConfigScope::Station(station) => vec![station.clone()],
        _ => known_stations(gateway).await?,
    };
    let (source, scope, written) = (Arc::clone(source), scope.clone(), written.clone());
    tokio::task::spawn_blocking(move || -> Result<Vec<ai6::Theaters>, String> {
        let stored = |of: &ai6::ConfigScope| {
            let held = source
                .definitions(ai6::ConfigRecord::Theater, of)
                .map_err(|error| error.to_string())?;
            let mut theaters =
                ai6::Theaters::from_records(held.records).map_err(|error| error.to_string())?;
            if *of == scope {
                theaters.merge(written.clone());
            }
            Ok::<_, String>(theaters)
        };
        let every = stored(&ai6::ConfigScope::Global)?;
        let mut declared = vec![every.clone()];
        for station in stations {
            let mut own = every.clone();
            own.merge(stored(&ai6::ConfigScope::Station(station))?);
            declared.push(own);
        }
        Ok(declared)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|why| {
        ApiError::refused(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("the Theaters that carry this one's link cannot be read: {why}"),
        )
    })
}

/// The Stations whose hosts the Theater records `written` of `scope` reach, whichever way they name
/// one: `station`, a `node` whose `server` is a Station's node or repair key, and the Theaters that
/// carry the link. A Station's own host is left out of its own records.
async fn hosts_reached(
    gateway: &Gateway,
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
    written: &[(String, ai6::StoredRecord)],
) -> Result<BTreeSet<String>, ApiError> {
    // A record that is no Theater reaches nothing: storing it is refused.
    let mut theaters = ai6::Theaters::default();
    let mut reached: Vec<Theater> = Vec::new();
    for (key, definition) in written {
        let record = [(key.clone(), definition.clone())];
        if let Ok(one) = ai6::Theaters::from_records(record) {
            reached.extend(one.find(key));
            theaters.merge(one);
        }
    }
    let carried: Vec<Theater> = reached
        .iter()
        .filter(|theater| {
            matches!(&theater.access, TheaterAccess::Node(node) if node.through.is_some())
        })
        .cloned()
        .collect();
    if !carried.is_empty() {
        for declared in declared_with(gateway, source, scope, &theaters).await? {
            for theater in &carried {
                reached.extend(carriers(&declared, theater));
            }
        }
    }
    let (mut hosts, mut nodes) = (BTreeSet::new(), BTreeSet::new());
    for theater in reached {
        match theater.access {
            TheaterAccess::Station(station) => {
                hosts.insert(station);
            }
            TheaterAccess::Node(node) => {
                nodes.insert(node.server);
            }
            _ => {}
        }
    }
    if !nodes.is_empty() {
        let registry = registry_of(gateway)?;
        let whose = tokio::task::spawn_blocking(move || {
            nodes
                .iter()
                .map(|node| registry.station_of_node(node))
                .collect::<std::io::Result<Vec<_>>>()
        })
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|error| {
            ApiError::refused(
                StatusCode::SERVICE_UNAVAILABLE,
                format!(
                    "whether this Theater's node is a Station's is not known, so it is not stored: \
                     {error}"
                ),
            )
        })?;
        hosts.extend(whose.into_iter().flatten());
    }
    if let ai6::ConfigScope::Station(own) = scope {
        hosts.remove(own);
    }
    Ok(hosts)
}

/// Holds `station.host.grant` on every Station's host the Theater records `written` reach, and what
/// the policy in force says of the grant a Theater makes does not refuse it; or the refusal. Every
/// route that stores a Theater asks this first.
pub(crate) async fn may_store_theaters(
    gateway: &Gateway,
    person: &ai6::Person,
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
    written: &[(String, ai6::StoredRecord)],
) -> Result<(), ApiError> {
    if written.is_empty() {
        return Ok(());
    }
    let hosts = hosts_reached(gateway, source, scope, written).await?;
    for host in &hosts {
        authorize_resource_action(
            gateway,
            person.clone(),
            format!("station:{host}"),
            "station.host.grant",
        )
        .await?;
    }
    if !hosts.is_empty() {
        judged(gateway, &gateway.config.unex().gateway.theater_grant).await?;
    }
    Ok(())
}

/// Makes the node grants the Theater `key` of `scope` asks for, signed, and takes away the ones it
/// made before and no longer asks for (the Theater was removed, or now names another host or none).
/// Each is audited first. A grant that could not be made or taken away is a sentence in what comes
/// back, never a failure of the write that was already stored.
pub(crate) async fn reconcile_theater(
    gateway: &Gateway,
    person: &ai6::Person,
    scope: &ai6::ConfigScope,
    key: &str,
    wanted: &[Wanted],
) -> Vec<String> {
    match reconcile(gateway, person, scope, key, wanted).await {
        Ok(notes) => notes,
        Err(error) => vec![format!(
            "the grants for Theater {key} on another Station's host were not brought up to date: {}",
            error.message
        )],
    }
}

async fn reconcile(
    gateway: &Gateway,
    person: &ai6::Person,
    scope: &ai6::ConfigScope,
    key: &str,
    wanted: &[Wanted],
) -> Result<Vec<String>, ApiError> {
    let issuer = theater_issuer(scope, key);
    let registry = registry_of(gateway)?;
    let held = {
        let (registry, issuer) = (registry.clone(), issuer.clone());
        blocking(move || {
            Ok(registry
                .node_grants()?
                .into_iter()
                .filter(|grant| grant.issued_by == issuer)
                .collect::<Vec<_>>())
        })
        .await?
    };
    let names = |grant: &NodeGrant| match (&grant.node, &grant.subject) {
        (NodeScope::Station(host), NodeSubject::Station(station)) => {
            Some((host.clone(), station.clone()))
        }
        _ => None,
    };
    let now = unix_timestamp()?;
    let mut notes = Vec::new();
    for grant in &held {
        if names(grant).is_some_and(|pair| wanted.contains(&pair)) {
            continue;
        }
        let host = match &grant.node {
            NodeScope::Station(host) => host.clone(),
            NodeScope::Every => String::new(),
        };
        audit(
            gateway,
            person,
            &format!("station:{host}"),
            "station.host.revoke",
            &format!(
                "{}: {} to {}, for Theater {key}",
                grant.id,
                grant.allow.join(","),
                grant.subject
            ),
        )
        .await?;
        let (registry, id, by) = (
            registry.clone(),
            grant.id.clone(),
            format!("person:{}", person.id),
        );
        let sealer = sealer_of(gateway)?;
        blocking(move || registry.revoke_node_grant(&id, &by, now, Some(&sealer))).await?;
        notes.push(format!("took away grant {} (Theater {key})", grant.id));
    }
    let limits = gateway.config.unex().gateway.clone();
    for (host, station) in wanted {
        if held
            .iter()
            .filter_map(names)
            .any(|pair| pair == (host.clone(), station.clone()))
        {
            continue;
        }
        let id = format!("theater-{key}-{station}-{}", Uuid::new_v4().simple());
        let mut grant = NodeGrant::new(
            &id,
            NodeScope::Station(host.clone()),
            NodeSubject::Station(station.clone()),
            limits.theater_grant.clone(),
            issuer.clone(),
            now,
        );
        grant.fs_roots = limits.theater_grant_roots.clone();
        let grant = seal(grant, &sealer_of(gateway)?, now).map_err(|why| signing_failed(&why))?;
        audit(
            gateway,
            person,
            &format!("station:{host}"),
            "station.host.grant",
            &format!(
                "{id}: {} to station:{station} on station:{host}, for Theater {key}",
                grant.allow.join(",")
            ),
        )
        .await?;
        let (registry, made) = (registry.clone(), grant);
        if blocking(move || registry.put_node_grant_once(&made)).await? {
            notes.push(format!(
                "granted station:{station} {id} on station:{host} (Theater {key})"
            ));
        }
    }
    if let Err(error) = refresh_answers(gateway).await {
        tracing::warn!(status = %error.status, "the answers of who may reach a Station host were not refreshed");
    }
    Ok(notes)
}

#[cfg(test)]
mod tests;
