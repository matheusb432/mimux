//! What the Appearance panel draws: each value, the Ghostty configuration's in words, and its
//! marks; the list a row expands; and the notice.

use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{
        DesktopWindow, FontFamily, Theme, ThemeSwatch,
        config::{CustomShader, CustomShaderAnimation, ShaderFrameRate},
        shader_catalog::{CatalogShaderIndex, ShaderCatalog, ShaderRole},
    },
};

use super::{
    AppearanceField, AppearancePanel, AppearanceRow, CHOICE_ROWS_MAX, Expansion, limited,
    shader_stack::{self, StackEntry},
};
use crate::{
    appearance_choices::{ThemeChoice, search},
    desktop::appearance::AppearancePreview,
};

/// The face Ghostty draws without `font-family`.
const GHOSTTY_FONT: &str = "JetBrains Mono";
/// What the Theme row shows without a theme.
const GHOSTTY_COLORS: &str = "Default";

impl AppearancePanel {
    /// What the panel draws.
    #[must_use]
    pub fn view(&self) -> AppearancePanelView {
        let inherited = self.inherited();
        let window = self.edited_window;
        let (draft, saved) = (self.draft.get(window), self.saved.get(window));
        let marks = |field: AppearanceField| FieldMarks {
            custom: field.is_custom(draft),
            unsaved: field.differs(draft, saved),
        };
        let font = self.shown_font();
        let theme = self.shown_theme();
        let entries = self.stack_entries();
        let empty = ShaderCatalog::default();
        let catalog = self.catalog().unwrap_or(&empty);
        let saved_entries =
            shader_stack::entries(saved.shaders.as_ref(), &inherited.shaders, catalog);
        let saved_names = shader_stack::names(&saved_entries);
        AppearancePanelView {
            font: FieldView {
                value: font_label(font),
                inherited: font_label(inherited.font.as_ref()),
                marks: marks(AppearanceField::Font),
            },
            size: FieldView {
                value: self.shown_size_points(),
                inherited: format!("{} pt", inherited.font_size_points),
                marks: marks(AppearanceField::Size),
            },
            theme: FieldView {
                value: theme_label(theme),
                inherited: theme_label(inherited.theme.as_ref()),
                marks: marks(AppearanceField::Theme),
            },
            theme_swatch: theme.and_then(|theme| self.swatch(theme)),
            padding: FieldView {
                value: self.shown_padding_points(),
                inherited: format!("{} pt", inherited.padding_points),
                marks: marks(AppearanceField::Padding),
            },
            opacity: FieldView {
                value: self.shown_opacity_percent(),
                inherited: format!("{}%", inherited.opacity_percent),
                marks: marks(AppearanceField::Opacity),
            },
            edited_window: self.edited_window_view(),
            shaders: FieldView {
                value: entries
                    .iter()
                    .map(|entry| ShaderRowView {
                        name: entry.name.clone(),
                        role: entry.catalog.map(|index| catalog.shader(index).role),
                        added: !saved_names.contains(entry.name.as_str()),
                    })
                    .collect(),
                inherited: shaders_label(&inherited.shaders),
                marks: marks(AppearanceField::Shaders),
            },
            animation: FieldView {
                value: self.shown_animation(),
                inherited: animation_label(inherited.animate).to_owned(),
                marks: marks(AppearanceField::Animation),
            },
            shader_fps: FieldView {
                value: self.shown_shader_fps(),
                inherited: shader_fps_label(inherited.shader_fps),
                marks: marks(AppearanceField::ShaderFps),
            },
            tab_title: self.tab_title_mode(),
            expanded: self.expanded_view(font, theme, &entries),
            keyboard_row: self.keyboard.then_some(self.row),
            unsaved: self.unsaved(),
            previewing: self.state.preview == AppearancePreview::Editor,
            notice: match &self.error {
                Some(error) => Some(PanelNotice::Failed(error.clone())),
                None => (self.state.preview == AppearancePreview::OtherEditor)
                    .then_some(PanelNotice::OtherEditorPreviewing),
            },
        }
    }

    fn edited_window_view(&self) -> EditedWindowView {
        EditedWindowView {
            value: self.edited_window,
            unsaved: DesktopWindow::ALL
                .into_iter()
                .filter(|window| self.draft.get(*window) != self.saved.get(*window))
                .collect(),
        }
    }

    fn swatch(&self, theme: &Theme) -> Option<ThemeSwatch> {
        self.choices
            .themes
            .list()?
            .iter()
            .find(|choice| choice.theme == *theme)
            .map(|choice| choice.swatch.clone())
    }

    fn expanded_view(
        &self,
        font: Option<&FontFamily>,
        theme: Option<&Theme>,
        entries: &[StackEntry],
    ) -> Option<ExpandedView> {
        let inherited = self.inherited();
        let choices = &self.choices;
        Some(match self.expansion.as_ref()? {
            Expansion::Fonts { query } => {
                let matches = choices
                    .fonts
                    .list()
                    .map_or_else(Vec::new, |fonts| search(fonts, query, AsRef::as_ref));
                ExpandedView::Fonts(ChoiceListView {
                    query: query.clone(),
                    more: matches.len().saturating_sub(CHOICE_ROWS_MAX),
                    rows: limited(matches)
                        .into_iter()
                        .map(|choice| ChoiceRowView {
                            chosen: Some(choice) == font,
                            ghostty: Some(choice) == inherited.font.as_ref(),
                            choice: choice.clone(),
                        })
                        .collect(),
                    loading: choices.fonts.reading(),
                    failure: choices.fonts.failure_notice("fonts"),
                })
            }
            Expansion::Themes { query } => {
                let matches = choices.themes.list().map_or_else(Vec::new, |themes| {
                    search(themes, query, |choice| choice.theme.as_ref())
                });
                ExpandedView::Themes(ChoiceListView {
                    query: query.clone(),
                    more: matches.len().saturating_sub(CHOICE_ROWS_MAX),
                    rows: limited(matches)
                        .into_iter()
                        .map(|choice| ChoiceRowView {
                            chosen: Some(&choice.theme) == theme,
                            ghostty: Some(&choice.theme) == inherited.theme.as_ref(),
                            choice: choice.clone(),
                        })
                        .collect(),
                    loading: choices.themes.reading(),
                    failure: choices.themes.failure_notice("themes"),
                })
            }
            Expansion::Shaders { highlighted } => {
                let read_failure = choices.shaders.failure_notice("shaders");
                let Some(shaders) = choices.shaders.list() else {
                    return Some(ExpandedView::Shaders(ShaderCatalogView {
                        roles: Vec::new(),
                        loading: choices.shaders.reading(),
                        failure: None,
                        read_failure,
                    }));
                };
                let catalog = &shaders.catalog;
                let selection = shader_stack::selection(entries, catalog);
                ExpandedView::Shaders(ShaderCatalogView {
                    roles: catalog
                        .roles()
                        .into_iter()
                        .map(|role| ShaderRoleView {
                            role,
                            shaders: catalog
                                .role_shaders(role)
                                .map(|index| {
                                    let shader = catalog.shader(index);
                                    CatalogShaderView {
                                        index,
                                        name: shader.name.clone(),
                                        description: shader.description.clone(),
                                        in_stack: selection.contains(index),
                                        highlighted: *highlighted == Some(index),
                                    }
                                })
                                .collect(),
                        })
                        .collect(),
                    loading: false,
                    failure: shaders
                        .failure
                        .as_ref()
                        .map(|failure| format!("{failure:#}")),
                    read_failure,
                })
            }
        })
    }
}

/// What the panel draws.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppearancePanelView {
    pub font: FieldView<String>,
    pub size: FieldView<u16>,
    pub theme: FieldView<String>,
    /// The shown theme's colors, once the theme list is read.
    pub theme_swatch: Option<ThemeSwatch>,
    pub padding: FieldView<u16>,
    pub opacity: FieldView<u16>,
    pub edited_window: EditedWindowView,
    /// The edited window's stack in the order its shaders run.
    pub shaders: FieldView<Vec<ShaderRowView>>,
    /// When animated shaders draw on their own.
    pub animation: FieldView<CustomShaderAnimation>,
    /// How often animated shaders draw on their own.
    pub shader_fps: FieldView<ShaderFrameRate>,
    pub tab_title: TerminalTabTitleMode,
    pub expanded: Option<ExpandedView>,
    /// The keyboard's row, while the keyboard acted last.
    pub keyboard_row: Option<AppearanceRow>,
    pub unsaved: usize,
    /// Whether the windows show the panel's preview.
    pub previewing: bool,
    pub notice: Option<PanelNotice>,
}

/// The window whose values the panel edits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditedWindowView {
    pub value: DesktopWindow,
    /// The windows whose values the draft changes from the saved choices.
    pub unsaved: Vec<DesktopWindow>,
}

/// A value, the Ghostty configuration's in words, and its marks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldView<T> {
    pub value: T,
    pub inherited: String,
    pub marks: FieldMarks,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FieldMarks {
    /// The draft sets the value instead of keeping the Ghostty configuration's.
    pub custom: bool,
    /// The draft changes the value from the saved choices.
    pub unsaved: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShaderRowView {
    pub name: String,
    /// Absent for a shader outside the catalog.
    pub role: Option<ShaderRole>,
    /// The saved stack lacks the shader.
    pub added: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExpandedView {
    Fonts(ChoiceListView<FontFamily>),
    Themes(ChoiceListView<ThemeChoice>),
    Shaders(ShaderCatalogView),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChoiceListView<T> {
    pub query: String,
    pub rows: Vec<ChoiceRowView<T>>,
    /// Matches past [`CHOICE_ROWS_MAX`], which a narrower search reaches.
    pub more: usize,
    /// The list is still being read for the first time.
    pub loading: bool,
    /// Why the latest read of the list failed, and whether the rows are from an earlier one.
    pub failure: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChoiceRowView<T> {
    pub choice: T,
    /// The value the draft shows.
    pub chosen: bool,
    /// The Ghostty configuration's value.
    pub ghostty: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShaderCatalogView {
    pub roles: Vec<ShaderRoleView>,
    pub loading: bool,
    /// Why the configured catalog was not used, so every shader is an overlay.
    pub failure: Option<String>,
    /// Why the latest read of the shaders failed, and whether the roles are from an earlier one.
    pub read_failure: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShaderRoleView {
    pub role: ShaderRole,
    pub shaders: Vec<CatalogShaderView>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogShaderView {
    pub index: CatalogShaderIndex,
    pub name: String,
    pub description: String,
    pub in_stack: bool,
    pub highlighted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PanelNotice {
    /// The editor refused a request.
    Failed(String),
    /// Another editor, such as a settings picker or another window's panel, previews, so the
    /// panel's previews wait.
    OtherEditorPreviewing,
}

/// The words for when animated shaders draw on their own.
#[must_use]
pub const fn animation_label(animation: CustomShaderAnimation) -> &'static str {
    match animation {
        CustomShaderAnimation::Focused => "While focused",
        CustomShaderAnimation::Always => "Always",
        CustomShaderAnimation::Disabled => "Off",
    }
}

/// The words for how often animated shaders draw.
#[must_use]
pub fn shader_fps_label(rate: ShaderFrameRate) -> String {
    match rate {
        ShaderFrameRate::Target(target) => format!("Up to {target} fps"),
        ShaderFrameRate::Uncapped => "Uncapped".to_owned(),
    }
}

fn font_label(font: Option<&FontFamily>) -> String {
    font.map_or(GHOSTTY_FONT, AsRef::as_ref).to_owned()
}

fn theme_label(theme: Option<&Theme>) -> String {
    theme.map_or(GHOSTTY_COLORS, AsRef::as_ref).to_owned()
}

fn shaders_label(shaders: &[CustomShader]) -> String {
    if shaders.is_empty() {
        return "no shaders".to_owned();
    }
    shaders
        .iter()
        .map(|shader| {
            let path = shader.path.as_ref();
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
        })
        .collect::<Vec<_>>()
        .join(", ")
}
