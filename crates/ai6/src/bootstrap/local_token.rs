//! The Station token a gateway makes for itself on a loopback first start.
//!
//! With no `[unex] station_token`, a gateway that listens on loopback keeps one in a file of its
//! state directory that only its owner can open, and a Station of the same user on the same host
//! reads it from there. Nothing here is used when `[unex] station_token` names a secret.

use std::io;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::private_file;

/// The file in the gateway's state directory that holds the token it made.
pub const STATION_TOKEN_FILE: &str = "station-token";

/// Where the token the gateway made lives, in its state directory `state_dir`.
#[must_use]
pub fn station_token_path(state_dir: &Path) -> PathBuf {
    state_dir.join(STATION_TOKEN_FILE)
}

fn at(path: &Path, what: &str) -> String {
    format!("the Station token {}: {what}", path.display())
}

/// The token kept in `state_dir`, `None` when no gateway made one there.
///
/// # Errors
///
/// Says why the file cannot be read, is empty, or is open to others (a token anyone could read
/// is not one).
pub fn read_station_token(state_dir: &Path) -> Result<Option<Zeroizing<String>>, String> {
    let path = station_token_path(state_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => Zeroizing::new(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(at(&path, &format!("cannot be read: {error}"))),
    };
    if !private_file::is_owner_only(&path).map_err(|error| at(&path, &error.to_string()))? {
        return Err(at(
            &path,
            "is open to others; it is not read until only its owner can open it",
        ));
    }
    let token = text.trim();
    if token.is_empty() {
        return Err(at(&path, "is empty"));
    }
    Ok(Some(Zeroizing::new(token.to_owned())))
}

/// The token kept in `state_dir`, made there with no access but its owner's when there is none.
/// Of two gateways that start at the same moment, both end with the one written first.
///
/// # Errors
///
/// As [`read_station_token`], or why the file cannot be written.
pub fn open_or_create_station_token(state_dir: &Path) -> Result<Zeroizing<String>, String> {
    let path = station_token_path(state_dir);
    std::fs::create_dir_all(state_dir)
        .map_err(|error| at(&path, &format!("its directory cannot be made: {error}")))?;
    private_file::open_or_create(
        &path,
        || read_station_token(state_dir),
        || {
            // Two random UUIDs: 64 hex digits, 256 bits from the system's generator.
            let token = Zeroizing::new(format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ));
            let text = Zeroizing::new(format!("{}\n", token.as_str()));
            Ok((token, text))
        },
        |error| at(&path, &format!("cannot be written: {error}")),
    )
}

/// The origin a gateway made for itself on `listen`: `http://<listen>`, which a Station on this
/// host and the browser on it both reach.
#[must_use]
pub fn loopback_origin(listen: std::net::SocketAddr) -> String {
    format!("http://{listen}")
}

/// Where a Station on this host publishes when `[unex] station_token` names no secret: the
/// origin (`[unex] url`, else the gateway's own listener) and the token in the gateway's state
/// directory. `None` when no gateway made a token there.
///
/// # Errors
///
/// As [`read_station_token`].
pub fn local_station_channel(
    located: &super::Located<super::Bootstrap>,
) -> Result<Option<(String, Zeroizing<String>)>, String> {
    let Ok(state_dir) = located.unex_state_dir() else {
        return Ok(None);
    };
    Ok(read_station_token(&state_dir)?.map(|token| {
        let origin = located
            .value
            .unex
            .url
            .clone()
            .unwrap_or_else(|| loopback_origin(located.unex_listen()));
        (origin, token)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_made_once_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_station_token(dir.path()).unwrap(), None);
        let made = open_or_create_station_token(dir.path()).unwrap();
        assert!(made.len() >= 32, "a token as long as the gateway's floor");
        let again = open_or_create_station_token(dir.path()).unwrap();
        assert_eq!(made.as_str(), again.as_str());
        assert_eq!(
            read_station_token(dir.path()).unwrap().unwrap().as_str(),
            made.as_str()
        );
    }

    #[test]
    fn the_token_file_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        open_or_create_station_token(dir.path()).unwrap();
        let path = station_token_path(dir.path());
        assert!(private_file::is_owner_only(&path).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_token_file_open_to_others_is_not_read() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        open_or_create_station_token(dir.path()).unwrap();
        let path = station_token_path(dir.path());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let error = read_station_token(dir.path()).unwrap_err();
        assert!(error.contains("open to others"), "{error}");
        assert!(!error.contains(&std::fs::read_to_string(&path).unwrap().trim().to_owned()));
    }
}

#[cfg(test)]
mod channel_tests {
    use super::*;
    use crate::bootstrap::{Bootstrap, Located};

    fn located(state: &Path) -> Located<Bootstrap> {
        let mut located = Located::<Bootstrap>::default();
        located.value.unex.state_dir = Some(state.to_path_buf());
        located
    }

    #[test]
    fn a_station_finds_the_gateway_s_token_and_origin_on_this_host() {
        let dir = tempfile::tempdir().unwrap();
        let mut located = located(dir.path());
        assert!(local_station_channel(&located).unwrap().is_none());
        let made = open_or_create_station_token(dir.path()).unwrap();
        let (origin, token) = local_station_channel(&located).unwrap().unwrap();
        assert_eq!(origin, loopback_origin(located.unex_listen()));
        assert_eq!(token.as_str(), made.as_str());
        located.value.unex.url = Some("https://gateway.example".to_owned());
        let (origin, _) = local_station_channel(&located).unwrap().unwrap();
        assert_eq!(origin, "https://gateway.example");
    }
}
