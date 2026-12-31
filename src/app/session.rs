//! Keeps the public VM's session token between launches.

use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write as _},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const MAX_TOKEN_LENGTH: usize = 256;

#[derive(Deserialize, Serialize)]
struct Session {
    token: String,
}

pub(super) fn path() -> Result<PathBuf, String> {
    dirs::config_dir()
        .map(|dir| dir.join("wavemu").join("session.json"))
        .ok_or_else(|| "Could not locate the user configuration directory.".to_owned())
}

/// Whether the text is safe to send as part of a command: tokens are URL-safe base64.
pub(super) fn is_token(text: &str) -> bool {
    (1..=MAX_TOKEN_LENGTH).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(super) fn read(path: &Path) -> Result<Option<String>, String> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    // The parser's own message could quote the token.
    serde_json::from_slice::<Session>(&data)
        .ok()
        .map(|session| session.token)
        .filter(|token| is_token(token))
        .map(Some)
        .ok_or_else(|| format!("{} is not a valid session file.", path.display()))
}

pub(super) fn write(path: &Path, token: &str) -> Result<(), String> {
    let failed = |error: &dyn std::fmt::Display| {
        format!("Could not save the login to {}: {error}", path.display())
    };
    let data = serde_json::to_vec(&Session {
        token: token.to_owned(),
    })
    .map_err(|error| failed(&error))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| failed(&error))?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    // A leftover file would keep its own permissions.
    remove_file(&temporary).map_err(|error| failed(&error))?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let result = options
        .open(&temporary)
        .and_then(|mut file| file.write_all(&data))
        .and_then(|()| fs::rename(&temporary, path));
    result.map_err(|error| {
        let _ = remove_file(&temporary);
        failed(&error)
    })
}

pub(super) fn delete(path: &Path) -> Result<(), String> {
    remove_file(path).map_err(|error| {
        format!(
            "Could not delete the saved login {}: {error}",
            path.display()
        )
    })
}

fn remove_file(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_round_trips_privately() {
        let dir = std::env::temp_dir().join(format!(
            "wavemu-session-{}-{:x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let path = dir.join("session.json");
        assert_eq!(read(&path), Ok(None));
        write(&path, "first_token").unwrap();
        write(&path, "second-token").unwrap();
        assert_eq!(read(&path), Ok(Some("second-token".to_owned())));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        fs::write(&path, r#"{"token":"secret\nclear 0"}"#).unwrap();
        let error = read(&path).unwrap_err();
        assert!(!error.contains("secret"), "{error}");

        delete(&path).unwrap();
        delete(&path).unwrap();
        assert_eq!(read(&path), Ok(None));
        fs::remove_dir(&dir).unwrap();
    }
}
