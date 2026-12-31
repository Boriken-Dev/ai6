//! What adding an account to a pool takes, and whether a person holds it.
//!
//! A pool's accounts serve every Operation it is open to, so a person who adds one, or signs one in again as somebody
//! else, needs `pool.manage` on each of them.

use std::collections::BTreeSet;
use std::sync::Arc;

use ai6::{AccountPool, Authorizer as _, Person};
use serde::{Deserialize, Serialize};

use crate::compartments::CompartmentAccess;
use crate::tree::{OperationTree, operation_resource, resource_request};
use crate::{ApiError, Gateway};

const MANAGE: &str = "pool.manage";

/// The resource only a rule over everything (`*`) matches, since no Operation can have the name.
const EVERY_OPERATION: &str = "operation:*";

/// Something a sign-in takes, held when it starts and while it goes on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Right {
    /// `pool.manage` on the Operation.
    Pools(String),
    /// `pool.manage` on every Operation, now and later.
    EveryPool,
    /// Storing a secret, as every write of one takes.
    Secrets,
}

/// A person's rights over pools, by the tree and the Operations as they are now.
pub(super) struct Judge {
    authorizer: Arc<CompartmentAccess>,
    person: Person,
    tree: OperationTree,
    known: Vec<String>,
}

/// Whether `text` is a pattern and not one Operation's ID.
fn is_pattern(text: &str) -> bool {
    text.contains(['*', '?', '[', ']', '{', '}', '\\'])
}

impl Judge {
    async fn of(gateway: &Gateway, person: &Person) -> Result<Self, ApiError> {
        Ok(Self {
            authorizer: gateway.authorizer()?,
            person: person.clone(),
            tree: crate::identity::operation_tree(gateway).await?,
            known: crate::identity::known_operations(gateway).await,
        })
    }

    fn allows(&self, resource: String, action: &str) -> Result<bool, ApiError> {
        self.authorizer
            .authorize(resource_request(
                self.person.clone(),
                action,
                resource,
                &self.tree,
            ))
            .map(|decision| decision.allowed)
            .map_err(|_| ApiError::internal())
    }

    pub(super) fn manages(&self, operation: &str) -> Result<bool, ApiError> {
        self.allows(operation_resource(operation), MANAGE)
    }

    /// Whether they manage the pools of every Operation: by a rule over everything that none for one Operation undoes.
    pub(super) fn everywhere(&self) -> Result<bool, ApiError> {
        if !self.allows(EVERY_OPERATION.to_owned(), MANAGE)? {
            return Ok(false);
        }
        for operation in &self.known {
            if !self.manages(operation)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn may_keep_secrets(&self) -> Result<bool, ApiError> {
        Ok(self.allows("config:secrets".to_owned(), "config.manage")?
            && self.allows("config:secret".to_owned(), "config.manage")?)
    }

    pub(super) fn holds(&self, rights: &[Right]) -> Result<bool, ApiError> {
        for right in rights {
            let held = match right {
                Right::Pools(operation) => self.manages(operation)?,
                Right::EveryPool => self.everywhere()?,
                Right::Secrets => self.may_keep_secrets()?,
            };
            if !held {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// What adding an account to a pool open to `globs`, and with `outside` to what is in no Operation, takes. A
    /// pattern stands for the Operations it matches now, and one that matches none for every Operation, since what it
    /// will match cannot be told. M and the Stations' charges serve every Operation, so serving them takes every one.
    pub(super) fn to_add(&self, globs: &[String], outside: bool) -> Vec<Right> {
        if globs.is_empty() || outside {
            return vec![Right::EveryPool];
        }
        let mut rights = BTreeSet::new();
        for glob in globs {
            if !is_pattern(glob) {
                rights.insert(Right::Pools(glob.clone()));
                continue;
            }
            let pool = AccountPool::new("judged", "judged").operations([glob]);
            let matched: Vec<&String> = self
                .known
                .iter()
                .filter(|id| pool.admits(Some(id), &[]))
                .collect();
            // A lone star matches what does not exist yet as well.
            if matched.is_empty() || glob.chars().all(|c| c == '*') {
                rights.insert(Right::EveryPool);
            }
            rights.extend(matched.into_iter().cloned().map(Right::Pools));
        }
        rights.into_iter().collect()
    }

    pub(super) fn knows(&self, operation: &str) -> bool {
        self.known.iter().any(|id| id == operation)
    }

    /// The Operations they manage the pools of, each without those under it, which it covers.
    pub(super) fn managed(&self) -> Result<Vec<String>, ApiError> {
        let mut managed = Vec::new();
        for operation in &self.known {
            if self.manages(operation)? {
                managed.push(operation.clone());
            }
        }
        let topmost = managed
            .iter()
            .filter(|id| {
                !self
                    .tree
                    .ancestors(id)
                    .iter()
                    .any(|above| managed.contains(above))
            })
            .cloned()
            .collect();
        Ok(topmost)
    }

    /// Whether they read the pools of an Operation a pool open to `globs` serves.
    pub(super) fn sees(&self, globs: &[String]) -> Result<bool, ApiError> {
        let pool = AccountPool::new("judged", "judged").operations(globs);
        for operation in &self.known {
            if pool.admits(Some(operation), self.tree.ancestors(operation))
                && self.allows(operation_resource(operation), "pool.read")?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// What `look` finds of `person`'s rights, asked off the runtime since a policy may be read to answer.
pub(super) async fn judge<T: Send + 'static>(
    gateway: &Gateway,
    person: &Person,
    look: impl FnOnce(&Judge) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let judge = Judge::of(gateway, person).await?;
    tokio::task::spawn_blocking(move || look(&judge))
        .await
        .map_err(|_| ApiError::internal())?
}
