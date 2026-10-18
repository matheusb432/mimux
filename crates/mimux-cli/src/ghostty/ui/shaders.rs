use std::{collections::BTreeSet, ffi::OsStr, iter, path::PathBuf};

use anyhow::Context as _;
use mimux_models::ghostty::{ShaderPath, ShaderStack};
use toml_edit::{DocumentMut, Item};

/// A shader's place in the stack. Every role except overlay holds one active shader; roles
/// run in declaration order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum ShaderRole {
    Trail,
    Overlay,
    Landscape,
    Typing,
    Cursor,
}

impl ShaderRole {
    const ALL: [Self; 5] = [
        Self::Trail,
        Self::Overlay,
        Self::Landscape,
        Self::Typing,
        Self::Cursor,
    ];

    pub(super) fn is_exclusive(self) -> bool {
        self != Self::Overlay
    }

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Trail => "trail",
            Self::Overlay => "overlay",
            Self::Landscape => "landscape",
            Self::Typing => "typing",
            Self::Cursor => "cursor",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == text)
    }
}

pub(super) struct CatalogShader {
    pub name: String,
    pub role: ShaderRole,
    pub description: String,
    /// Runs after every other role regardless of its own.
    pub render_last: bool,
    pub path: ShaderPath,
}

/// Shader files with their roles, grouped by role in stack order.
#[derive(Default)]
pub(super) struct ShaderCatalog {
    shaders: Vec<CatalogShader>,
}

impl ShaderCatalog {
    /// Reads a catalog in the shader picker format: `[[shaders]]` tables with `name`, `role`,
    /// `description`, and optional `render_last`. Entries without a file among `files` are
    /// skipped.
    pub(super) fn parse(text: &str, files: &[PathBuf]) -> anyhow::Result<Self> {
        let document: DocumentMut = text.parse().context("the shader catalog is not TOML")?;
        let tables = document
            .get("shaders")
            .and_then(Item::as_array_of_tables)
            .context("the shader catalog has no [[shaders]] tables")?;
        let mut shaders: Vec<CatalogShader> = Vec::new();
        let mut names = BTreeSet::new();
        for (position, table) in tables.iter().enumerate() {
            let text = |key| table.get(key).and_then(Item::as_str);
            let name = text("name")
                .with_context(|| format!("catalog shader {} has no name", position + 1))?;
            let role = text("role").and_then(ShaderRole::parse).with_context(|| {
                format!(
                    "shader `{name}` needs a role: trail, overlay, landscape, typing, or cursor"
                )
            })?;
            anyhow::ensure!(names.insert(name), "shader `{name}` is listed twice");
            let Some(file) = files
                .iter()
                .find(|file| file.file_stem() == Some(OsStr::new(name)))
            else {
                continue;
            };
            shaders.push(CatalogShader {
                name: name.to_owned(),
                role,
                description: text("description").unwrap_or_default().to_owned(),
                render_last: table
                    .get("render_last")
                    .and_then(Item::as_bool)
                    .unwrap_or(false),
                path: ShaderPath::try_new(file.clone())?,
            });
        }
        shaders.sort_by_key(|shader| shader.role);
        Ok(Self { shaders })
    }

    /// Lists every file as a composable overlay when no catalog assigns roles.
    pub(super) fn from_files(files: &[PathBuf]) -> Self {
        let shaders = files
            .iter()
            .filter_map(|file| {
                Some(CatalogShader {
                    name: file.file_stem()?.to_string_lossy().into_owned(),
                    role: ShaderRole::Overlay,
                    description: file.display().to_string(),
                    render_last: false,
                    path: ShaderPath::try_new(file.clone()).ok()?,
                })
            })
            .collect();
        Self { shaders }
    }

    pub(super) fn shaders(&self) -> &[CatalogShader] {
        &self.shaders
    }

    fn roles(&self) -> Vec<ShaderRole> {
        let mut roles: Vec<_> = self.shaders.iter().map(|shader| shader.role).collect();
        roles.dedup();
        roles
    }

    /// Selects the catalog shaders `stack` names; shaders outside the catalog are dropped.
    pub(super) fn selection_of(&self, stack: &ShaderStack) -> ShaderSelection {
        let mut selection = ShaderSelection::default();
        for path in stack.paths() {
            if let Some(index) = self.shaders.iter().position(|shader| shader.path == *path) {
                selection.enable(self, index);
            }
        }
        selection
    }

    /// Selects the catalog shaders whose files carry the imported configuration's names.
    pub(super) fn selection_of_names(&self, names: &[String]) -> ShaderSelection {
        let mut selection = ShaderSelection::default();
        for name in names {
            let index = self.shaders.iter().position(|shader| {
                shader.path.as_ref().file_name() == Some(OsStr::new(name.as_str()))
            });
            if let Some(index) = index {
                selection.enable(self, index);
            }
        }
        selection
    }
}

/// Active catalog shaders, with at most one per exclusive role.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct ShaderSelection {
    active: BTreeSet<usize>,
}

impl ShaderSelection {
    pub(super) fn contains(&self, index: usize) -> bool {
        self.active.contains(&index)
    }

    /// Adds a shader, replacing the active shader of its exclusive role; false when the stack
    /// is full.
    fn enable(&mut self, catalog: &ShaderCatalog, index: usize) -> bool {
        let role = catalog.shaders[index].role;
        if role.is_exclusive() {
            self.active
                .retain(|active| catalog.shaders[*active].role != role);
        }
        if self.active.len() >= ShaderStack::LENGTH_MAX {
            return false;
        }
        self.active.insert(index);
        true
    }

    fn set_role(&mut self, catalog: &ShaderCatalog, role: ShaderRole, index: Option<usize>) {
        self.active
            .retain(|active| catalog.shaders[*active].role != role);
        if let Some(index) = index {
            self.enable(catalog, index);
        }
    }

    /// Orders the selection by role, then moves `render_last` shaders after the rest.
    pub(super) fn stack(&self, catalog: &ShaderCatalog) -> anyhow::Result<ShaderStack> {
        let paths = [false, true]
            .into_iter()
            .flat_map(|render_last| {
                self.active
                    .iter()
                    .map(|index| &catalog.shaders[*index])
                    .filter(move |shader| shader.render_last == render_last)
                    .map(|shader| shader.path.clone())
            })
            .collect();
        Ok(ShaderStack::try_new(paths)?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ShaderRow {
    /// Turns an exclusive role off.
    None,
    Shader(usize),
}

impl ShaderRow {
    pub(super) const fn shader(self) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Shader(index) => Some(index),
        }
    }
}

/// Browses one role at a time. Highlighting a shader of an exclusive role previews it; Space
/// selects it, or toggles an overlay.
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
        let shaders = catalog
            .shaders
            .iter()
            .enumerate()
            .filter(|(_, shader)| shader.role == role)
            .map(|(index, _)| ShaderRow::Shader(index));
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
    pub(super) fn is_selected(&self, row: ShaderRow, rows: &[ShaderRow]) -> bool {
        match row {
            ShaderRow::Shader(index) => self.selection.contains(index),
            ShaderRow::None => !rows
                .iter()
                .filter_map(|row| row.shader())
                .any(|index| self.selection.contains(index)),
        }
    }

    fn selected_row_position(&self, catalog: &ShaderCatalog) -> usize {
        if !self.role().is_exclusive() {
            return 0;
        }
        let rows = self.rows(catalog);
        rows.iter()
            .position(|row| self.is_selected(*row, &rows))
            .unwrap_or(0)
    }

    /// The selection with the highlighted shader of an exclusive role in its role's place.
    pub(super) fn preview(&self, catalog: &ShaderCatalog) -> ShaderSelection {
        let mut preview = self.selection.clone();
        if self.role().is_exclusive() {
            preview.set_role(catalog, self.role(), self.highlighted(catalog).shader());
        }
        preview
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
        let role = self.role();
        let highlighted = self.highlighted(catalog);
        if role.is_exclusive() {
            self.selection.set_role(catalog, role, highlighted.shader());
            return true;
        }
        match highlighted.shader() {
            Some(index) if self.selection.active.remove(&index) => true,
            Some(index) => self.selection.enable(catalog, index),
            None => true,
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
    use super::*;

    pub(in crate::ghostty::ui) const CATALOG: &str = r#"saved = ["ignored"]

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
name = "stardust"
role = "trail"
description = "Stars"

[[shaders]]
name = "fireflies"
role = "overlay"
description = "Fireflies"

[[shaders]]
name = "aurora"
role = "overlay"
description = "Aurora"

[[shaders]]
name = "missing"
role = "landscape"
description = "No file"
"#;

    pub(in crate::ghostty::ui) fn files() -> Vec<PathBuf> {
        [
            "aurora",
            "fireflies",
            "glow",
            "stardust",
            "tail",
            "unlisted",
        ]
        .into_iter()
        .map(|name| PathBuf::from(format!("/shaders/{name}.glsl")))
        .collect()
    }

    fn catalog() -> ShaderCatalog {
        ShaderCatalog::parse(CATALOG, &files()).unwrap()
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
    fn catalogs_group_roles_in_stack_order_and_skip_missing_files() {
        let catalog = catalog();
        let listed: Vec<(&str, ShaderRole)> = catalog
            .shaders()
            .iter()
            .map(|shader| (shader.name.as_str(), shader.role))
            .collect();
        assert_eq!(
            listed,
            [
                ("tail", ShaderRole::Trail),
                ("stardust", ShaderRole::Trail),
                ("fireflies", ShaderRole::Overlay),
                ("aurora", ShaderRole::Overlay),
                ("glow", ShaderRole::Cursor),
            ]
        );
        for (text, expected) in [
            (
                "[[shaders]]\nname = \"a\"\nrole = \"sparkle\"",
                "needs a role",
            ),
            (
                "[[shaders]]\nname = \"a\"\nrole = \"trail\"\n[[shaders]]\nname = \"a\"\nrole = \"cursor\"",
                "listed twice",
            ),
            ("saved = []", "no [[shaders]]"),
        ] {
            let error = ShaderCatalog::parse(text, &files()).err().unwrap();
            assert!(error.to_string().contains(expected), "{error}");
        }
    }

    #[test]
    fn exclusive_roles_preview_the_highlight_and_select_it_on_space() {
        let catalog = catalog();
        let selection =
            catalog.selection_of_names(&["tail.glsl".to_owned(), "glow.glsl".to_owned()]);
        let mut editor = ShaderEditor::new(&catalog, selection).unwrap();
        assert_eq!(editor.role(), ShaderRole::Trail);
        assert_eq!(editor.highlighted(&catalog), ShaderRow::Shader(0));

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
    fn uncatalogued_files_are_overlays_and_stacks_round_trip_through_selections() {
        let catalog = ShaderCatalog::from_files(&files());
        assert!(
            catalog
                .shaders()
                .iter()
                .all(|shader| shader.role == ShaderRole::Overlay)
        );
        let stack = ShaderStack::try_new(vec![
            ShaderPath::try_new(PathBuf::from("/shaders/tail.glsl")).unwrap(),
            ShaderPath::try_new(PathBuf::from("/elsewhere/other.glsl")).unwrap(),
        ])
        .unwrap();
        assert_eq!(names(&catalog, &catalog.selection_of(&stack)), ["tail"]);
        assert!(ShaderEditor::new(&ShaderCatalog::default(), ShaderSelection::default()).is_none());
    }
}
