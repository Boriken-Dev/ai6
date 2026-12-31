//! `ai6ctl pools rename|move|remove`: what Outer Office's menus do with a pool and its accounts.
//! Renaming and moving are one call each, and so is removing a pool; removing one of a pool's
//! accounts forgets its login and saves the pool without it.

use ai6::guatiao::{Map, TryAsMut, Value};
use ai6::wire::pools::{RenameAccount, RenamePool};
use reqwest::{Client, Method, RequestBuilder, StatusCode, Url};

use crate::access::url;
use crate::{plain, resources};

/// An account on the board of an Operation that may draw from it.
pub(crate) struct Found {
    pub(crate) operation: String,
    /// The Stations its sealed login is kept for; `None` for an account that has none.
    pub(crate) login_stations: Option<Vec<String>>,
}

/// The account on the first board of `operations` that lists it. A board that cannot be read is
/// passed over.
pub(crate) async fn find_account(
    client: &Client,
    server: &Url,
    token: &str,
    operations: &[String],
    pool: &str,
    account: &str,
) -> Option<Found> {
    for operation in operations {
        let Ok(request) =
            crate::operation_request(client, server, token, Method::GET, &[operation, "pools"])
        else {
            continue;
        };
        let Ok(board) = crate::send::<crate::PoolBoard>(request, "pool.read", "pool board").await
        else {
            continue;
        };
        if let Some(found) = board
            .accounts
            .into_iter()
            .find(|each| each.pool == pool && each.account == account)
        {
            return Some(Found {
                operation: operation.clone(),
                login_stations: found.login.map(|login| login.stations),
            });
        }
    }
    None
}

/// Sends a change and passes on the gateway's words when it will not make it.
async fn change(request: RequestBuilder, needs: &str) -> Result<(), String> {
    let response = request
        .send()
        .await
        .map_err(|error| crate::contact_failure(&error))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    if status == StatusCode::FORBIDDEN {
        return Err(format!(
            "Universal Exports returned HTTP 403 Forbidden ({needs} is required)"
        ));
    }
    let why = response.text().await.unwrap_or_default();
    Err(format!(
        "Universal Exports returned HTTP {status}: {}",
        plain(why.trim())
    ))
}

const RECORDS: &str = "config.manage on config:pool";

pub(crate) async fn rename(
    client: &Client,
    server: &Url,
    token: &str,
    pool: &str,
    account: Option<&str>,
    to: &str,
) -> Result<(), String> {
    let (request, was) = match account {
        Some(account) => (
            client
                .post(url(server, &["pools", pool, account, "rename"])?)
                .json(&RenameAccount {
                    pool: None,
                    account: Some(to.to_owned()),
                }),
            format!("account {}/{}", plain(pool), plain(account)),
        ),
        None => (
            client
                .post(url(server, &["pools", pool, "rename"])?)
                .json(&RenamePool { to: to.to_owned() }),
            format!("pool {}", plain(pool)),
        ),
    };
    change(request.bearer_auth(token), RECORDS).await?;
    println!("{was} is now {}", plain(to));
    Ok(())
}

pub(crate) async fn move_account(
    client: &Client,
    server: &Url,
    token: &str,
    pool: &str,
    account: &str,
    to: &str,
) -> Result<(), String> {
    let request = client
        .post(url(server, &["pools", pool, account, "rename"])?)
        .bearer_auth(token)
        .json(&RenameAccount {
            pool: Some(to.to_owned()),
            account: None,
        });
    change(request, RECORDS).await?;
    println!(
        "account {} is now in pool {}, not {}",
        plain(account),
        plain(to),
        plain(pool)
    );
    Ok(())
}

/// Removes `pool`, or one `account` of it. `operations` is what `--operation` named; without it
/// the login is looked for in the Operations the person manages the pools of.
pub(crate) async fn remove(
    gateway: &crate::pool_login::Gateway<'_>,
    pool: &str,
    account: Option<&str>,
    operations: Vec<String>,
) -> Result<(), String> {
    let records = resources::Gateway::new(gateway.client, gateway.server, gateway.token);
    let Some(account) = account else {
        remove_pool(&records, pool, None).await?;
        println!("removed pool {}, with the logins it kept", plain(pool));
        return Ok(());
    };
    let mut record = records
        .list("pools", None)
        .await?
        .into_iter()
        .find(|record| record.key == pool)
        .ok_or_else(|| format!("there is no pool {}", plain(pool)))?;
    let definition: &mut Value = &mut record.definition;
    let accounts = TryAsMut::<Map>::try_as_mut(definition)
        .and_then(|pool| pool.get_mut("account"))
        .and_then(TryAsMut::<Map>::try_as_mut)
        .filter(|accounts| accounts.iter().any(|entry| entry.key() == account))
        .ok_or_else(|| format!("pool {} has no account {}", plain(pool), plain(account)))?;
    // A pool keeps at least one account, so its last one takes it along.
    if accounts.iter().count() == 1 {
        remove_pool(&records, pool, Some(&record.revision)).await?;
        println!(
            "removed account {} of pool {}, and the pool with it: a pool keeps at least one account",
            plain(account),
            plain(pool)
        );
        return Ok(());
    }
    accounts.remove(account);

    let operations = if operations.is_empty() {
        crate::pool_login::offers(gateway)
            .await
            .map(|offers| offers.operations)
            .unwrap_or_default()
    } else {
        operations
    };
    let found = find_account(
        gateway.client,
        gateway.server,
        gateway.token,
        &operations,
        pool,
        account,
    )
    .await;
    // The login goes first: the route that forgets it knows only an account the pool still has.
    let login = match &found {
        Some(Found {
            operation,
            login_stations: Some(_),
        }) => {
            // Without the right to save the pool, the login would be lost and the account stay.
            let profile: serde_json::Value = records
                .send(Method::GET, &["profile"], &[], None, None::<&()>)
                .await?;
            let saves = profile["config"]["pools"]
                .as_array()
                .is_some_and(|held| held.iter().any(|action| action == "config.manage"));
            if !saves {
                return Err(format!(
                    "{RECORDS} is required; nothing was changed (`pools remove-login` forgets only the login)"
                ));
            }
            let request = gateway
                .client
                .delete(url(
                    gateway.server,
                    &["operations", operation, "pools", pool, account, "login"],
                )?)
                .bearer_auth(gateway.token);
            change(request, "pool.manage on the Operation").await?;
            "; its login is forgotten"
        }
        Some(_) => "",
        None => {
            "; no Operation you named or manage lists it, so a login kept for it was not looked for"
        }
    };
    records
        .put(
            ("pools", pool),
            None,
            &record.revision,
            record.definition,
            false,
        )
        .await
        .map_err(|error| {
            if login.ends_with("forgotten") {
                format!("its login is forgotten, but the pool was not saved: {error}")
            } else {
                error
            }
        })?;
    println!(
        "removed account {} of pool {}{login}",
        plain(account),
        plain(pool)
    );
    Ok(())
}

async fn remove_pool(
    records: &resources::Gateway<'_>,
    pool: &str,
    revision: Option<&str>,
) -> Result<(), String> {
    records
        .send::<serde_json::Value>(
            Method::DELETE,
            &["roster", "pools", pool],
            &[],
            revision,
            None::<&()>,
        )
        .await
        .map(|_| ())
}
