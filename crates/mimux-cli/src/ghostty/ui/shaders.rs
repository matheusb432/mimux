//! The shader stack editor's browsing: one role at a time, over the
//! [shared catalog rules](mimux_models::ghostty::shader_catalog).

use std::iter;

use mimux_models::ghostty::shader_catalog::{
    CatalogShaderIndex, ShaderCatalog, ShaderRole, ShaderSelection,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ShaderRow {
    /// Turns an exclusive role off.
    None,
    Shader(CatalogShaderIndex),
}

impl ShaderRow {
    pub(super) const fn shader(self) -> Option<CatalogShaderIndex> {
        match self {
            Self::None => None,
            Self::Shader(index) => Some(index),
        }
    }
}

/// Browses one role at a time. Highlighting a shader of an exclusive role previews it; Space
/// selects it into the draft, or toggles an overlay.
#[derive(Clone)]
pub(super) struct ShaderEditor {
    roles: Vec<ShaderRole>,
    role_position: usize,
    row_position: usize,
    pub selection: ShaderSelection,
}

impl ShaderEditor {
    /// Returns `None` for an empty catalog.
    pub(super) fn new(catalog: &ShaderCatalog, selection: ShaderSelection) -> Option<Self> {
        let roles = catalog.roles();
        if roles.is_empty() {
            return None;
        }
        let mut editor = Self {
            roles,
            role_position: 0,
            row_position: 0,
            selection,
        };
        editor.row_position = editor.selected_row_position(catalog);
        Some(editor)
    }

    pub(super) fn roles(&self) -> &[ShaderRole] {
        &self.roles
    }

    pub(super) fn role(&self) -> ShaderRole {
        self.roles[self.role_position]
    }

    pub(super) const fn row_position(&self) -> usize {
        self.row_position
    }

    pub(super) fn rows(&self, catalog: &ShaderCatalog) -> Vec<ShaderRow> {
        let role = self.role();
        let shaders = catalog.role_shaders(role).map(ShaderRow::Shader);
        if role.is_exclusive() {
            iter::once(ShaderRow::None).chain(shaders).collect()
        } else {
            shaders.collect()
        }
    }

    pub(super) fn highlighted(&self, catalog: &ShaderCatalog) -> ShaderRow {
        self.rows(catalog)[self.row_position]
    }

    /// The `None` row is selected when no shader of the role is.
    pub(super) fn is_selected(&self, catalog: &ShaderCatalog, row: ShaderRow) -> bool {
        match row {
            ShaderRow::Shader(index) => self.selection.contains(index),
            ShaderRow::None => self.selection.is_role_empty(catalog, self.role()),
        }
    }

    fn selected_row_position(&self, catalog: &ShaderCatalog) -> usize {
        if !self.role().is_exclusive() {
            return 0;
        }
        self.rows(catalog)
            .iter()
            .position(|row| self.is_selected(catalog, *row))
            .unwrap_or(0)
    }

    /// The selection with the highlighted shader of an exclusive role in its role's place.
    pub(super) fn preview(&self, catalog: &ShaderCatalog) -> ShaderSelection {
        self.selection
            .with_highlighted(catalog, self.role(), self.highlighted(catalog).shader())
    }

    pub(super) fn move_row(&mut self, catalog: &ShaderCatalog, forward: bool) {
        self.row_position = wrap(self.row_position, self.rows(catalog).len(), forward);
    }

    pub(super) fn move_to_row(&mut self, catalog: &ShaderCatalog, position: usize) {
        self.row_position = position.min(self.rows(catalog).len().saturating_sub(1));
    }

    pub(super) fn move_role(&mut self, catalog: &ShaderCatalog, forward: bool) {
        self.role_position = wrap(self.role_position, self.roles.len(), forward);
        self.row_position = self.selected_row_position(catalog);
    }

    pub(super) fn show_role(&mut self, catalog: &ShaderCatalog, position: usize) {
        self.role_position = position.min(self.roles.len() - 1);
        self.row_position = self.selected_row_position(catalog);
    }

    /// Selects the highlighted row of an exclusive role or toggles the highlighted overlay;
    /// false when the stack is already full.
    pub(super) fn select_highlighted(&mut self, catalog: &ShaderCatalog) -> bool {
        match self.highlighted(catalog) {
            ShaderRow::Shader(index) => self.selection.toggle(catalog, index),
            ShaderRow::None => {
                self.selection.set_role(catalog, self.role(), None);
                true
            }
        }
    }
}

fn wrap(position: usize, count: usize, forward: bool) -> usize {
    if count == 0 {
        0
    } else if forward {
        (position + 1) % count
    } else {
        position.checked_sub(1).unwrap_or(count - 1)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::PathBuf;

    use mimux_models::ghostty::{ShaderPath, shader_catalog::ShaderCatalogEntry};

    use super::*;

    /// The file of [`catalog`]'s shader `name`.
    pub(in crate::ghostty::ui) fn shader_path(name: &str) -> ShaderPath {
        ShaderPath::try_new(PathBuf::from(format!("/shaders/{name}.glsl"))).unwrap()
    }

    /// Trails `tail` (rendered last) and `stardust`, overlays `fireflies` and `aurora`, and the
    /// cursor `glow`.
    pub(in crate::ghostty::ui) fn catalog() -> ShaderCatalog {
        let entry = |name: &str, role, render_last| ShaderCatalogEntry {
            name: name.to_owned(),
            role,
            description: format!("{name} description"),
            render_last,
        };
        let files: Vec<PathBuf> = ["aurora", "fireflies", "glow", "stardust", "tail"]
            .into_iter()
            .map(|name| PathBuf::from(format!("/shaders/{name}.glsl")))
            .collect();
        ShaderCatalog::from_entries(
            vec![
                entry("glow", ShaderRole::Cursor, false),
                entry("tail", ShaderRole::Trail, true),
                entry("stardust", ShaderRole::Trail, false),
                entry("fireflies", ShaderRole::Overlay, false),
                entry("aurora", ShaderRole::Overlay, false),
            ],
            &files,
        )
        .unwrap()
    }

    fn names(catalog: &ShaderCatalog, selection: &ShaderSelection) -> Vec<String> {
        selection
            .stack(catalog)
            .unwrap()
            .paths()
            .iter()
            .map(|path| {
                path.as_ref()
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    #[test]
    fn exclusive_roles_preview_the_highlight_and_select_it_on_space() {
        let catalog = catalog();
        let selection = catalog.selection_of_paths(&[shader_path("tail"), shader_path("glow")]);
        let mut editor = ShaderEditor::new(&catalog, selection).unwrap();
        assert_eq!(editor.role(), ShaderRole::Trail);
        assert_eq!(names(&catalog, &editor.preview(&catalog)), ["glow", "tail"]);

        editor.move_row(&catalog, true);
        assert_eq!(
            names(&catalog, &editor.preview(&catalog)),
            ["stardust", "glow"]
        );
        assert_eq!(names(&catalog, &editor.selection), ["glow", "tail"]);

        editor.move_row(&catalog, true);
        assert_eq!(editor.highlighted(&catalog), ShaderRow::None);
        assert!(editor.select_highlighted(&catalog));
        assert_eq!(names(&catalog, &editor.selection), ["glow"]);
    }

    #[test]
    fn overlays_compose_without_previewing_and_render_last_shaders_run_last() {
        let catalog = catalog();
        let mut editor = ShaderEditor::new(&catalog, ShaderSelection::default()).unwrap();
        assert_eq!(editor.highlighted(&catalog), ShaderRow::None);
        editor.move_row(&catalog, true);
        editor.select_highlighted(&catalog);
        editor.move_role(&catalog, true);
        assert_eq!(editor.role(), ShaderRole::Overlay);
        editor.select_highlighted(&catalog);
        editor.move_row(&catalog, true);
        editor.select_highlighted(&catalog);
        assert_eq!(editor.preview(&catalog), editor.selection);
        assert_eq!(
            names(&catalog, &editor.selection),
            ["fireflies", "aurora", "tail"]
        );

        editor.select_highlighted(&catalog);
        assert_eq!(names(&catalog, &editor.selection), ["fireflies", "tail"]);
    }

    #[test]
    fn an_empty_catalog_has_no_editor() {
        assert!(ShaderEditor::new(&ShaderCatalog::default(), ShaderSelection::default()).is_none());
    }
}
