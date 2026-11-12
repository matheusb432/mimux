//! The shader stack as the panel lists it, in the order shaders run, and its changes under the
//! [shared catalog rules](mimux_models::ghostty::shader_catalog): adding a shader of an exclusive
//! role replaces that role's shader, overlays compose, and a highlighted shader stands in for its
//! role's while the user browses.
//!
//! Shaders outside the catalog keep running after the catalog's when the stack changes, each
//! once and as many as fit, except those the Ghostty configuration lists as optional: a stack
//! writes each of its shaders as required, so an optional one whose file goes missing later would
//! stop every shader.

use std::{collections::HashSet, path::Path};

use mimux_models::ghostty::{
    AppearanceError, ShaderPath, ShaderStack,
    config::CustomShader,
    shader_catalog::{CatalogShaderIndex, ShaderCatalog, ShaderSelection},
};

/// One shader of a stack.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct StackEntry {
    /// The file's stem, as the catalog names shaders.
    pub(super) name: String,
    pub(super) path: ShaderPath,
    pub(super) catalog: Option<CatalogShaderIndex>,
    /// Whether the Ghostty configuration lists it with `?`, so a missing file skips it alone.
    pub(super) optional: bool,
}

/// The shaders `stack` runs, or without one those the Ghostty configuration runs, `inherited`,
/// matched to `catalog`.
pub(super) fn entries(
    stack: Option<&ShaderStack>,
    inherited: &[CustomShader],
    catalog: &ShaderCatalog,
) -> Vec<StackEntry> {
    let entry = |path: &ShaderPath, optional| StackEntry {
        name: stem(path.as_ref()),
        path: path.clone(),
        catalog: catalog.index_of(path),
        optional,
    };
    match stack {
        Some(stack) => stack
            .paths()
            .iter()
            .map(|path| entry(path, false))
            .collect(),
        None => inherited
            .iter()
            .map(|shader| entry(&shader.path, shader.optional))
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
        // Toggling an overlay listed twice would turn it off again.
        if !selection.contains(index) {
            selection.toggle(catalog, index);
        }
    }
    selection
}

/// The shaders of `entries` an edited stack keeps, in their order, without the one at
/// `position`.
pub(super) fn without(
    entries: &[StackEntry],
    position: usize,
) -> Result<ShaderStack, AppearanceError> {
    let mut paths = Vec::new();
    extend_kept(
        &mut paths,
        entries
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != position)
            .map(|(_, entry)| entry),
    );
    ShaderStack::try_new(paths)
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

/// The catalog's `selection` in stack order, then the shaders of `entries` outside the catalog
/// that an edited stack keeps.
fn stack(
    selection: &ShaderSelection,
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
) -> Result<ShaderStack, AppearanceError> {
    let mut paths = selection.stack(catalog)?.paths().to_vec();
    extend_kept(
        &mut paths,
        entries.iter().filter(|entry| entry.catalog.is_none()),
    );
    ShaderStack::try_new(paths)
}

/// Adds the shaders of `entries` an edited stack keeps to `paths` until it holds
/// [`ShaderStack::LENGTH_MAX`]: each once, and none outside the catalog that is optional.
fn extend_kept<'a>(paths: &mut Vec<ShaderPath>, entries: impl IntoIterator<Item = &'a StackEntry>) {
    for entry in entries {
        if paths.len() >= ShaderStack::LENGTH_MAX {
            return;
        }
        let kept = entry.catalog.is_some() || !entry.optional;
        if kept && !paths.contains(&entry.path) {
            paths.push(entry.path.clone());
        }
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
