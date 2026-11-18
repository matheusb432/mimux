//! What the Appearance panel draws: each value, the Ghostty configuration's in words, and its
//! marks; the list a row expands; and the notice.

use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{
        DesktopWindow, FontFamily, ShaderPath, Theme, ThemeSwatch,
        config::{CustomShader, CustomShaderAnimation, ShaderFrameRate},
        shader_catalog::{ShaderCatalog, ShaderRole},
    },
};

use super::{
    AppearanceField, AppearancePanel, AppearanceRow, CHOICE_ROWS_MAX, Expansion, STRIP_ROLES,
    StripCard, limited,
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
            shaders: self.shaders_view(
                &entries,
                &saved_entries,
                catalog,
                marks(AppearanceField::Shaders),
            ),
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

    /// The Shaders group: each role's row with what the draft keeps for it, then the shaders
    /// outside the catalog.
    fn shaders_view(
        &self,
        entries: &[StackEntry],
        saved_entries: &[StackEntry],
        catalog: &ShaderCatalog,
        marks: FieldMarks,
    ) -> ShadersView {
        let kept = |entries: &[StackEntry], role: ShaderRole| -> Vec<ChosenShaderView> {
            entries
                .iter()
                .filter_map(|entry| entry.catalog)
                .map(|index| catalog.shader(index))
                .filter(|shader| shader.role == role)
                .map(|shader| ChosenShaderView {
                    title: shader_title(&shader.name),
                    path: shader.path.clone(),
                })
                .collect()
        };
        let open = match &self.expansion {
            Some(Expansion::Shaders { role, .. }) => Some(*role),
            _ => None,
        };
        let saved_names = shader_stack::names(saved_entries);
        ShadersView {
            roles: STRIP_ROLES
                .into_iter()
                .map(|role| {
                    let chosen = kept(entries, role);
                    ShaderRoleRowView {
                        role,
                        title: role_title(role),
                        caption: role_caption(role),
                        unsaved: chosen != kept(saved_entries, role),
                        chosen,
                        open: open == Some(role),
                    }
                })
                .collect(),
            outside: entries
                .iter()
                .filter(|entry| entry.catalog.is_none())
                .map(|entry| OutsideShaderView {
                    name: entry.name.clone(),
                    unsaved: !saved_names.contains(entry.name.as_str()),
                })
                .collect(),
            inherited: shaders_label(&self.inherited().shaders),
            marks,
        }
    }

    /// The strip on `role` with `highlighted` previewing.
    fn strip_view(
        &self,
        role: ShaderRole,
        highlighted: StripCard,
        entries: &[StackEntry],
    ) -> ShaderStripView {
        let shaders = &self.choices.shaders;
        let notice = shaders.failure_notice("shaders").or_else(|| {
            shaders
                .list()
                .and_then(|load| load.failure.as_ref())
                .map(|failure| format!("Every shader is an overlay: {failure:#}"))
        });
        let Some(catalog) = self.catalog() else {
            return ShaderStripView {
                role,
                tabs: STRIP_ROLES
                    .into_iter()
                    .map(|role| StripTabView {
                        role,
                        title: role_title(role),
                        count: 0,
                    })
                    .collect(),
                cards: Vec::new(),
                highlighted: None,
                loading: shaders.reading(),
                notice,
            };
        };
        let selection = shader_stack::selection(entries, catalog);
        let kept = shader_stack::kept_card(entries, catalog, role);
        let cards = self
            .strip_cards(role)
            .into_iter()
            .map(|card| {
                let shader = match card {
                    StripCard::Shader(index) => Some(catalog.shader(index)),
                    StripCard::None => None,
                };
                StripCardView {
                    card,
                    title: shader
                        .map_or_else(|| "None".to_owned(), |shader| shader_title(&shader.name)),
                    path: shader.map(|shader| shader.path.clone()),
                    kept: match card {
                        StripCard::Shader(index) => selection.contains(index),
                        StripCard::None => kept == Some(StripCard::None),
                    },
                    highlighted: card == highlighted,
                }
            })
            .collect();
        let highlighted = match highlighted {
            StripCard::Shader(index) => catalog.get(index).map(|shader| StripDescriptionView {
                title: shader_title(&shader.name),
                description: shader.description.clone(),
            }),
            StripCard::None => Some(StripDescriptionView {
                title: "None".to_owned(),
                description: format!("No {} shader", role_title(role).to_lowercase()),
            }),
        };
        ShaderStripView {
            role,
            tabs: STRIP_ROLES
                .into_iter()
                .map(|role| StripTabView {
                    role,
                    title: role_title(role),
                    count: catalog.role_shaders(role).count(),
                })
                .collect(),
            cards,
            highlighted,
            loading: false,
            notice,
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
            Expansion::Shaders { role, highlighted } => {
                ExpandedView::Shaders(self.strip_view(*role, *highlighted, entries))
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
    /// The edited window's shaders by role.
    pub shaders: ShadersView,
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

/// The Shaders group: each role's row, then the shaders outside the catalog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShadersView {
    /// In [`STRIP_ROLES`] order.
    pub roles: Vec<ShaderRoleRowView>,
    /// Shaders the stack runs that the catalog does not list, after the catalog's.
    pub outside: Vec<OutsideShaderView>,
    /// The Ghostty configuration's shaders in words.
    pub inherited: String,
    pub marks: FieldMarks,
}

/// A role's row: what it does and the shaders the draft keeps for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShaderRoleRowView {
    pub role: ShaderRole,
    pub title: &'static str,
    pub caption: &'static str,
    /// In stack order; overlays may be several, other roles hold one at most.
    pub chosen: Vec<ChosenShaderView>,
    /// The saved choices keep other shaders for the role.
    pub unsaved: bool,
    /// The strip shows the role.
    pub open: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChosenShaderView {
    pub title: String,
    /// Names the shader's picture.
    pub path: ShaderPath,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutsideShaderView {
    /// The file's stem.
    pub name: String,
    /// The saved stack lacks the shader.
    pub unsaved: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExpandedView {
    Fonts(ChoiceListView<FontFamily>),
    Themes(ChoiceListView<ThemeChoice>),
    /// The shader strip over the terminal.
    Shaders(ShaderStripView),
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

/// The strip over the terminal: a tab per role, the open role's cards, and the highlighted
/// card's words.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShaderStripView {
    pub role: ShaderRole,
    /// In [`STRIP_ROLES`] order.
    pub tabs: Vec<StripTabView>,
    /// None first for an exclusive role, then the role's shaders by title.
    pub cards: Vec<StripCardView>,
    pub highlighted: Option<StripDescriptionView>,
    /// The catalog is still being read for the first time.
    pub loading: bool,
    /// Why the catalog could not be read, or why every shader is an overlay.
    pub notice: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StripTabView {
    pub role: ShaderRole,
    pub title: &'static str,
    /// The catalog's shaders of the role.
    pub count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StripCardView {
    pub card: StripCard,
    pub title: String,
    /// The shader's file, which names its picture; none for the None card.
    pub path: Option<ShaderPath>,
    /// The draft keeps the card.
    pub kept: bool,
    pub highlighted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StripDescriptionView {
    pub title: String,
    pub description: String,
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
        ShaderFrameRate::Target(target) => format!("{target} fps or more"),
        ShaderFrameRate::Uncapped => "Uncapped".to_owned(),
    }
}

fn font_label(font: Option<&FontFamily>) -> String {
    font.map_or(GHOSTTY_FONT, AsRef::as_ref).to_owned()
}

fn theme_label(theme: Option<&Theme>) -> String {
    theme.map_or(GHOSTTY_COLORS, AsRef::as_ref).to_owned()
}

/// A role as its row and tab name it.
#[must_use]
pub const fn role_title(role: ShaderRole) -> &'static str {
    match role {
        ShaderRole::Landscape => "Landscape",
        ShaderRole::Cursor => "Cursor",
        ShaderRole::Trail => "Trail",
        ShaderRole::Typing => "Typing",
        ShaderRole::Overlay => "Overlays",
    }
}

/// What a role's shaders do, in a few words.
const fn role_caption(role: ShaderRole) -> &'static str {
    match role {
        ShaderRole::Landscape => "A scene behind your text",
        ShaderRole::Cursor => "Restyles the cursor itself",
        ShaderRole::Trail => "Follows the cursor when it jumps",
        ShaderRole::Typing => "Sparks at the cursor as you type",
        ShaderRole::Overlay => "Effects over everything, any number",
    }
}

/// A catalog shader's name in words: its file stem with `_` and `-` as spaces and a leading
/// `cursor` dropped, which its role already says, starting with a capital.
#[must_use]
pub(super) fn shader_title(name: &str) -> String {
    let words = name.replace(['_', '-'], " ");
    let words = words.trim();
    let words = words
        .strip_prefix("cursor ")
        .filter(|rest| !rest.trim().is_empty())
        .unwrap_or(words);
    let mut characters = words.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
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
