use thiserror::Error;

use super::FileIconKind;

const FILE_ICON_CATALOG_FORMAT: &str = "mimux-file-icon-catalog-v1";

type FileIconAssociations = Box<[(Box<str>, Box<str>)]>;

#[derive(Debug)]
pub(super) struct FileIconCatalog {
    catalog_id: Box<str>,
    file: Box<str>,
    folder: Box<str>,
    file_extensions: FileIconAssociations,
    file_names: FileIconAssociations,
    folder_names: FileIconAssociations,
}

impl FileIconCatalog {
    pub(super) fn parse(
        expected_catalog_id: &str,
        manifest: &str,
    ) -> Result<Self, FileIconCatalogError> {
        let mut lines = manifest.lines().enumerate();
        let (header_line, header) = lines.next().ok_or(FileIconCatalogError::MissingHeader)?;
        let (format, actual_catalog_id) = header
            .split_once('\t')
            .filter(|(_, catalog_id)| !catalog_id.contains('\t'))
            .ok_or(FileIconCatalogError::MalformedLine(header_line + 1))?;
        if format != FILE_ICON_CATALOG_FORMAT {
            return Err(FileIconCatalogError::UnsupportedFormat(format.to_owned()));
        }
        if actual_catalog_id != expected_catalog_id {
            return Err(FileIconCatalogError::UnexpectedCatalog {
                expected: expected_catalog_id.to_owned(),
                actual: actual_catalog_id.to_owned(),
            });
        }
        let file = parse_default_asset(&mut lines, "F")?;
        let folder = parse_default_asset(&mut lines, "D")?;
        validate_asset_name(file)?;
        validate_asset_name(folder)?;

        let mut file_extensions = Vec::new();
        let mut file_names = Vec::new();
        let mut folder_names = Vec::new();
        for (line_index, line) in lines {
            let line_number = line_index + 1;
            let mut fields = line.split('\t');
            let association_type = fields.next();
            let key = fields.next();
            let asset_name = fields.next();
            if fields.next().is_some() {
                return Err(FileIconCatalogError::MalformedLine(line_number));
            }
            let (Some(association_type), Some(key), Some(asset_name)) =
                (association_type, key, asset_name)
            else {
                return Err(FileIconCatalogError::MalformedLine(line_number));
            };
            let associations = match association_type {
                "e" => &mut file_extensions,
                "f" => &mut file_names,
                "d" => &mut folder_names,
                _ => return Err(FileIconCatalogError::MalformedLine(line_number)),
            };
            associations.push((key.to_owned(), asset_name.to_owned()));
        }

        Ok(Self {
            catalog_id: expected_catalog_id.into(),
            file: file.into(),
            folder: folder.into(),
            file_extensions: validate_associations("file extension", file_extensions)?,
            file_names: validate_associations("file name", file_names)?,
            folder_names: validate_associations("folder name", folder_names)?,
        })
    }

    pub(super) fn catalog_id(&self) -> &str {
        &self.catalog_id
    }

    pub(super) fn asset_name(&self, label: &str, kind: FileIconKind) -> &str {
        let label = label.to_lowercase();
        match kind {
            FileIconKind::File => association_asset_name(&self.file_names, &label)
                .or_else(|| self.file_extension_asset_name(&label))
                .unwrap_or(&self.file),
            FileIconKind::Folder => {
                association_asset_name(&self.folder_names, &label).unwrap_or(&self.folder)
            }
        }
    }

    fn file_extension_asset_name(&self, basename: &str) -> Option<&str> {
        let mut suffix = basename;
        loop {
            if let Some(asset_name) = association_asset_name(&self.file_extensions, suffix) {
                return Some(asset_name);
            }
            let dot_index = suffix.find('.')?;
            suffix = &suffix[dot_index + 1..];
        }
    }
}

fn parse_default_asset<'a>(
    lines: &mut impl Iterator<Item = (usize, &'a str)>,
    expected_type: &str,
) -> Result<&'a str, FileIconCatalogError> {
    let (line_index, line) = lines.next().ok_or(FileIconCatalogError::MissingDefaults)?;
    let line_number = line_index + 1;
    let mut fields = line.split('\t');
    if fields.next() != Some(expected_type) {
        return Err(FileIconCatalogError::MalformedLine(line_number));
    }
    let asset_name = fields
        .next()
        .ok_or(FileIconCatalogError::MalformedLine(line_number))?;
    if fields.next().is_some() {
        return Err(FileIconCatalogError::MalformedLine(line_number));
    }
    Ok(asset_name)
}

#[derive(Debug, Error)]
pub(super) enum FileIconCatalogError {
    #[error("file icon catalog header is missing")]
    MissingHeader,
    #[error("file icon catalog defaults are missing")]
    MissingDefaults,
    #[error("unsupported file icon catalog format: {0}")]
    UnsupportedFormat(String),
    #[error("file icon catalog line {0} is malformed")]
    MalformedLine(usize),
    #[error("expected file icon catalog {expected}, received {actual}")]
    UnexpectedCatalog { expected: String, actual: String },
    #[error("file icon {group} associations are not strictly sorted at {key}")]
    UnsortedAssociations { group: &'static str, key: String },
    #[error("file icon association key must be non-empty lowercase text: {0}")]
    InvalidAssociationKey(String),
    #[error("file icon asset name is unsafe: {0}")]
    InvalidAssetName(String),
}

fn validate_associations(
    group: &'static str,
    associations: Vec<(String, String)>,
) -> Result<FileIconAssociations, FileIconCatalogError> {
    let mut previous: Option<&str> = None;
    for (key, asset_name) in &associations {
        if key.is_empty() || key.to_lowercase() != key.as_str() {
            return Err(FileIconCatalogError::InvalidAssociationKey(key.clone()));
        }
        if previous.is_some_and(|previous| previous >= key.as_str()) {
            return Err(FileIconCatalogError::UnsortedAssociations {
                group,
                key: key.clone(),
            });
        }
        validate_asset_name(asset_name)?;
        previous = Some(key);
    }
    Ok(associations
        .into_iter()
        .map(|(key, asset_name)| (key.into(), asset_name.into()))
        .collect())
}

fn validate_asset_name(asset_name: &str) -> Result<(), FileIconCatalogError> {
    let valid = !asset_name.is_empty()
        && asset_name != "."
        && asset_name != ".."
        && asset_name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-' | b'.')
        });
    if valid {
        Ok(())
    } else {
        Err(FileIconCatalogError::InvalidAssetName(
            asset_name.to_owned(),
        ))
    }
}

fn association_asset_name<'a>(
    associations: &'a FileIconAssociations,
    key: &str,
) -> Option<&'a str> {
    associations
        .binary_search_by(|(name, _)| name.as_ref().cmp(key))
        .ok()
        .map(|index| associations[index].1.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATPPUCCIN_CATALOG: &str = include_str!("assets/catppuccin-v1.26.0/catalog.tsv");
    const MATERIAL_CATALOG: &str = include_str!("assets/material-icon-theme-v5.38.1/catalog.tsv");

    fn catppuccin_catalog() -> FileIconCatalog {
        FileIconCatalog::parse("catppuccin-v1.26.0", CATPPUCCIN_CATALOG).unwrap()
    }

    #[test]
    fn exact_file_names_override_compound_and_simple_extensions() {
        let catalog = catppuccin_catalog();

        assert_eq!(
            catalog.asset_name("vite.config.ts", FileIconKind::File),
            "vite"
        );
        assert_eq!(
            catalog.asset_name("button.spec.ts", FileIconKind::File),
            "typescript-test"
        );
        assert_eq!(
            catalog.asset_name("button.ts", FileIconKind::File),
            "typescript"
        );

        let material =
            FileIconCatalog::parse("material-icon-theme-v5.38.1", MATERIAL_CATALOG).unwrap();
        assert_eq!(
            material.asset_name(".ncurc.js", FileIconKind::File),
            "dependencies-update"
        );
    }

    #[test]
    fn catalogs_resolve_case_insensitively_and_use_their_defaults() {
        let catppuccin = catppuccin_catalog();
        let material =
            FileIconCatalog::parse("material-icon-theme-v5.38.1", MATERIAL_CATALOG).unwrap();

        assert_eq!(
            catppuccin.asset_name("TESTS", FileIconKind::Folder),
            "folder_tests"
        );
        assert_eq!(
            material.asset_name("src", FileIconKind::Folder),
            "folder-src"
        );
        assert_eq!(
            catppuccin.asset_name("unknown.mux", FileIconKind::File),
            "_file"
        );
        assert_eq!(
            material.asset_name("unknown.mux", FileIconKind::File),
            "file"
        );
    }

    #[test]
    fn curated_catalogs_preserve_common_developer_folder_semantics() {
        let catppuccin = catppuccin_catalog();
        let material =
            FileIconCatalog::parse("material-icon-theme-v5.38.1", MATERIAL_CATALOG).unwrap();

        assert_eq!(
            catppuccin.asset_name(".vscode", FileIconKind::Folder),
            "folder_config"
        );
        assert_eq!(
            catppuccin.asset_name("node_modules", FileIconKind::Folder),
            "folder_packages"
        );
        assert_eq!(
            material.asset_name(".github", FileIconKind::Folder),
            "folder-ci"
        );
        assert_eq!(
            material.asset_name("__tests__", FileIconKind::Folder),
            "folder-test"
        );
        assert_eq!(
            material.asset_name(".agents", FileIconKind::Folder),
            "folder-config"
        );
        assert_eq!(
            material.asset_name("skills", FileIconKind::Folder),
            "folder-plugin"
        );
        assert_eq!(
            material.asset_name("node_modules", FileIconKind::Folder),
            "folder-packages"
        );
    }

    #[test]
    fn heavy_material_icons_use_compact_semantic_fallbacks() {
        let material =
            FileIconCatalog::parse("material-icon-theme-v5.38.1", MATERIAL_CATALOG).unwrap();

        assert_eq!(
            material.asset_name(".travis.yml", FileIconKind::File),
            "pipeline"
        );
        assert_eq!(
            material.asset_name("gruntfile.js", FileIconKind::File),
            "taskfile"
        );
        assert_eq!(
            material.asset_name("index.php.bubble", FileIconKind::File),
            "php"
        );
        assert_eq!(
            material.asset_name("program.prg", FileIconKind::File),
            "file"
        );
    }

    #[test]
    fn catalog_identity_and_schema_are_validated() {
        assert!(matches!(
            FileIconCatalog::parse("other", CATPPUCCIN_CATALOG),
            Err(FileIconCatalogError::UnexpectedCatalog { .. })
        ));
        assert!(matches!(
            FileIconCatalog::parse(
                "catppuccin-v1.26.0",
                &CATPPUCCIN_CATALOG
                    .replace("mimux-file-icon-catalog-v1", "mimux-file-icon-catalog-v2")
            ),
            Err(FileIconCatalogError::UnsupportedFormat(_))
        ));
    }
}
