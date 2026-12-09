//! The contact the server's pushes name to push services, as `[push] vapid_contact` in the user's
//! `config.toml` gives it; without it, [`WebPushGateway`](super::WebPushGateway) picks each
//! push's contact.

use std::{
    io,
    path::{Path, PathBuf},
};

use mimux_models::PushVapidContact;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PushConfigError {
    #[error("reading `{}`", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{}` is not valid TOML: {detail}", path.display())]
    Syntax { path: PathBuf, detail: String },
    #[error("`push` in `{}` {detail}", path.display())]
    Invalid { path: PathBuf, detail: String },
}

/// Reads `push.vapid_contact`; a missing file, table, or key names none.
pub fn read(path: &Path) -> Result<Option<PushVapidContact>, PushConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(PushConfigError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };
    let document =
        text.parse::<toml_edit::DocumentMut>()
            .map_err(|error| PushConfigError::Syntax {
                path: path.to_owned(),
                detail: error.to_string(),
            })?;
    parse(&document).map_err(|detail| PushConfigError::Invalid {
        path: path.to_owned(),
        detail,
    })
}

fn parse(document: &toml_edit::DocumentMut) -> Result<Option<PushVapidContact>, String> {
    let Some(table) = document.get("push") else {
        return Ok(None);
    };
    let table = table
        .as_table_like()
        .ok_or_else(|| "must be a table".to_owned())?;
    for (key, _) in table.iter() {
        if key != "vapid_contact" {
            return Err(format!("has an unknown key `{key}`"));
        }
    }
    let Some(contact) = table.get("vapid_contact") else {
        return Ok(None);
    };
    let contact = contact
        .as_str()
        .ok_or_else(|| "`vapid_contact` must be a string".to_owned())?;
    PushVapidContact::try_new(contact.to_owned())
        .map(Some)
        .map_err(|error| format!("`vapid_contact` is `{contact}`, but {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Result<Option<String>, String> {
        parse(&text.parse().unwrap())
            .map(|contact| contact.map(|contact| contact.as_ref().to_owned()))
    }

    #[test]
    fn the_contact_is_unset_without_the_key() {
        assert_eq!(parsed(""), Ok(None));
        assert_eq!(parsed("[push]\n"), Ok(None));
    }

    #[test]
    fn a_configured_contact_is_read_from_the_table() {
        assert_eq!(
            parsed("[push]\nvapid_contact = \"mailto:push@example.org\"\n"),
            Ok(Some("mailto:push@example.org".to_owned()))
        );
        assert_eq!(
            parsed("push = { vapid_contact = \"https://example.org\" }\n"),
            Ok(Some("https://example.org".to_owned()))
        );
    }

    #[test]
    fn invalid_values_and_unknown_keys_are_refused() {
        for text in [
            "push = 1\n",
            "[push]\nvapid_contact = 1\n",
            "[push]\nvapid_contact = \"push@example.org\"\n",
            "[push]\nvapid_contcat = \"mailto:push@example.org\"\n",
        ] {
            assert!(parsed(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_missing_file_names_no_contact() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            read(&directory.path().join("config.toml"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_file_names_its_configured_contact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        std::fs::write(
            &path,
            "[remote]\nname = \"desk\"\n\n[push]\nvapid_contact = \"mailto:push@example.org\"\n",
        )
        .unwrap();

        assert_eq!(
            read(&path).unwrap().as_ref().map(AsRef::as_ref),
            Some("mailto:push@example.org")
        );
    }

    #[test]
    fn errors_reading_a_file_name_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");

        std::fs::write(&path, "[push]\nvapid_contact = \"https://localhost\"\n").unwrap();
        assert!(matches!(
            read(&path),
            Err(PushConfigError::Invalid { path: named, .. }) if named == path
        ));

        std::fs::write(&path, "[push\n").unwrap();
        assert!(matches!(
            read(&path),
            Err(PushConfigError::Syntax { path: named, .. }) if named == path
        ));

        assert!(matches!(
            read(directory.path()),
            Err(PushConfigError::Read { path: named, .. }) if named == directory.path()
        ));
    }
}
