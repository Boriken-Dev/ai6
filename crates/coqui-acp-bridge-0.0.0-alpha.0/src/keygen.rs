//! `keygen`: an identity file, and its peer id.

use cabuya::auth::{Identity, Method};
use coqui_peer::storage::Folder;
use std::path::Path;

/// Creates the identity file at `path` for `method` (the default method without it) and returns its peer id. An existing file is
/// never replaced.
///
/// # Errors
///
/// The file exists, or could not be written.
pub fn create(path: &Path, method: Option<Method>) -> Result<String, String> {
    let (folder, name) = Folder::of_file(path).map_err(|error| error.to_string())?;
    let identity =
        Identity::generate(method.unwrap_or(Method::DEFAULT)).map_err(|error| error.to_string())?;
    let created = identity
        .create(&folder, &name)
        .map_err(|error| error.to_string())?;
    if !created {
        return Err("the identity file exists, and is never replaced".to_owned());
    }
    Ok(identity.peer_id().to_string())
}
