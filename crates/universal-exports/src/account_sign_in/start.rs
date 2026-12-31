//! Starting a sign-in: which Station runs it, under which names, and whether the person may.

use std::collections::BTreeSet;

use ai6::directorates::q::inline_seal::pool_sealing;
use ai6::directorates::q::pool_draft::{EVERY_OPERATION, account_names, pool_with, stand_in};
use ai6::providers::{ProviderEntry, SignInEntry};
use ai6::wire::link::encode;
use ai6::wire::sign_in::{SignInKeeps, SignInOrder, SignInStage, SignInStart, SignInState};
use ai6::{AccountRef, ConfigRecord, ConfigScope, Person, StoredRecord};
use uuid::Uuid;

use super::held::{Held, Shelf};
use super::rights::{Judge, Right, judge};
use super::{Refusal, post};
use crate::Gateway;
use crate::relay::{MailBody, Sealed, unix_now};

/// The pools every Station reads, by ID.
pub(super) async fn pools(gateway: &Gateway) -> Result<Vec<(String, StoredRecord)>, Refusal> {
    let source = gateway.roster.clone().ok_or_else(Refusal::unavailable)?;
    tokio::task::spawn_blocking(move || {
        source.definitions(ConfigRecord::Pool, &ConfigScope::Global)
    })
    .await
    .map_err(|_| Refusal::unavailable())?
    .map(|definitions| definitions.records)
    .map_err(|_| Refusal::unavailable())
}

/// Settles what `asked` leaves open, judges it and hands it to the Station's gateway; answers the sign-in's ID.
pub(super) async fn begin(
    gateway: &Gateway,
    shelf: &Shelf,
    person: &Person,
    asked: SignInStart,
) -> Result<String, Refusal> {
    let relay = gateway.relay.clone().ok_or_else(Refusal::unavailable)?;
    relay.ready().await.map_err(|_| Refusal::unavailable())?;
    under_way(gateway, shelf, person).await?;
    let reports = crate::providers::reports(gateway, person.clone()).await?;
    let (station, method) = place(gateway, &reports, &asked)?;
    let stored = pools(gateway).await?;
    let id = Uuid::new_v4().to_string();
    let (Settled { order, draft }, rights) = {
        let (id, by) = (id.clone(), crate::actor_of(person));
        judge(gateway, person, move |judge| {
            Ok(settle(judge, id, by, asked, &method, stored))
        })
        .await??
    };
    if let Some(draft) = draft {
        within_policy(gateway, &order.pool, draft).await?;
    }
    let state = SignInState {
        id: id.clone(),
        revision: 0,
        station: station.clone(),
        service: order.service.clone(),
        method: order.method.clone(),
        pool: order.pool.clone(),
        account: order.account.clone(),
        ends: unix_now()
            + gateway
                .config
                .unex()
                .account_sign_ins
                .take_wait
                .0
                .as_secs_f64(),
        said: Vec::new(),
        page: None,
        form: None,
        stage: SignInStage::Running,
    };
    let held = Held::new(person.id.clone(), rights, &state);
    let body = MailBody::SignInStart {
        id: id.clone(),
        order: Sealed::new(encode(&order).map_err(|_| Refusal::unavailable())?),
    };
    let (writing, key) = (shelf.clone(), id.clone());
    tokio::task::spawn_blocking(move || writing.put(&key, &held))
        .await
        .map_err(|_| Refusal::unavailable())?
        .map_err(|_| Refusal::unavailable())?;
    if relay.send(&post(&station), &body).await.is_err() {
        let (clearing, key) = (shelf.clone(), id.clone());
        let _ = tokio::task::spawn_blocking(move || clearing.remove(&key)).await;
        return Err(Refusal::unavailable());
    }
    Ok(id)
}

/// Refuses a person who has as many under way as they may.
async fn under_way(gateway: &Gateway, shelf: &Shelf, person: &Person) -> Result<(), Refusal> {
    let (shelf, by) = (shelf.clone(), person.id.clone());
    let own = tokio::task::spawn_blocking(move || shelf.of_person(&by))
        .await
        .map_err(|_| Refusal::unavailable())?
        .map_err(|_| Refusal::unavailable())?;
    let running = own.iter().filter(|state| !state.ended()).count();
    let most = gateway.config.unex().account_sign_ins.per_person;
    if most.allows(running + 1) {
        Ok(())
    } else {
        Err(Refusal::new(
            "full",
            format!("You have {running} sign-ins under way: finish or cancel one first."),
        ))
    }
}

/// The Station to run it at: the one asked for, or the first that offers the method now and is linked.
fn place(
    gateway: &Gateway,
    reports: &[(String, Vec<ProviderEntry>)],
    asked: &SignInStart,
) -> Result<(String, SignInEntry), Refusal> {
    let mut why = None;
    let mut offered = false;
    for (station, entries) in reports {
        if asked.station.as_ref().is_some_and(|only| only != station) {
            continue;
        }
        let entry = entries
            .iter()
            .flat_map(|entry| entry.sign_ins.iter().map(move |method| (entry, method)))
            .find(|(entry, method)| {
                let service = method.service.as_ref().map_or(&entry.id, |own| &own.id);
                *service == asked.service && method.id == asked.method
            })
            .map(|(_, method)| method);
        let Some(entry) = entry else {
            continue;
        };
        offered = true;
        if let Some(cannot) = &entry.unavailable {
            why.get_or_insert_with(|| format!("Station {station}: {cannot}"));
        } else if !gateway.station_linked(station) {
            why.get_or_insert_with(|| format!("Station {station} is not connected right now."));
        } else {
            return Ok((station.clone(), entry.clone()));
        }
    }
    if offered {
        Err(Refusal::new(
            "unavailable",
            why.unwrap_or_else(|| "No Station can run it now.".to_owned()),
        ))
    } else {
        Err(Refusal::new(
            "not_found",
            "No Station you may use offers that way to sign in.",
        ))
    }
}

/// A sign-in as it will be asked of the Station, with the record of the pool it would write.
struct Settled {
    order: SignInOrder,
    draft: Option<StoredRecord>,
}

fn invalid(message: impl Into<String>) -> Refusal {
    Refusal::new("bad_request", message)
}

fn settle(
    judge: &Judge,
    id: String,
    by: String,
    asked: SignInStart,
    method: &SignInEntry,
    stored: Vec<(String, StoredRecord)>,
) -> Result<(Settled, Vec<Right>), Refusal> {
    let globs = |record: &StoredRecord| {
        pool_sealing(record)
            .map(|pool| (pool.operations, pool.outside_operations))
            .ok_or_else(|| invalid("The pool's record cannot be read."))
    };
    let find = |pool: &str| stored.iter().find(|(id, _)| id == pool).map(|(_, r)| r);
    if let Some(operation) = &asked.operation
        && !judge.knows(operation)
    {
        return Err(invalid(format!("There is no Operation {operation:?}.")));
    }
    let mut rights: BTreeSet<Right> = BTreeSet::new();
    let (pool, account, operations, judged) = if asked.again {
        let (Some(pool), Some(account)) = (asked.pool.clone(), asked.account.clone()) else {
            return Err(invalid("Name the pool and the account to sign in again."));
        };
        let open = find(&pool)
            .filter(|record| account_names(record).contains(&account))
            .map(globs)
            .transpose()?;
        // A pool they may not know of answers as one there is not.
        let open = match open {
            Some((open, outside))
                if judge.sees(&open)? || judge.holds(&judge.to_add(&open, outside))? =>
            {
                (open, outside)
            }
            _ => {
                return Err(Refusal::new(
                    "not_found",
                    format!("There is no account {pool}/{account}."),
                ));
            }
        };
        rights.extend(judge.to_add(&open.0, open.1));
        (pool, account, Vec::new(), Some(open))
    } else {
        let wanted = wanted_operations(judge, &asked)?;
        let pool = match &asked.pool {
            Some(pool) => pool.clone(),
            None => default_pool(
                judge,
                &asked.service,
                method,
                &wanted,
                asked.outside_operations,
                &stored,
            )?,
        };
        let record = find(&pool);
        let open = record.map(globs).transpose()?;
        rights.extend(match &open {
            Some((open, outside)) => judge.to_add(open, *outside),
            None => judge.to_add(&wanted, asked.outside_operations),
        });
        let taken = record.map(account_names).unwrap_or_default();
        let account = match &asked.account {
            Some(account) => account.clone(),
            None => first_free(&asked.service, |name| {
                !taken.iter().any(|taken| taken == name)
            }),
        };
        let operations = if open.is_some() { Vec::new() } else { wanted };
        (pool, account, operations, open)
    };
    // Its audit records are filed under it, for its people to read.
    rights.extend(asked.operation.clone().map(Right::Pools));
    if method.keeps == SignInKeeps::Secret {
        rights.insert(Right::Secrets);
    }
    let rights: Vec<Right> = rights.into_iter().collect();
    if !judge.holds(&rights)? {
        let secrets = method.keeps == SignInKeeps::Secret && !judge.may_keep_secrets()?;
        return Err(Refusal::new(
            "forbidden",
            if secrets {
                "A key is kept as a secret, and you may not store secrets.".to_owned()
            } else {
                format!("You need pool.manage on every Operation pool {pool:?} is open to.")
            },
        ));
    }
    let draft = if asked.again {
        None
    } else {
        let record = find(&pool);
        // Whose accounts a pool holds is told to nobody before the right to it is judged.
        if record.is_some_and(|record| account_names(record).contains(&account)) {
            return Err(Refusal::new(
                "taken",
                format!("Pool {pool} has an account {account:?} already."),
            ));
        }
        let handler = record
            .and_then(|record| record.get_str("handler"))
            .or_else(|| method.handlers.first().map(String::as_str))
            .unwrap_or_default();
        if !method.handlers.iter().any(|takes| takes == handler) {
            return Err(invalid(format!(
                "Pool {pool:?} is of the handler {handler:?}, which takes no account of this service."
            )));
        }
        let draft = pool_with(
            record,
            &AccountRef::new(&pool, &account),
            handler,
            &operations,
            asked.outside_operations,
            asked.runs,
            stand_in(handler),
        );
        Some(draft.map_err(invalid)?)
    };
    let operation = asked.operation.unwrap_or_else(|| {
        // A pool open to one Operation is that Operation's.
        match judged
            .as_ref()
            .map_or(&operations, |(open, _)| open)
            .as_slice()
        {
            [only] if judge.knows(only) => only.clone(),
            _ => String::new(),
        }
    });
    let order = SignInOrder {
        id,
        by,
        service: asked.service,
        method: asked.method,
        inputs: asked.inputs,
        pool,
        account,
        operation,
        operations,
        outside_operations: asked.outside_operations,
        judged_outside: judged.as_ref().is_some_and(|(_, outside)| *outside),
        judged: judged.map(|(open, _)| open),
        stations: asked.stations,
        runs: asked.runs,
        again: asked.again,
        may_keep_secrets: rights.contains(&Right::Secrets),
    };
    Ok((Settled { order, draft }, rights))
}

/// The Operations a new pool would be open to.
fn wanted_operations(judge: &Judge, asked: &SignInStart) -> Result<Vec<String>, Refusal> {
    if asked.operations.iter().any(|id| id == EVERY_OPERATION) {
        return Ok(vec![EVERY_OPERATION.to_owned()]);
    }
    if let Some(unknown) = asked.operations.iter().find(|id| !judge.knows(id)) {
        return Err(invalid(format!("There is no Operation {unknown:?}.")));
    }
    if !asked.operations.is_empty() {
        return Ok(asked.operations.clone());
    }
    if let Some(operation) = &asked.operation {
        return Ok(vec![operation.clone()]);
    }
    let managed = judge.managed()?;
    if !managed.is_empty() {
        return Ok(managed);
    }
    Err(Refusal::new(
        "forbidden",
        "You manage the pools of no Operation.",
    ))
}

/// The pool of an account whose person named none: the service's own, while it takes the account and is open to exactly
/// what is wanted, else a new one beside it.
fn default_pool(
    judge: &Judge,
    service: &str,
    method: &SignInEntry,
    wanted: &[String],
    outside: bool,
    stored: &[(String, StoredRecord)],
) -> Result<String, Refusal> {
    let wanted: BTreeSet<&String> = wanted.iter().filter(|id| *id != EVERY_OPERATION).collect();
    let mut fits = BTreeSet::new();
    for (id, record) in stored {
        let Some(pool) = pool_sealing(record) else {
            continue;
        };
        let handler = record.get_str("handler").unwrap_or_default();
        if pool.operations.iter().collect::<BTreeSet<_>>() == wanted
            && (pool.operations.is_empty() || pool.outside_operations == outside)
            && method.handlers.iter().any(|takes| takes == handler)
            && judge.holds(&judge.to_add(&pool.operations, pool.outside_operations))?
        {
            fits.insert(id.as_str());
        }
    }
    Ok(first_free(service, |name| {
        fits.contains(name) || !stored.iter().any(|(id, _)| id == name)
    }))
}

/// `name`, or `name-2`, `name-3` and so on: the first that `free` takes.
fn first_free(name: &str, free: impl Fn(&str) -> bool) -> String {
    let mut candidate = name.to_owned();
    let mut number = 2_u64;
    while !free(&candidate) {
        candidate = format!("{name}-{number}");
        number += 1;
    }
    candidate
}

/// Refuses a pool the policy in force would refuse, before anybody signs in.
async fn within_policy(gateway: &Gateway, pool: &str, draft: StoredRecord) -> Result<(), Refusal> {
    let source = gateway.roster.clone().ok_or_else(Refusal::unavailable)?;
    let leaves = crate::roster::judged_under(
        gateway,
        &source,
        &ConfigScope::Global,
        vec![(ConfigRecord::Pool, pool.to_owned(), draft)],
        None,
    )
    .await?;
    match leaves.refusal() {
        Some(reason) => Err(Refusal::new("policy", reason)),
        None => Ok(()),
    }
}
