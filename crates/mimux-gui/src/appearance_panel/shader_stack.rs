//! The shader stack as the panel shows it, in the order shaders run, and its changes under the
//! [shared catalog rules](mimux_models::ghostty::shader_catalog): keeping a shader of an
//! exclusive role replaces that role's shader, overlays turn on and off, and the strip's
//! highlighted card stands in for what the stack keeps for its role while the user browses.
//!
//! Shaders outside the catalog keep running after the catalog's when the stack changes, each
//! once and as many as fit, except those the Ghostty configuration lists as optional: a stack
//! writes each of its shaders as required, so an optional one whose file goes missing later would
//! stop every shader.

use std::{collections::HashSet, path::Path};

use mimux_models::ghostty::{
    AppearanceError, ShaderPath, ShaderStack,
    config::CustomShader,
    shader_catalog::{CatalogShaderIndex, ShaderCatalog, ShaderRole, ShaderSelection},
};

use super::StripCard;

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

/// The position among `entries` of the shader outside the catalog at `position` among them.
pub(super) fn outside_position(entries: &[StackEntry], position: usize) -> Option<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.catalog.is_none())
        .nth(position)
        .map(|(index, _)| index)
}

/// How many of `entries` lie outside the catalog.
pub(super) fn outside_count(entries: &[StackEntry]) -> usize {
    entries
        .iter()
        .filter(|entry| entry.catalog.is_none())
        .count()
}

/// `entries` keeping `card` for `role`: a shader in place of the exclusive role's, an overlay
/// turned on or off, or no shader for the role; `None` when the stack is full.
pub(super) fn kept(
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
    role: ShaderRole,
    card: StripCard,
) -> Option<Result<ShaderStack, AppearanceError>> {
    let mut selection = selection(entries, catalog);
    match card {
        StripCard::None => selection.set_role(catalog, role, None),
        StripCard::Shader(index) => {
            if !selection.toggle(catalog, index) {
                return None;
            }
        }
    }
    Some(stack(&selection, entries, catalog))
}

/// `entries` as the strip previews `card` for an exclusive `role`: a shader standing in for the
/// role's, or none; `None` when the card changes nothing, or for an overlay, which shows as the
/// stack keeps it until a key or click turns it on or off.
pub(super) fn previewing(
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
    role: ShaderRole,
    card: StripCard,
) -> Option<Result<ShaderStack, AppearanceError>> {
    if !role.is_exclusive() {
        return None;
    }
    let selection = selection(entries, catalog);
    let index = match card {
        StripCard::Shader(index) => Some(index),
        StripCard::None => None,
    };
    let preview = selection.with_highlighted(catalog, role, index);
    (preview != selection).then(|| stack(&preview, entries, catalog))
}

/// `entries` without any shader of `role`.
pub(super) fn cleared(
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
    role: ShaderRole,
) -> Result<ShaderStack, AppearanceError> {
    let mut selection = selection(entries, catalog);
    selection.set_role(catalog, role, None);
    stack(&selection, entries, catalog)
}

/// The card showing what `entries` keep for `role`: its shader, or none for an exclusive role
/// without one; the first overlay on, or `None` without one.
pub(super) fn kept_card(
    entries: &[StackEntry],
    catalog: &ShaderCatalog,
    role: ShaderRole,
) -> Option<StripCard> {
    let kept = entries
        .iter()
        .filter_map(|entry| entry.catalog)
        .find(|index| catalog.shader(*index).role == role)
        .map(StripCard::Shader);
    if role.is_exclusive() {
        Some(kept.unwrap_or(StripCard::None))
    } else {
        kept
    }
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
