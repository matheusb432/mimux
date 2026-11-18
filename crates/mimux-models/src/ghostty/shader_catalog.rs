//! Shader files with the roles a catalog assigns them, and the rules that select a stack from
//! them, for the native Appearance panel and settings picker.

use std::{collections::BTreeSet, ffi::OsStr, path::PathBuf};

use thiserror::Error;

use super::{AppearanceError, ShaderPath, ShaderStack};

/// A shader's place in the stack. Every role except overlay holds one active shader; roles run
/// in declaration order.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ShaderRole {
    Trail,
    Overlay,
    Landscape,
    Typing,
    Cursor,
}

impl ShaderRole {
    pub const ALL: [Self; 5] = [
        Self::Trail,
        Self::Overlay,
        Self::Landscape,
        Self::Typing,
        Self::Cursor,
    ];

    /// Whether the role holds one active shader; overlays compose.
    #[must_use]
    pub fn is_exclusive(self) -> bool {
        self != Self::Overlay
    }

    /// Whether the role's shaders draw the cursor's movement or typing, so a preview needs the
    /// cursor to move for them to show anything.
    #[must_use]
    pub const fn follows_cursor(self) -> bool {
        matches!(self, Self::Trail | Self::Cursor | Self::Typing)
    }

    /// The name a catalog's `role` gives.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Trail => "trail",
            Self::Overlay => "overlay",
            Self::Landscape => "landscape",
            Self::Typing => "typing",
            Self::Cursor => "cursor",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.name() == name)
    }
}

/// A catalog's description of one shader, before it is matched to a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShaderCatalogEntry {
    /// The file stem of the shader it describes.
    pub name: String,
    pub role: ShaderRole,
    pub description: String,
    /// Runs after every other role regardless of its own.
    pub render_last: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogShader {
    pub name: String,
    pub role: ShaderRole,
    pub description: String,
    /// Runs after every other role regardless of its own.
    pub render_last: bool,
    pub path: ShaderPath,
}

/// A shader's position in the [`ShaderCatalog`] that produced it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CatalogShaderIndex(usize);

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ShaderCatalogError {
    #[error("shader `{name}` is listed twice")]
    NameRepeated { name: String },
    #[error("shader `{name}`: {error}")]
    Path {
        name: String,
        error: AppearanceError,
    },
}

/// Shader files with their roles, grouped by role in stack order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShaderCatalog {
    shaders: Vec<CatalogShader>,
}

impl ShaderCatalog {
    /// Gives each entry the file among `files` whose stem is its name; entries without one are
    /// skipped, so a catalog can describe shaders not installed.
    pub fn from_entries(
        entries: Vec<ShaderCatalogEntry>,
        files: &[PathBuf],
    ) -> Result<Self, ShaderCatalogError> {
        let mut names = BTreeSet::new();
        let mut shaders = Vec::new();
        for entry in entries {
            if !names.insert(entry.name.clone()) {
                return Err(ShaderCatalogError::NameRepeated { name: entry.name });
            }
            let Some(file) = files
                .iter()
                .find(|file| file.file_stem() == Some(OsStr::new(&entry.name)))
            else {
                continue;
            };
            let path = match ShaderPath::try_new(file.clone()) {
                Ok(path) => path,
                Err(error) => {
                    return Err(ShaderCatalogError::Path {
                        name: entry.name,
                        error,
                    });
                }
            };
            shaders.push(CatalogShader {
                name: entry.name,
                role: entry.role,
                description: entry.description,
                render_last: entry.render_last,
                path,
            });
        }
        shaders.sort_by_key(|shader| shader.role);
        Ok(Self { shaders })
    }

    /// Lists every file as a composable overlay, for when no catalog assigns roles.
    #[must_use]
    pub fn from_files(files: &[PathBuf]) -> Self {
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

    #[must_use]
    pub fn shaders(&self) -> &[CatalogShader] {
        &self.shaders
    }

    /// The shader at `index`, which must come from this catalog.
    #[must_use]
    pub fn shader(&self, index: CatalogShaderIndex) -> &CatalogShader {
        &self.shaders[index.0]
    }

    /// The shader at `index`, or `None` when `index` came from a catalog with fewer shaders.
    #[must_use]
    pub fn get(&self, index: CatalogShaderIndex) -> Option<&CatalogShader> {
        self.shaders.get(index.0)
    }

    /// The index of the shader whose file is `path`.
    #[must_use]
    pub fn index_of(&self, path: &ShaderPath) -> Option<CatalogShaderIndex> {
        self.shaders
            .iter()
            .position(|shader| shader.path == *path)
            .map(CatalogShaderIndex)
    }

    /// Every shader with its index, in stack order.
    pub fn indexed(&self) -> impl Iterator<Item = (CatalogShaderIndex, &CatalogShader)> {
        self.shaders
            .iter()
            .enumerate()
            .map(|(index, shader)| (CatalogShaderIndex(index), shader))
    }

    /// The shaders of `role`, in catalog order.
    pub fn role_shaders(&self, role: ShaderRole) -> impl Iterator<Item = CatalogShaderIndex> {
        self.indexed()
            .filter(move |(_, shader)| shader.role == role)
            .map(|(index, _)| index)
    }

    /// The roles holding a shader, in stack order.
    #[must_use]
    pub fn roles(&self) -> Vec<ShaderRole> {
        let mut roles: Vec<_> = self.shaders.iter().map(|shader| shader.role).collect();
        roles.dedup();
        roles
    }

    /// Selects the catalog shaders `stack` names; shaders outside the catalog are dropped.
    #[must_use]
    pub fn selection_of(&self, stack: &ShaderStack) -> ShaderSelection {
        self.selection_of_paths(stack.paths())
    }

    /// Selects the catalog shaders among `paths`, such as those a configuration runs; shaders
    /// outside the catalog are dropped.
    #[must_use]
    pub fn selection_of_paths(&self, paths: &[ShaderPath]) -> ShaderSelection {
        let mut selection = ShaderSelection::default();
        for index in paths.iter().filter_map(|path| self.index_of(path)) {
            selection.enable(self, index);
        }
        selection
    }
}

/// Active catalog shaders, with at most one per exclusive role and at most
/// [`ShaderStack::LENGTH_MAX`] in all.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShaderSelection {
    active: BTreeSet<CatalogShaderIndex>,
}

impl ShaderSelection {
    #[must_use]
    pub fn contains(&self, index: CatalogShaderIndex) -> bool {
        self.active.contains(&index)
    }

    /// Whether no shader of `role` is active.
    #[must_use]
    pub fn is_role_empty(&self, catalog: &ShaderCatalog, role: ShaderRole) -> bool {
        !self
            .active
            .iter()
            .any(|index| catalog.shader(*index).role == role)
    }

    /// Selects a shader of an exclusive role in place of its role's active one, or toggles an
    /// overlay; false when the stack is already full.
    pub fn toggle(&mut self, catalog: &ShaderCatalog, index: CatalogShaderIndex) -> bool {
        if catalog.shader(index).role.is_exclusive() || !self.active.remove(&index) {
            return self.enable(catalog, index);
        }
        true
    }

    /// Makes `index` the active shader of `role`, or turns the role off with `None`.
    pub fn set_role(
        &mut self,
        catalog: &ShaderCatalog,
        role: ShaderRole,
        index: Option<CatalogShaderIndex>,
    ) {
        self.active
            .retain(|active| catalog.shader(*active).role != role);
        if let Some(index) = index {
            self.enable(catalog, index);
        }
    }

    /// The selection with `index` standing in for its exclusive role's active shader, as a
    /// picker previews a highlighted shader; an overlay changes nothing.
    #[must_use]
    pub fn with_highlighted(
        &self,
        catalog: &ShaderCatalog,
        role: ShaderRole,
        index: Option<CatalogShaderIndex>,
    ) -> Self {
        let mut preview = self.clone();
        if role.is_exclusive() {
            preview.set_role(catalog, role, index);
        }
        preview
    }

    /// Orders the selection by role, then moves `render_last` shaders after the rest.
    pub fn stack(&self, catalog: &ShaderCatalog) -> Result<ShaderStack, AppearanceError> {
        let paths = [false, true]
            .into_iter()
            .flat_map(|render_last| {
                self.active
                    .iter()
                    .map(|index| catalog.shader(*index))
                    .filter(move |shader| shader.render_last == render_last)
                    .map(|shader| shader.path.clone())
            })
            .collect();
        ShaderStack::try_new(paths)
    }

    /// Adds a shader, replacing the active shader of its exclusive role; false when the stack
    /// is full.
    fn enable(&mut self, catalog: &ShaderCatalog, index: CatalogShaderIndex) -> bool {
        let role = catalog.shader(index).role;
        if role.is_exclusive() {
            self.active
                .retain(|active| catalog.shader(*active).role != role);
        }
        if self.active.len() >= ShaderStack::LENGTH_MAX {
            return false;
        }
        self.active.insert(index);
        true
    }
}

// Shader paths must be absolute, and these are only on Unix.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    fn entry(name: &str, role: ShaderRole, render_last: bool) -> ShaderCatalogEntry {
        ShaderCatalogEntry {
            name: name.to_owned(),
            role,
            description: format!("{name} description"),
            render_last,
        }
    }

    fn files() -> Vec<PathBuf> {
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
        ShaderCatalog::from_entries(
            vec![
                entry("glow", ShaderRole::Cursor, false),
                entry("tail", ShaderRole::Trail, true),
                entry("stardust", ShaderRole::Trail, false),
                entry("fireflies", ShaderRole::Overlay, false),
                entry("aurora", ShaderRole::Overlay, false),
                entry("missing", ShaderRole::Landscape, false),
            ],
            &files(),
        )
        .unwrap()
    }

    fn path(name: &str) -> ShaderPath {
        ShaderPath::try_new(PathBuf::from(format!("/shaders/{name}.glsl"))).unwrap()
    }

    fn index(catalog: &ShaderCatalog, name: &str) -> CatalogShaderIndex {
        catalog
            .indexed()
            .find(|(_, shader)| shader.name == name)
            .unwrap()
            .0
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
        assert_eq!(
            catalog.roles(),
            [ShaderRole::Trail, ShaderRole::Overlay, ShaderRole::Cursor]
        );
        let trails: Vec<_> = catalog.role_shaders(ShaderRole::Trail).collect();
        assert_eq!(
            trails,
            [index(&catalog, "tail"), index(&catalog, "stardust")]
        );
        assert_eq!(
            ShaderCatalog::from_entries(
                vec![
                    entry("a", ShaderRole::Trail, false),
                    entry("a", ShaderRole::Cursor, false)
                ],
                &files()
            ),
            Err(ShaderCatalogError::NameRepeated {
                name: "a".to_owned()
            })
        );
        assert!(matches!(
            ShaderCatalog::from_entries(
                vec![entry("relative", ShaderRole::Trail, false)],
                &[PathBuf::from("relative.glsl")]
            ),
            Err(ShaderCatalogError::Path { .. })
        ));
    }

    #[test]
    fn roles_round_trip_their_names_and_only_trails_cursors_and_typing_follow_the_cursor() {
        for role in ShaderRole::ALL {
            assert_eq!(ShaderRole::from_name(role.name()), Some(role));
        }
        assert_eq!(ShaderRole::from_name("sparkle"), None);
        let following: Vec<_> = ShaderRole::ALL
            .into_iter()
            .filter(|role| role.follows_cursor())
            .collect();
        assert_eq!(
            following,
            [ShaderRole::Trail, ShaderRole::Typing, ShaderRole::Cursor]
        );
    }

    #[test]
    fn exclusive_roles_hold_one_shader_and_highlights_stand_in_for_them() {
        let catalog = catalog();
        let mut selection = catalog.selection_of_paths(&[path("tail"), path("glow")]);
        assert_eq!(names(&catalog, &selection), ["glow", "tail"]);
        let stardust = index(&catalog, "stardust");
        assert_eq!(
            names(
                &catalog,
                &selection.with_highlighted(&catalog, ShaderRole::Trail, Some(stardust))
            ),
            ["stardust", "glow"]
        );
        let fireflies = index(&catalog, "fireflies");
        assert_eq!(
            selection.with_highlighted(&catalog, ShaderRole::Overlay, Some(fireflies)),
            selection
        );

        assert!(selection.toggle(&catalog, stardust));
        assert!(selection.toggle(&catalog, stardust));
        assert_eq!(names(&catalog, &selection), ["stardust", "glow"]);
        selection.set_role(&catalog, ShaderRole::Trail, None);
        assert!(selection.is_role_empty(&catalog, ShaderRole::Trail));
        assert_eq!(names(&catalog, &selection), ["glow"]);
    }

    #[test]
    fn overlays_compose_and_render_last_shaders_run_last() {
        let catalog = catalog();
        let mut selection = ShaderSelection::default();
        for name in ["tail", "fireflies", "aurora"] {
            assert!(selection.toggle(&catalog, index(&catalog, name)));
        }
        assert_eq!(names(&catalog, &selection), ["fireflies", "aurora", "tail"]);
        assert!(selection.toggle(&catalog, index(&catalog, "aurora")));
        assert_eq!(names(&catalog, &selection), ["fireflies", "tail"]);
    }

    #[test]
    fn a_full_stack_refuses_another_overlay() {
        let files: Vec<PathBuf> = (0..=ShaderStack::LENGTH_MAX)
            .map(|position| PathBuf::from(format!("/shaders/{position}.glsl")))
            .collect();
        let catalog = ShaderCatalog::from_files(&files);
        let mut selection = ShaderSelection::default();
        let indices: Vec<_> = catalog.role_shaders(ShaderRole::Overlay).collect();
        for index in &indices[..ShaderStack::LENGTH_MAX] {
            assert!(selection.toggle(&catalog, *index));
        }
        assert!(!selection.toggle(&catalog, indices[ShaderStack::LENGTH_MAX]));
        assert_eq!(
            selection.stack(&catalog).unwrap().paths().len(),
            ShaderStack::LENGTH_MAX
        );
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
    }

    #[test]
    fn shaders_are_found_by_file_and_an_index_from_a_longer_catalog_finds_none() {
        let catalog = catalog();
        let tail = ShaderPath::try_new(PathBuf::from("/shaders/tail.glsl")).unwrap();
        let tail_index = catalog.index_of(&tail).unwrap();
        assert_eq!(catalog.get(tail_index).unwrap().name, "tail");
        let unlisted = ShaderPath::try_new(PathBuf::from("/shaders/unlisted.glsl")).unwrap();
        assert_eq!(catalog.index_of(&unlisted), None);

        let shorter = ShaderCatalog::from_files(&files()[..1]);
        let last = catalog.indexed().last().unwrap().0;
        assert_eq!(shorter.get(last), None);
    }
}
