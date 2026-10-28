//! The shader stack as the panel lists it, in the order shaders run, and its changes under the
//! [shared catalog rules](mimux_models::ghostty::shader_catalog): adding a shader of an exclusive
//! role replaces that role's shader, overlays compose, and a highlighted shader stands in for its
//! role's while the user browses.
//!
//! Shaders outside the catalog keep running after the catalog's when the stack changes. One the
//! Ghostty configuration names only by file, without a path, cannot join a stack the panel
//! changes.

use std::{collections::HashSet, ffi::OsStr, path::Path};

use mimux_models::ghostty::{
    AppearanceError, ShaderPath, ShaderStack,
    shader_catalog::{CatalogShaderIndex, ShaderCatalog, ShaderSelection},
};

/// One shader of a stack.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct StackEntry {
    /// The file's stem, as the catalog names shaders.
    pub(super) name: String,
    /// Absent for a shader the Ghostty configuration names only by file.
    pub(super) path: Option<ShaderPath>,
    pub(super) catalog: Option<CatalogShaderIndex>,
}

/// The shaders `stack` runs, or without one those the Ghostty configuration's `inherited` file
/// names run, matched to `catalog`.
pub(super) fn entries(
    stack: Option<&ShaderStack>,
    inherited: &[String],
    catalog: &ShaderCatalog,
) -> Vec<StackEntry> {
    match stack {
        Some(stack) => stack
            .paths()
            .iter()
            .map(|path| StackEntry {
                name: stem(path.as_ref()),
                path: Some(path.clone()),
                catalog: catalog
                    .indexed()
                    .find(|(_, shader)| shader.path == *path)
                    .map(|(index, _)| index),
            })
            .collect(),
        None => inherited
            .iter()
            .map(|file| {
                let found = catalog.indexed().find(|(_, shader)| {
                    shader.path.as_ref().file_name() == Some(OsStr::new(file.as_str()))
                });
                StackEntry {
                    name: stem(Path::new(file)),
                    path: found.map(|(_, shader)| shader.path.clone()),
                    catalog: found.map(|(index, _)| index),
                }
            })
            .collect(),
    }
}

/// The names of `entries`, to tell which shaders a stack adds to another.
pub(super) fn names(entries: &[StackEntry]) -> HashSet<&str> {
    entries.iter().map(|entry| entry.name.as_str()).collect()
}

/// The catalog shaders among `entries`.
pub(super) fn selection(entries: &[StackEntry], catalog: &ShaderCatalog) -> ShaderSelection {
    let mut selection = ShaderSelection::default();
    for index in entries.iter().filter_map(|entry| entry.catalog) {
        selection.toggle(catalog, index);
    }
    selection
}

/// `entries` without the one at `position`.
pub(super) fn without(
    entries: &[StackEntry],
    position: usize,
) -> Result<ShaderStack, AppearanceError> {
    ShaderStack::try_new(
        entries
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != position)
            .filter_map(|(_, entry)| entry.path.clone())
            .collect(),
    )
}

/// `entries` with `index` added, or removed when it is an overlay the stack holds; `None` when
/// the stack is full.
pub(super) fn toggled(
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
    index: CatalogShaderIndex,
) -> Option<Result<ShaderStack, AppearanceError>> {
    let mut selection = selection(entries, catalog);
    selection
        .toggle(catalog, index)
        .then(|| stack(&selection, entries, catalog))
}

/// `entries` with `index` standing in for its exclusive role's shader, as a highlighted shader
/// previews; an overlay changes nothing.
pub(super) fn highlighted(
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
    index: CatalogShaderIndex,
) -> Result<ShaderStack, AppearanceError> {
    let role = catalog.shader(index).role;
    let selection = selection(entries, catalog).with_highlighted(catalog, role, Some(index));
    stack(&selection, entries, catalog)
}

/// The catalog's `selection` in stack order, then the shaders of `entries` outside the catalog.
fn stack(
    selection: &ShaderSelection,
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
) -> Result<ShaderStack, AppearanceError> {
    let mut paths = selection.stack(catalog)?.paths().to_vec();
    paths.extend(
        entries
            .iter()
            .filter(|entry| entry.catalog.is_none())
            .filter_map(|entry| entry.path.clone()),
    );
    ShaderStack::try_new(paths)
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
