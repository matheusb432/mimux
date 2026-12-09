//! The shaders the native Appearance panel and settings picker offer: the `.glsl` files of the
//! Ghostty shader directory, with the roles and descriptions of the catalog that
//! `gui.shader_catalog` names in Mimux's configuration.
//!
//! A catalog holds `[[shaders]]` tables with a `name`, the file stem of the shader it describes,
//! a `role` among [`ShaderRole::ALL`], a `description`, and an optional `render_last`.

use std::{
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
};

use directories::BaseDirs;
use mimux_models::ghostty::shader_catalog::{
    ShaderCatalog, ShaderCatalogEntry, ShaderCatalogError, ShaderRole,
};
use thiserror::Error;
use toml_edit::{DocumentMut, Item};

use super::{
    LocalServerError,
    gui_settings::{ConfigurationKey, GuiSettingTableError, find_gui_setting},
    read_configuration,
};

/// Catalogs larger than this are refused unread.
const SHADER_CATALOG_BYTES_MAX: u64 = 1024 * 1024;
/// How many directory levels below the shader directory the scan descends.
const SHADER_DIRECTORY_DEPTH_MAX: usize = 3;
/// Shader files the scan lists at most.
const SHADER_FILES_MAX: usize = 512;

/// The shaders the Appearance panel and settings picker offer.
#[derive(Debug)]
pub struct ShaderCatalogLoad {
    pub catalog: ShaderCatalog,
    /// Why the configured catalog was not used, in which case every file is an overlay.
    pub failure: Option<ShaderCatalogReadError>,
}

#[derive(Debug, Error)]
pub enum ShaderCatalogReadError {
    #[error(transparent)]
    Configuration(#[from] LocalServerError),
    #[error(transparent)]
    TableInvalid(#[from] GuiSettingTableError),
    #[error("`{key}` in `{}` must be a non-empty path string", configuration.display())]
    SettingInvalid {
        key: ConfigurationKey,
        configuration: PathBuf,
    },
    #[error("reading the shader catalog `{}`: {error}", path.display())]
    Unreadable { path: PathBuf, error: io::Error },
    #[error("the shader catalog `{}` is larger than 1 MiB", path.display())]
    TooLarge { path: PathBuf },
    #[error("reading the shader catalog `{}`: {problem}", path.display())]
    Invalid {
        path: PathBuf,
        problem: ShaderCatalogDecodeError,
    },
}

#[derive(Debug, Error)]
pub enum ShaderCatalogDecodeError {
    #[error("the shader catalog is not TOML: {0}")]
    Syntax(#[from] toml_edit::TomlError),
    #[error("the shader catalog has no [[shaders]] tables")]
    NoShaders,
    #[error("catalog shader {position} has no name")]
    NameMissing { position: usize },
    #[error("shader `{name}` needs a role: trail, overlay, landscape, typing, or cursor")]
    RoleInvalid { name: String },
    #[error(transparent)]
    Catalog(#[from] ShaderCatalogError),
}

/// Lists the shader files with the roles of the catalog the configuration at `configuration`
/// names, or every file as an overlay without one or when it cannot be read. It reads files, so
/// call it where blocking is allowed.
#[must_use]
pub fn load_shader_catalog(configuration: &Path) -> ShaderCatalogLoad {
    load_shader_catalog_from(configuration, shader_directory().as_deref())
}

/// Lists the shader files in `directory` as [`load_shader_catalog`] lists Ghostty's shader
/// directory's, for scenes that offer invented shaders; none without a directory.
#[must_use]
pub fn load_shader_catalog_from(
    configuration: &Path,
    directory: Option<&Path>,
) -> ShaderCatalogLoad {
    let files = directory.map_or_else(Vec::new, shader_files_in);
    match read_configured_catalog(configuration, &files) {
        Ok(Some(catalog)) => ShaderCatalogLoad {
            catalog,
            failure: None,
        },
        Ok(None) => ShaderCatalogLoad {
            catalog: ShaderCatalog::from_files(&files),
            failure: None,
        },
        Err(failure) => ShaderCatalogLoad {
            catalog: ShaderCatalog::from_files(&files),
            failure: Some(failure),
        },
    }
}

fn read_configured_catalog(
    configuration: &Path,
    files: &[PathBuf],
) -> Result<Option<ShaderCatalog>, ShaderCatalogReadError> {
    let document = read_configuration(configuration)?;
    configured_catalog_path(&document, configuration)?
        .map(|path| read_catalog(&path, files))
        .transpose()
}

/// `gui.shader_catalog`, resolved beside the configuration file when relative.
fn configured_catalog_path(
    document: &DocumentMut,
    configuration: &Path,
) -> Result<Option<PathBuf>, ShaderCatalogReadError> {
    let Some(setting) = find_gui_setting(document, configuration, &["shader_catalog"])? else {
        return Ok(None);
    };
    let catalog = setting
        .item
        .as_str()
        .filter(|catalog| !catalog.is_empty())
        .ok_or_else(|| ShaderCatalogReadError::SettingInvalid {
            key: setting.key,
            configuration: configuration.to_owned(),
        })?;
    Ok(Some(
        configuration
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(catalog),
    ))
}

fn read_catalog(path: &Path, files: &[PathBuf]) -> Result<ShaderCatalog, ShaderCatalogReadError> {
    let unreadable = |error| ShaderCatalogReadError::Unreadable {
        path: path.to_owned(),
        error,
    };
    let mut text = String::new();
    File::open(path)
        .map_err(unreadable)?
        .take(SHADER_CATALOG_BYTES_MAX + 1)
        .read_to_string(&mut text)
        .map_err(unreadable)?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > SHADER_CATALOG_BYTES_MAX {
        return Err(ShaderCatalogReadError::TooLarge {
            path: path.to_owned(),
        });
    }
    decode_catalog(&text, files).map_err(|problem| ShaderCatalogReadError::Invalid {
        path: path.to_owned(),
        problem,
    })
}

fn decode_catalog(
    text: &str,
    files: &[PathBuf],
) -> Result<ShaderCatalog, ShaderCatalogDecodeError> {
    let document: DocumentMut = text.parse()?;
    let tables = document
        .get("shaders")
        .and_then(Item::as_array_of_tables)
        .ok_or(ShaderCatalogDecodeError::NoShaders)?;
    let entries = tables
        .iter()
        .enumerate()
        .map(|(position, table)| {
            let text = |key| table.get(key).and_then(Item::as_str);
            let name = text("name").ok_or(ShaderCatalogDecodeError::NameMissing {
                position: position + 1,
            })?;
            let role = text("role")
                .and_then(ShaderRole::from_name)
                .ok_or_else(|| ShaderCatalogDecodeError::RoleInvalid {
                    name: name.to_owned(),
                })?;
            Ok(ShaderCatalogEntry {
                name: name.to_owned(),
                role,
                description: text("description").unwrap_or_default().to_owned(),
                render_last: table
                    .get("render_last")
                    .and_then(Item::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect::<Result<Vec<_>, ShaderCatalogDecodeError>>()?;
    Ok(ShaderCatalog::from_entries(entries, files)?)
}

/// The `.glsl` files of `ghostty/shaders` in the user configuration directory and its
/// subdirectories, sorted.
/// Ghostty's shader directory.
fn shader_directory() -> Option<PathBuf> {
    BaseDirs::new().map(|directories| directories.config_dir().join("ghostty/shaders"))
}

fn shader_files_in(directory: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    scan(directory, 0, &mut paths);
    paths.sort();
    paths.dedup();
    paths
}

fn scan(directory: &Path, depth: usize, paths: &mut Vec<PathBuf>) {
    if depth > SHADER_DIRECTORY_DEPTH_MAX || paths.len() >= SHADER_FILES_MAX {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten().take(SHADER_FILES_MAX) {
        if paths.len() >= SHADER_FILES_MAX {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            scan(&path, depth + 1, paths);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "glsl")
        {
            paths.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const CATALOG: &str = r#"saved = ["ignored"]

[[shaders]]
name = "glow"
role = "cursor"
description = "Warm glow"

[[shaders]]
name = "tail"
role = "trail"
render_last = true
description = "Comet tail"

[[shaders]]
name = "missing"
role = "landscape"
description = "No file"
"#;

    fn files(directory: &Path) -> Vec<PathBuf> {
        ["glow", "tail", "unlisted"]
            .into_iter()
            .map(|name| directory.join(format!("{name}.glsl")))
            .collect()
    }

    #[test]
    fn catalogs_describe_listed_files_and_reject_unnamed_or_unknown_roles() {
        let directory = tempfile::tempdir().unwrap();
        let catalog = decode_catalog(CATALOG, &files(directory.path())).unwrap();
        let described: Vec<_> = catalog
            .shaders()
            .iter()
            .map(|shader| {
                (
                    shader.name.as_str(),
                    shader.role,
                    shader.description.as_str(),
                    shader.render_last,
                )
            })
            .collect();
        assert_eq!(
            described,
            [
                ("tail", ShaderRole::Trail, "Comet tail", true),
                ("glow", ShaderRole::Cursor, "Warm glow", false),
            ]
        );
        for (text, expected) in [
            (
                "[[shaders]]\nname = \"a\"\nrole = \"sparkle\"",
                "needs a role",
            ),
            ("[[shaders]]\nrole = \"trail\"", "has no name"),
            (
                "[[shaders]]\nname = \"a\"\nrole = \"trail\"\n[[shaders]]\nname = \"a\"\nrole = \"cursor\"",
                "listed twice",
            ),
            ("saved = []", "no [[shaders]]"),
            ("[[shaders]", "not TOML"),
        ] {
            let error = decode_catalog(text, &files(directory.path()))
                .err()
                .unwrap();
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[test]
    fn the_configured_catalog_resolves_beside_the_configuration_and_falls_back_to_overlays() {
        let directory = tempfile::tempdir().unwrap();
        let configuration = directory.path().join("config.toml");
        let files = files(directory.path());
        assert_eq!(
            read_configured_catalog(&configuration, &files).unwrap(),
            None
        );

        fs::write(&configuration, "[gui]\nshader_catalog = \"shaders.toml\"\n").unwrap();
        assert!(matches!(
            read_configured_catalog(&configuration, &files),
            Err(ShaderCatalogReadError::Unreadable { path, .. })
                if path == directory.path().join("shaders.toml")
        ));
        fs::write(directory.path().join("shaders.toml"), CATALOG).unwrap();
        let catalog = read_configured_catalog(&configuration, &files)
            .unwrap()
            .unwrap();
        assert_eq!(catalog.shaders().len(), 2);

        let oversized = " ".repeat(usize::try_from(SHADER_CATALOG_BYTES_MAX).unwrap() + 1);
        fs::write(directory.path().join("shaders.toml"), oversized).unwrap();
        assert!(matches!(
            read_configured_catalog(&configuration, &files),
            Err(ShaderCatalogReadError::TooLarge { .. })
        ));
        for setting in ["shader_catalog = \"\"", "shader_catalog = 3"] {
            fs::write(&configuration, format!("[gui]\n{setting}\n")).unwrap();
            assert!(matches!(
                read_configured_catalog(&configuration, &files),
                Err(ShaderCatalogReadError::SettingInvalid { key, .. })
                    if key.to_string() == "gui.shader_catalog"
            ));
        }
    }

    #[test]
    fn a_ghostty_table_names_the_catalog_the_gui_table_leaves_out() {
        let directory = tempfile::tempdir().unwrap();
        let configuration = directory.path().join("config.toml");
        let files = files(directory.path());
        fs::write(directory.path().join("shaders.toml"), CATALOG).unwrap();

        fs::write(
            &configuration,
            "[ghostty]\nshader_catalog = \"shaders.toml\"\n",
        )
        .unwrap();
        let catalog = read_configured_catalog(&configuration, &files)
            .unwrap()
            .unwrap();
        assert_eq!(catalog.shaders().len(), 2);

        fs::write(
            &configuration,
            "[gui]\nshader_catalog = \"absent.toml\"\n\n[ghostty]\nshader_catalog = \"shaders.toml\"\n",
        )
        .unwrap();
        assert!(matches!(
            read_configured_catalog(&configuration, &files),
            Err(ShaderCatalogReadError::Unreadable { path, .. })
                if path == directory.path().join("absent.toml")
        ));

        fs::write(&configuration, "[ghostty]\nshader_catalog = 3\n").unwrap();
        assert!(matches!(
            read_configured_catalog(&configuration, &files),
            Err(ShaderCatalogReadError::SettingInvalid { key, .. })
                if key.to_string() == "ghostty.shader_catalog"
        ));
    }

    #[test]
    fn the_scan_lists_glsl_files_a_few_levels_deep_in_order() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let nested = root.join("a/b/c/d");
        fs::create_dir_all(&nested).unwrap();
        for file in [
            "zeta.glsl",
            "alpha.glsl",
            "notes.txt",
            "a/beta.glsl",
            "a/b/c/gamma.glsl",
            "a/b/c/d/too-deep.glsl",
        ] {
            fs::write(root.join(file), "").unwrap();
        }
        let listed: Vec<_> = shader_files_in(root)
            .into_iter()
            .map(|path| path.strip_prefix(root).unwrap().to_owned())
            .collect();
        assert_eq!(
            listed,
            ["a/b/c/gamma.glsl", "a/beta.glsl", "alpha.glsl", "zeta.glsl"].map(PathBuf::from)
        );
        assert_eq!(shader_files_in(&root.join("absent")), Vec::<PathBuf>::new());
    }
}
