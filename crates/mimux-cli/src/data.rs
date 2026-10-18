use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use mimux_native_service::{MimuxService, ServiceStatus};
use toml_edit::{DocumentMut, Item, Table};

use crate::{
    cli::DataCommand,
    config::UserConfig,
    error::Error,
    output::{ExitCode, Outcome},
};

const SNAPSHOT_CONFIG_FILE_NAME: &str = "config.toml";

/// Keys naming this machine's installation or its SSH aliases for other machines, which each
/// machine keeps across handoffs.
const MACHINE_LOCAL_CONFIG_KEYS: [(&str, &str); 2] = [("ghostty", "binary"), ("remote", "hosts")];

pub fn dispatch(command: DataCommand) -> Result<Outcome, Error> {
    match command {
        DataCommand::Export { to } => export(&to),
        DataCommand::Import { from } => import(&from),
    }
}

fn export(to: &Path) -> Result<Outcome, Error> {
    run_server_data([OsStr::new("export"), OsStr::new("--to"), to.as_os_str()])?;
    if let Err(error) = copy_portable_config(to) {
        let _ = fs::remove_dir_all(to);
        return Err(error);
    }
    Ok(success(String::new()))
}

fn import(from: &Path) -> Result<Outcome, Error> {
    let imported_config = prepare_imported_config(from)?;
    run_server_data([
        OsStr::new("stage-import"),
        OsStr::new("--from"),
        from.as_os_str(),
    ])?;

    let server_was_active = matches!(
        MimuxService::status().map_err(|error| crate::lifecycle::native_service_error(&error))?,
        ServiceStatus::Running
    );
    if server_was_active {
        crate::lifecycle::down()?;
    }
    run_server_data([OsStr::new("finish-import")])?;
    if let Some(imported_config) = imported_config {
        imported_config.restore()?;
    }
    if server_was_active {
        crate::lifecycle::up().map_err(|error| {
            Error::Unexpected(format!(
                "Mimux data was imported, but the server did not start: {error}"
            ))
        })?;
    }
    Ok(success(format!(
        "imported Mimux data from {}\n",
        from.display()
    )))
}

fn run_server_data<'argument>(
    arguments: impl IntoIterator<Item = &'argument OsStr>,
) -> Result<(), Error> {
    let server = crate::lifecycle::installed_server()?;
    let status = Command::new(&server)
        .arg("data")
        .args(arguments)
        .status()
        .map_err(|error| {
            Error::Unexpected(format!("running `{}` failed: {error}", server.display()))
        })?;
    if !status.success() {
        return Err(Error::Unexpected(format!(
            "`mimux-server data` failed with {status}"
        )));
    }
    Ok(())
}

fn success(stderr: String) -> Outcome {
    Outcome {
        code: ExitCode::Success,
        stdout: String::new(),
        stderr,
    }
}

fn copy_portable_config(to: &Path) -> Result<(), Error> {
    let source = UserConfig::resolved_path()?;
    let Some(mut document) = read_config_document(&source)? else {
        return Ok(());
    };
    remove_machine_local_config(&mut document);
    fs::write(to.join(SNAPSHOT_CONFIG_FILE_NAME), document.to_string()).map_err(|error| {
        Error::Unexpected(format!(
            "writing the portable Mimux configuration to `{}` failed: {error}",
            to.display()
        ))
    })
}

/// The snapshot's configuration with this machine's local keys, ready to replace its own.
struct ImportedConfig {
    destination: PathBuf,
    contents: String,
}

impl ImportedConfig {
    fn restore(&self) -> Result<(), Error> {
        if let Some(parent) = self
            .destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).map_err(|error| {
                Error::Unexpected(format!(
                    "creating the Mimux configuration directory `{}` failed: {error}",
                    parent.display()
                ))
            })?;
        }
        fs::write(&self.destination, &self.contents).map_err(|error| {
            Error::Unexpected(format!(
                "restoring the Mimux configuration to `{}` failed: {error}",
                self.destination.display()
            ))
        })
    }
}

fn prepare_imported_config(from: &Path) -> Result<Option<ImportedConfig>, Error> {
    let Some(mut document) = read_config_document(&from.join(SNAPSHOT_CONFIG_FILE_NAME))? else {
        return Ok(None);
    };
    let destination = UserConfig::resolved_path()?;
    let local = read_config_document(&destination)?;
    keep_machine_local_config(&mut document, local.as_ref());
    Ok(Some(ImportedConfig {
        destination,
        contents: document.to_string(),
    }))
}

fn read_config_document(path: &Path) -> Result<Option<DocumentMut>, Error> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Error::Unexpected(format!(
                "reading the Mimux configuration at `{}` failed: {error}",
                path.display()
            )));
        }
    };
    contents.parse().map(Some).map_err(|error| {
        Error::InvalidInvocation(format!(
            "configuration at `{}` is not valid TOML: {error}",
            path.display()
        ))
    })
}

fn remove_machine_local_config(document: &mut DocumentMut) {
    for (table, key) in MACHINE_LOCAL_CONFIG_KEYS {
        if let Some(table) = document.get_mut(table).and_then(Item::as_table_like_mut) {
            table.remove(key);
        }
    }
}

fn keep_machine_local_config(imported: &mut DocumentMut, local: Option<&DocumentMut>) {
    remove_machine_local_config(imported);
    for (table, key) in MACHINE_LOCAL_CONFIG_KEYS {
        let Some(value) = local.and_then(|local| local.get(table)?.get(key)) else {
            continue;
        };
        if imported.get(table).is_none() {
            imported[table] = Item::Table(Table::new());
        }
        if let Some(table) = imported[table].as_table_like_mut() {
            table.insert(key, value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(text: &str) -> DocumentMut {
        text.parse().unwrap()
    }

    #[test]
    fn exported_configuration_omits_the_ghostty_executable_and_hosts_only() {
        let mut exported = document(
            "[server]\nport = 7700\n\n[ghostty]\nbinary = \"/opt/ghostty/bin/ghostty\"\n\
             shader_catalog = \"shaders.toml\"\n\n[ghostty.settings.keys]\nsave = \"f2\"\n\n\
             [remote]\nhosts = [\"notebook\"]\n",
        );

        remove_machine_local_config(&mut exported);

        assert_eq!(exported["server"]["port"].as_integer(), Some(7700));
        assert!(exported["ghostty"].get("binary").is_none());
        assert!(exported["remote"].get("hosts").is_none());
        assert_eq!(
            exported["ghostty"]["shader_catalog"].as_str(),
            Some("shaders.toml")
        );
        assert_eq!(
            exported["ghostty"]["settings"]["keys"]["save"].as_str(),
            Some("f2")
        );
    }

    #[test]
    fn imported_configuration_keeps_this_machines_ghostty_executable_and_hosts() {
        let imported_text = "[ghostty]\nbinary = \"/elsewhere/ghostty\"\n\
                             shader_catalog = \"a.toml\"\n\n[remote]\nhosts = [\"desk\"]\n";
        let mut imported = document(imported_text);
        let local = document(
            "[ghostty]\nbinary = \"/here/ghostty\"\n\n[remote]\nhosts = [\"notebook\", \"rig\"]\n",
        );
        keep_machine_local_config(&mut imported, Some(&local));
        assert_eq!(
            imported["ghostty"]["binary"].as_str(),
            Some("/here/ghostty")
        );
        assert_eq!(
            imported["remote"]["hosts"].to_string().trim(),
            "[\"notebook\", \"rig\"]"
        );
        assert_eq!(
            imported["ghostty"]["shader_catalog"].as_str(),
            Some("a.toml")
        );

        let mut imported = document(imported_text);
        keep_machine_local_config(&mut imported, Some(&document("[server]\nport = 7700\n")));
        assert!(imported["ghostty"].get("binary").is_none());
        assert!(imported["remote"].get("hosts").is_none());

        let mut imported = document("[server]\nport = 7700\n");
        keep_machine_local_config(&mut imported, Some(&local));
        assert_eq!(
            imported["ghostty"]["binary"].as_str(),
            Some("/here/ghostty")
        );

        let mut imported = document(imported_text);
        keep_machine_local_config(&mut imported, None);
        assert!(imported["ghostty"].get("binary").is_none());
    }
}
