use std::{
    ffi::OsStr,
    fs, io,
    mem::DropGuard,
    path::{Path, PathBuf},
    process::Command,
};

use mimux_native_service::{MimuxService, ServiceStatus};
use toml_edit::{DocumentMut, Item, Table, TableLike};

use crate::{
    cli::DataCommand,
    config::UserConfig,
    error::Error,
    output::{ExitCode, Outcome},
};

const SNAPSHOT_CONFIG_FILE_NAME: &str = "config.toml";

/// Keys, as paths from the document's root, naming this machine, its SSH aliases for other
/// machines and the one its checkouts track, and its own local apps, which each machine keeps
/// across handoffs.
const MACHINE_LOCAL_CONFIG_KEYS: [&[&str]; 4] = [
    &["remote", "name"],
    &["remote", "hosts"],
    &["remote", "upstream"],
    &["apps"],
];

pub fn dispatch(command: DataCommand) -> Result<Outcome, Error> {
    match command {
        DataCommand::Export { to } => export(&to),
        DataCommand::Import { from, force } => import(&from, force),
    }
}

fn export(to: &Path) -> Result<Outcome, Error> {
    run_server_data([OsStr::new("export"), OsStr::new("--to"), to.as_os_str()])?;
    let partial_snapshot = DropGuard::new(to, |directory| {
        let _ = fs::remove_dir_all(directory);
    });
    copy_portable_config(to)?;
    DropGuard::dismiss(partial_snapshot);
    Ok(success(String::new()))
}

fn import(from: &Path, force: bool) -> Result<Outcome, Error> {
    let imported_config = prepare_imported_config(from)?;
    let stage = [
        OsStr::new("stage-import"),
        OsStr::new("--from"),
        from.as_os_str(),
    ];
    let forced = force.then_some(OsStr::new("--force"));
    run_server_data(stage.into_iter().chain(forced))?;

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
    for path in MACHINE_LOCAL_CONFIG_KEYS {
        let Some((key, tables)) = path.split_last() else {
            continue;
        };
        let mut table: Option<&mut dyn TableLike> = Some(document.as_table_mut());
        for name in tables {
            table = table
                .and_then(|table| table.get_mut(name))
                .and_then(Item::as_table_like_mut);
        }
        if let Some(table) = table {
            table.remove(key);
        }
    }
}

fn keep_machine_local_config(imported: &mut DocumentMut, local: Option<&DocumentMut>) {
    remove_machine_local_config(imported);
    for path in MACHINE_LOCAL_CONFIG_KEYS {
        let Some((key, tables)) = path.split_last() else {
            continue;
        };
        let Some(value) = local.and_then(|local| {
            path.iter()
                .try_fold(local.as_item(), |item, name| item.get(name))
        }) else {
            continue;
        };
        let mut table: Option<&mut dyn TableLike> = Some(imported.as_table_mut());
        for name in tables {
            table = table.and_then(|table| {
                table
                    .entry(name)
                    .or_insert(Item::Table(Table::new()))
                    .as_table_like_mut()
            });
        }
        if let Some(table) = table {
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
    fn exported_configuration_omits_the_machines_name_hosts_and_apps_only() {
        let mut exported = document(
            "[server]\nport = 7700\n\n[ghostty]\nshader_catalog = \"shaders.toml\"\n\n\
             [ghostty.settings.keys]\nsave = \"f2\"\n\n[remote]\nname = \"tower\"\n\
             hosts = [\"notebook\"]\nupstream = \"notebook\"\n\n\
             [[apps]]\nid = \"heron\"\nname = \"Heron\"\nsocket = \"/run/heron.sock\"\n",
        );

        remove_machine_local_config(&mut exported);

        assert_eq!(exported["server"]["port"].as_integer(), Some(7700));
        assert!(exported["remote"].get("name").is_none());
        assert!(exported["remote"].get("hosts").is_none());
        assert!(exported["remote"].get("upstream").is_none());
        assert!(exported.get("apps").is_none());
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
    fn imported_configuration_keeps_this_machines_name_and_hosts() {
        let imported_text = "[ghostty]\nshader_catalog = \"a.toml\"\n\n[remote]\nname = \"desk\"\n\
                             hosts = [\"desk\"]\n";
        let mut imported = document(imported_text);
        let local = document("[remote]\nname = \"gus\"\nhosts = [\"notebook\", \"rig\"]\n");
        keep_machine_local_config(&mut imported, Some(&local));
        assert_eq!(imported["remote"]["name"].as_str(), Some("gus"));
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
        assert!(imported["remote"].get("hosts").is_none());

        let mut imported = document("[server]\nport = 7700\n");
        keep_machine_local_config(&mut imported, Some(&local));
        assert_eq!(
            imported["remote"]["hosts"].to_string().trim(),
            "[\"notebook\", \"rig\"]"
        );

        let mut imported = document(imported_text);
        keep_machine_local_config(&mut imported, None);
        assert!(imported["remote"].get("hosts").is_none());
    }

    #[test]
    fn imported_configuration_keeps_this_machines_apps() {
        let app = |id: &str| {
            format!("[[apps]]\nid = \"{id}\"\nname = \"App\"\nsocket = \"/run/{id}.sock\"\n")
        };
        let app_ids = |document: &DocumentMut| -> Vec<String> {
            document
                .get("apps")
                .and_then(Item::as_array_of_tables)
                .map_or_default(|apps| {
                    apps.iter()
                        .filter_map(|app| app["id"].as_str().map(str::to_owned))
                        .collect()
                })
        };
        let mut imported = document(&format!("[server]\nport = 7700\n\n{}", app("desk")));
        keep_machine_local_config(
            &mut imported,
            Some(&document(&(app("notes") + &app("heron")))),
        );
        assert_eq!(app_ids(&imported), ["notes", "heron"]);
        assert_eq!(imported["server"]["port"].as_integer(), Some(7700));
        let reparsed = document(&imported.to_string());
        assert_eq!(app_ids(&reparsed), ["notes", "heron"]);

        let mut imported = document(&app("desk"));
        keep_machine_local_config(&mut imported, Some(&document("[server]\nport = 7700\n")));
        assert!(imported.get("apps").is_none());
    }
}
