//! The Appearance panel's rules, without a toolkit, after the MUX-0287 grouped list pick: one
//! draft of every appearance choice over the values the user's Ghostty configuration resolves
//! to, which values the draft customizes (`custom ↺`) and which differ from the saved choices
//! (unsaved), the row the keyboard is on and the list a row expands in place, and the requests
//! the window sends its [`AppearanceEditor`] one at a time.
//!
//! The window applies [`AppearanceCommand`]s and draws [`AppearancePanel::view`]. Every change
//! of what the windows should preview bumps [`AppearancePanel::revision`]; the window waits
//! [`PREVIEW_DEBOUNCE`] after the last one, calls [`AppearancePanel::preview_due`], and sends
//! [`AppearancePanel::next_request`] until none is left, reporting each answer through
//! [`AppearancePanel::finished`]. Tab title is the server's setting every client shares: it
//! applies at once and stays out of the draft.
//!
//! [`AppearanceEditor`]: crate::desktop::appearance::AppearanceEditor

mod requests;
mod shader_stack;

use std::time::Duration;

use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{
        Appearance, AppearanceError, FontFamily, FontSize, InheritedAppearance, Opacity, Padding,
        ShaderStack, Theme, ThemeSwatch,
        config::ShaderFrameRate,
        shader_catalog::{CatalogShaderIndex, ShaderCatalog, ShaderRole},
    },
};

pub use self::requests::EditorRequest;
use self::{
    requests::{InFlight, RequestQueue, Waiting},
    shader_stack::StackEntry,
};
use crate::{
    appearance_choices::{AppearanceChoices, ThemeChoice, search},
    desktop::appearance::{AppearancePreview, AppearanceState},
};

/// How long the draft stays unchanged before the windows preview it.
pub const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(200);
/// Rows an expanded font or theme list shows at most; a search reaches the rest.
pub const CHOICE_ROWS_MAX: usize = 400;
/// Bounds what a font or theme search holds.
pub const QUERY_CHARS_MAX: usize = 64;
/// How far a key moves the opacity, in percent.
const OPACITY_STEP_PERCENT: u16 = 5;
/// The face Ghostty draws without `font-family`.
const GHOSTTY_FONT: &str = "JetBrains Mono";
/// What the Theme row shows without a theme.
const GHOSTTY_COLORS: &str = "Default";

/// A value the draft can customize over the Ghostty configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppearanceField {
    Font,
    Size,
    Theme,
    Padding,
    Opacity,
    Shaders,
    Animation,
    ShaderFps,
}

impl AppearanceField {
    pub const ALL: [Self; 8] = [
        Self::Font,
        Self::Size,
        Self::Theme,
        Self::Padding,
        Self::Opacity,
        Self::Shaders,
        Self::Animation,
        Self::ShaderFps,
    ];

    /// Whether `appearance` sets the value instead of keeping the Ghostty configuration's.
    #[must_use]
    pub const fn is_custom(self, appearance: &Appearance) -> bool {
        match self {
            Self::Font => appearance.font.is_some(),
            Self::Size => appearance.font_size.is_some(),
            Self::Theme => appearance.theme.is_some(),
            Self::Padding => appearance.padding.is_some(),
            Self::Opacity => appearance.opacity.is_some(),
            Self::Shaders => appearance.shaders.is_some(),
            Self::Animation => appearance.animate.is_some(),
            Self::ShaderFps => appearance.shader_fps.is_some(),
        }
    }

    fn differs(self, left: &Appearance, right: &Appearance) -> bool {
        match self {
            Self::Font => left.font != right.font,
            Self::Size => left.font_size != right.font_size,
            Self::Theme => left.theme != right.theme,
            Self::Padding => left.padding != right.padding,
            Self::Opacity => left.opacity != right.opacity,
            Self::Shaders => left.shaders != right.shaders,
            Self::Animation => left.animate != right.animate,
            Self::ShaderFps => left.shader_fps != right.shader_fps,
        }
    }

    fn inherit(self, appearance: &mut Appearance) {
        match self {
            Self::Font => appearance.font = None,
            Self::Size => appearance.font_size = None,
            Self::Theme => appearance.theme = None,
            Self::Padding => appearance.padding = None,
            Self::Opacity => appearance.opacity = None,
            Self::Shaders => appearance.shaders = None,
            Self::Animation => appearance.animate = None,
            Self::ShaderFps => appearance.shader_fps = None,
        }
    }
}

/// A row of the panel, in the keyboard's order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppearanceRow {
    Font,
    Size,
    Theme,
    Padding,
    Opacity,
    Shaders,
    /// The shader at this position of the stack.
    Shader(usize),
    AddShader,
    Animation,
    ShaderFps,
    TabTitle,
}

impl AppearanceRow {
    /// The value the row shows; a shader of the stack belongs to the Shaders value.
    #[must_use]
    pub const fn field(self) -> Option<AppearanceField> {
        match self {
            Self::Font => Some(AppearanceField::Font),
            Self::Size => Some(AppearanceField::Size),
            Self::Theme => Some(AppearanceField::Theme),
            Self::Padding => Some(AppearanceField::Padding),
            Self::Opacity => Some(AppearanceField::Opacity),
            Self::Shaders | Self::Shader(_) | Self::AddShader => Some(AppearanceField::Shaders),
            Self::Animation => Some(AppearanceField::Animation),
            Self::ShaderFps => Some(AppearanceField::ShaderFps),
            Self::TabTitle => None,
        }
    }
}

/// What the user asks of the panel, from the keyboard or the pointer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppearanceCommand {
    /// Moves the keyboard to the previous row; in an expanded font or theme list, chooses the
    /// previous match, and in the shader catalog, highlights the previous shader.
    Up,
    Down,
    /// Steps the keyboard row's value back.
    Left,
    Right,
    /// Expands or collapses the keyboard row's list, or adds the highlighted catalog shader.
    Activate,
    /// Returns the keyboard row's value to the Ghostty configuration's, or removes the row's
    /// shader from the stack.
    Reset,
    /// Collapses the expanded list, or else closes the panel.
    Dismiss,
    Save,
    /// Drops the unsaved changes.
    Revert,
    /// Expands or collapses `row`'s list: fonts, themes, or the shader catalog.
    ToggleList(AppearanceRow),
    /// Replaces the expanded font or theme list's search.
    Search(String),
    ChooseFont(FontFamily),
    ChooseTheme(Theme),
    Inherit(AppearanceField),
    /// Steps `row`'s value, back or `forward`.
    Step {
        row: AppearanceRow,
        forward: bool,
    },
    SetOpacity(Opacity),
    SetAnimation(bool),
    SetShaderFps(ShaderFrameRate),
    SetTabTitle(TerminalTabTitleMode),
    /// Removes the shader at this position of the stack.
    RemoveShader(usize),
    /// Adds a catalog shader, replacing its exclusive role's, or removes an overlay the stack
    /// holds.
    AddShader(CatalogShaderIndex),
    HighlightShader(CatalogShaderIndex),
}

/// What the window does for a command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelEffect {
    ClosePanel,
}

/// The list a row expands in place.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Expansion {
    Fonts {
        query: String,
    },
    Themes {
        query: String,
    },
    /// The shader catalog by role; the highlighted shader previews in its role's place.
    Shaders {
        highlighted: Option<CatalogShaderIndex>,
    },
}

/// The panel's state between the window's commands and the editor's answers.
pub struct AppearancePanel {
    state: AppearanceState,
    /// The saved choices, as the panel last learned them.
    saved: Appearance,
    draft: Appearance,
    choices: Option<AppearanceChoices>,
    row: AppearanceRow,
    /// Whether the keyboard acted last, which shows its row.
    keyboard: bool,
    expansion: Option<Expansion>,
    requests: RequestQueue,
    error: Option<String>,
    /// Counts changes of what the windows should preview.
    revision: u64,
    /// The revision a preview already covers, or that needs none.
    previewed: u64,
    /// The tab title mode asked for and not yet reported by the server.
    tab_title_asked: Option<TerminalTabTitleMode>,
}

impl AppearancePanel {
    /// A panel over the desktop's `state`, whose shown choices are the saved ones unless an
    /// editor previews.
    #[must_use]
    pub fn new(state: AppearanceState) -> Self {
        Self {
            saved: state.saved.clone(),
            draft: if state.preview == AppearancePreview::Editor {
                state.appearance.clone()
            } else {
                state.saved.clone()
            },
            state,
            choices: None,
            row: AppearanceRow::Font,
            keyboard: false,
            expansion: None,
            requests: RequestQueue::default(),
            error: None,
            revision: 0,
            previewed: 0,
            tab_title_asked: None,
        }
    }

    /// Follows the persisted choices independently of any preview. A draft without unsaved
    /// changes follows them.
    pub fn observe(&mut self, state: AppearanceState) {
        if self.draft == self.saved {
            self.draft.clone_from(&state.saved);
        }
        self.saved.clone_from(&state.saved);
        if self.tab_title_asked == Some(state.tab_title_mode) {
            self.tab_title_asked = None;
        }
        self.state = state;
    }

    /// Takes the lists the panel offers once they are read.
    pub fn set_choices(&mut self, choices: AppearanceChoices) {
        self.choices = Some(choices);
    }

    /// Starts showing: the keyboard on the first row, every list collapsed, and the Ghostty
    /// configuration's values read again.
    pub fn open(&mut self) {
        self.row = AppearanceRow::Font;
        self.keyboard = false;
        self.collapse();
        self.error = None;
        self.requests.push(Waiting::Refresh);
    }

    /// Stops showing; unsaved changes and the panel's preview go.
    pub fn close(&mut self) {
        self.collapse();
        // A preview reply can precede its state publication, so cached state cannot prove
        // there is no preview to release.
        self.revert();
    }

    /// Applies `command`; the window then redraws.
    pub fn command(&mut self, command: AppearanceCommand) -> Option<PanelEffect> {
        let preview_before = self.preview_appearance();
        let revision_before = self.revision;
        let effect = self.apply(command);
        if self.revision == revision_before && self.preview_appearance() != preview_before {
            self.revision += 1;
        }
        effect
    }

    fn apply(&mut self, command: AppearanceCommand) -> Option<PanelEffect> {
        self.keyboard = matches!(
            command,
            AppearanceCommand::Up
                | AppearanceCommand::Down
                | AppearanceCommand::Left
                | AppearanceCommand::Right
                | AppearanceCommand::Activate
                | AppearanceCommand::Reset
                | AppearanceCommand::Dismiss
        );
        match command {
            AppearanceCommand::Up => self.step_vertically(false),
            AppearanceCommand::Down => self.step_vertically(true),
            AppearanceCommand::Left => self.step_row(self.row, false),
            AppearanceCommand::Right => self.step_row(self.row, true),
            AppearanceCommand::Activate => self.activate(),
            AppearanceCommand::Reset => self.reset_row(),
            AppearanceCommand::Dismiss => {
                if self.expansion.is_none() {
                    return Some(PanelEffect::ClosePanel);
                }
                self.collapse();
            }
            AppearanceCommand::Save => self.save(),
            AppearanceCommand::Revert => self.revert(),
            AppearanceCommand::ToggleList(row) => {
                self.row = row;
                self.toggle_list();
            }
            AppearanceCommand::Search(query) => {
                let query: String = query.chars().take(QUERY_CHARS_MAX).collect();
                if let Some(
                    Expansion::Fonts { query: current } | Expansion::Themes { query: current },
                ) = &mut self.expansion
                {
                    *current = query;
                }
            }
            AppearanceCommand::ChooseFont(font) => {
                self.row = AppearanceRow::Font;
                self.draft.font = Some(font);
            }
            AppearanceCommand::ChooseTheme(theme) => {
                self.row = AppearanceRow::Theme;
                self.draft.theme = Some(theme);
            }
            AppearanceCommand::Inherit(field) => field.inherit(&mut self.draft),
            AppearanceCommand::Step { row, forward } => {
                self.row = row;
                self.step_row(row, forward);
            }
            AppearanceCommand::SetOpacity(opacity) => {
                self.row = AppearanceRow::Opacity;
                self.draft.opacity = Some(opacity);
            }
            AppearanceCommand::SetAnimation(animate) => {
                self.row = AppearanceRow::Animation;
                self.draft.animate = Some(animate);
            }
            AppearanceCommand::SetShaderFps(rate) => {
                self.row = AppearanceRow::ShaderFps;
                self.draft.shader_fps = Some(rate);
            }
            AppearanceCommand::SetTabTitle(mode) => {
                self.row = AppearanceRow::TabTitle;
                self.set_tab_title(mode);
            }
            AppearanceCommand::RemoveShader(position) => self.remove_shader(position),
            AppearanceCommand::AddShader(index) => {
                self.row = AppearanceRow::AddShader;
                self.expansion = Some(Expansion::Shaders {
                    highlighted: Some(index),
                });
                self.add_shader(index);
            }
            AppearanceCommand::HighlightShader(index) => {
                if let Some(Expansion::Shaders { highlighted }) = &mut self.expansion {
                    *highlighted = Some(index);
                }
            }
        }
        None
    }

    /// Counts changes of what the windows should preview; the window waits for it to settle.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Queues a preview once `revision` settled, unless it changed since or needs none.
    pub fn preview_due(&mut self, revision: u64) {
        if revision == self.revision && revision != self.previewed {
            self.previewed = revision;
            self.requests.push(Waiting::Preview);
        }
    }

    /// The next request for the editor, unless one is in flight. While another editor
    /// previews, requests that change what the windows show wait.
    pub fn next_request(&mut self) -> Option<EditorRequest> {
        let other_previews = self.state.preview == AppearancePreview::OtherEditor;
        let waiting = self
            .requests
            .take_next(|waiting| other_previews && waiting.previews())?;
        let (request, in_flight) = match waiting {
            Waiting::Refresh => (EditorRequest::Refresh, InFlight::Other),
            Waiting::Preview => (
                EditorRequest::Preview(self.preview_appearance()),
                InFlight::Other,
            ),
            Waiting::Save => (
                EditorRequest::Save(self.draft.clone()),
                InFlight::Save(self.draft.clone()),
            ),
            Waiting::Revert => (EditorRequest::Revert, InFlight::Other),
            Waiting::TabTitle(mode) => (EditorRequest::TabTitle(mode), InFlight::TabTitle(mode)),
        };
        self.requests.start(in_flight);
        Some(request)
    }

    /// Takes the editor's answer to the request in flight; a failure shows in the panel.
    pub fn finished(&mut self, answer: Result<(), String>) {
        let Some(finished) = self.requests.finish() else {
            return;
        };
        match (finished, answer) {
            (InFlight::Save(saved), Ok(())) => {
                if self.draft == self.saved {
                    self.draft.clone_from(&saved);
                }
                self.saved = saved;
                self.error = None;
            }
            (InFlight::TabTitle(_), Err(error)) => {
                self.tab_title_asked = None;
                self.error = Some(error);
            }
            (InFlight::TabTitle(_) | InFlight::Other, Ok(())) => {
                self.error = None;
            }
            (InFlight::Save(_) | InFlight::Other, Err(error)) => {
                self.error = Some(error);
            }
        }
    }

    /// Whether a previewed shader follows the cursor, so the terminal should move it for the
    /// shader to draw: while the shader catalog highlights a trail or cursor shader.
    #[must_use]
    pub fn cursor_motion(&self) -> bool {
        match (&self.expansion, &self.choices) {
            (
                Some(Expansion::Shaders {
                    highlighted: Some(index),
                }),
                Some(choices),
            ) => choices.shaders.catalog.shader(*index).role.follows_cursor(),
            _ => false,
        }
    }

    /// How many values the draft changes from the saved choices.
    #[must_use]
    pub fn unsaved(&self) -> usize {
        AppearanceField::ALL
            .into_iter()
            .filter(|field| field.differs(&self.draft, &self.saved))
            .count()
    }

    /// The draft, with a highlighted catalog shader standing in for its exclusive role's.
    #[must_use]
    pub fn preview_appearance(&self) -> Appearance {
        let mut appearance = self.draft.clone();
        if let Some(Expansion::Shaders {
            highlighted: Some(index),
        }) = &self.expansion
            && let Some(catalog) = self.catalog()
            && catalog.shader(*index).role.is_exclusive()
            && let Ok(stack) = shader_stack::highlighted(&self.stack_entries(), catalog, *index)
        {
            appearance.shaders = Some(stack);
        }
        appearance
    }

    #[must_use]
    pub const fn draft(&self) -> &Appearance {
        &self.draft
    }

    fn catalog(&self) -> Option<&ShaderCatalog> {
        self.choices
            .as_ref()
            .map(|choices| &choices.shaders.catalog)
    }

    fn inherited(&self) -> &InheritedAppearance {
        &self.state.inherited
    }

    /// The draft's stack, in the order its shaders run.
    fn stack_entries(&self) -> Vec<StackEntry> {
        let empty = ShaderCatalog::default();
        shader_stack::entries(
            self.draft.shaders.as_ref(),
            &self.inherited().shader_names,
            self.catalog().unwrap_or(&empty),
        )
    }

    fn rows(&self) -> Vec<AppearanceRow> {
        let shaders = (0..self.stack_entries().len()).map(AppearanceRow::Shader);
        [
            AppearanceRow::Font,
            AppearanceRow::Size,
            AppearanceRow::Theme,
            AppearanceRow::Padding,
            AppearanceRow::Opacity,
            AppearanceRow::Shaders,
        ]
        .into_iter()
        .chain(shaders)
        .chain([
            AppearanceRow::AddShader,
            AppearanceRow::Animation,
            AppearanceRow::ShaderFps,
            AppearanceRow::TabTitle,
        ])
        .collect()
    }

    fn step_vertically(&mut self, forward: bool) {
        match &self.expansion {
            Some(Expansion::Fonts { .. } | Expansion::Themes { .. }) => {
                self.choose_adjacent(forward);
            }
            Some(Expansion::Shaders { highlighted }) => {
                let highlighted = *highlighted;
                self.highlight_adjacent(highlighted, forward);
            }
            None => {
                let rows = self.rows();
                let position = rows.iter().position(|row| *row == self.row).unwrap_or(0);
                let next = if forward {
                    (position + 1).min(rows.len() - 1)
                } else {
                    position.saturating_sub(1)
                };
                self.row = rows[next];
            }
        }
    }

    /// Chooses the expanded list's match after or before the current value, or its first or
    /// last when the value is not among them.
    fn choose_adjacent(&mut self, forward: bool) {
        let Some(choices) = &self.choices else {
            return;
        };
        match &self.expansion {
            Some(Expansion::Fonts { query }) => {
                let matches = limited(search(&choices.fonts, query, AsRef::as_ref));
                let current = self.draft.font.as_ref().or(self.inherited().font.as_ref());
                if let Some(font) = adjacent(&matches, current, forward) {
                    self.draft.font = Some(font.clone());
                }
            }
            Some(Expansion::Themes { query }) => {
                let matches = limited(search(&choices.themes, query, |choice| {
                    choice.theme.as_ref()
                }));
                let names: Vec<&Theme> = matches.iter().map(|choice| &choice.theme).collect();
                let current = self
                    .draft
                    .theme
                    .as_ref()
                    .or(self.inherited().theme.as_ref());
                if let Some(theme) = adjacent(&names, current, forward) {
                    self.draft.theme = Some(theme.clone());
                }
            }
            Some(Expansion::Shaders { .. }) | None => {}
        }
    }

    fn highlight_adjacent(&mut self, highlighted: Option<CatalogShaderIndex>, forward: bool) {
        let Some(catalog) = self.catalog() else {
            return;
        };
        let indices: Vec<CatalogShaderIndex> = catalog.indexed().map(|(index, _)| index).collect();
        let next = adjacent(
            &indices.iter().collect::<Vec<_>>(),
            highlighted.as_ref(),
            forward,
        )
        .copied();
        if let (Some(next), Some(Expansion::Shaders { highlighted })) = (next, &mut self.expansion)
        {
            *highlighted = Some(next);
        }
    }

    /// Steps `row`'s value: numbers by one, opacity by [`OPACITY_STEP_PERCENT`], fonts and themes
    /// through their lists, and animation and the tab title through their choices.
    fn step_row(&mut self, row: AppearanceRow, forward: bool) {
        let inherited = &self.state.inherited;
        match row {
            AppearanceRow::Font => {
                let Some(choices) = &self.choices else {
                    return;
                };
                let current = self.draft.font.as_ref().or(inherited.font.as_ref());
                if let Some(font) = cycle(&choices.fonts, current, forward) {
                    self.draft.font = Some(font.clone());
                }
            }
            AppearanceRow::Theme => {
                let Some(choices) = &self.choices else {
                    return;
                };
                let names: Vec<&Theme> =
                    choices.themes.iter().map(|choice| &choice.theme).collect();
                let current = self.draft.theme.as_ref().or(inherited.theme.as_ref());
                if let Some(theme) = cycle(&names, current.as_ref(), forward) {
                    self.draft.theme = Some((*theme).clone());
                }
            }
            AppearanceRow::Size => {
                let points = self
                    .draft
                    .font_size
                    .as_ref()
                    .map_or(inherited.font_size_points, |size| *size.as_ref());
                let points = stepped(points, 1, forward).clamp(FontSize::MIN, FontSize::MAX);
                self.draft.font_size = FontSize::try_new(points).ok();
            }
            AppearanceRow::Padding => {
                let pixels = self
                    .draft
                    .padding
                    .as_ref()
                    .map_or(inherited.padding_pixels, |padding| *padding.as_ref());
                let pixels = stepped(pixels, 1, forward).clamp(Padding::MIN, Padding::MAX);
                self.draft.padding = Padding::try_new(pixels).ok();
            }
            AppearanceRow::Opacity => {
                let percent = self
                    .draft
                    .opacity
                    .as_ref()
                    .map_or(inherited.opacity_percent, |opacity| *opacity.as_ref());
                let percent = stepped(percent, OPACITY_STEP_PERCENT, forward)
                    .clamp(Opacity::MIN, Opacity::MAX);
                self.draft.opacity = Opacity::try_new(percent).ok();
            }
            AppearanceRow::Animation => {
                self.draft.animate = Some(!self.draft.animate.unwrap_or(inherited.animate));
            }
            AppearanceRow::ShaderFps => {
                let current = self.draft.shader_fps.unwrap_or(inherited.shader_fps);
                if let Some(rate) = cycle(&ShaderFrameRate::CHOICES, Some(&current), forward) {
                    self.draft.shader_fps = Some(*rate);
                }
            }
            AppearanceRow::TabTitle => {
                let current = self.tab_title_mode();
                if let Some(mode) = cycle(&TerminalTabTitleMode::ALL, Some(&current), forward) {
                    self.set_tab_title(*mode);
                }
            }
            AppearanceRow::Shaders | AppearanceRow::Shader(_) | AppearanceRow::AddShader => {}
        }
    }

    fn activate(&mut self) {
        match (&self.expansion, self.row) {
            (
                Some(Expansion::Shaders {
                    highlighted: Some(index),
                }),
                _,
            ) => {
                let index = *index;
                self.add_shader(index);
            }
            (Some(_), _)
            | (
                None,
                AppearanceRow::Font
                | AppearanceRow::Theme
                | AppearanceRow::Shaders
                | AppearanceRow::AddShader,
            ) => self.toggle_list(),
            (
                None,
                AppearanceRow::Animation | AppearanceRow::ShaderFps | AppearanceRow::TabTitle,
            ) => {
                self.step_row(self.row, true);
            }
            (
                None,
                AppearanceRow::Size
                | AppearanceRow::Padding
                | AppearanceRow::Opacity
                | AppearanceRow::Shader(_),
            ) => {}
        }
    }

    fn reset_row(&mut self) {
        match self.row {
            AppearanceRow::Shader(position) => self.remove_shader(position),
            row => {
                if let Some(field) = row.field() {
                    field.inherit(&mut self.draft);
                }
            }
        }
    }

    /// Expands the row's list, or collapses the expanded one.
    fn toggle_list(&mut self) {
        if self.expansion.is_some() {
            self.collapse();
            return;
        }
        self.expansion = match self.row {
            AppearanceRow::Font => Some(Expansion::Fonts {
                query: String::new(),
            }),
            AppearanceRow::Theme => Some(Expansion::Themes {
                query: String::new(),
            }),
            AppearanceRow::Shaders | AppearanceRow::AddShader => {
                self.row = AppearanceRow::AddShader;
                Some(Expansion::Shaders { highlighted: None })
            }
            _ => None,
        };
    }

    fn collapse(&mut self) {
        self.expansion = None;
    }

    fn set_tab_title(&mut self, mode: TerminalTabTitleMode) {
        if mode == self.tab_title_mode() {
            return;
        }
        self.tab_title_asked = Some(mode);
        self.requests.push(Waiting::TabTitle(mode));
    }

    fn tab_title_mode(&self) -> TerminalTabTitleMode {
        self.tab_title_asked.unwrap_or(self.state.tab_title_mode)
    }

    fn remove_shader(&mut self, position: usize) {
        let entries = self.stack_entries();
        if position >= entries.len() {
            return;
        }
        self.change_shaders(shader_stack::without(&entries, position));
        let remaining = entries.len() - 1;
        if let AppearanceRow::Shader(row) = self.row {
            self.row = match remaining.checked_sub(1) {
                Some(last) => AppearanceRow::Shader(row.min(last)),
                None => AppearanceRow::AddShader,
            };
        }
    }

    fn add_shader(&mut self, index: CatalogShaderIndex) {
        let Some(catalog) = self.catalog() else {
            return;
        };
        match shader_stack::toggled(&self.stack_entries(), catalog, index) {
            Some(stack) => self.change_shaders(stack),
            None => {
                self.error = Some(format!(
                    "A shader stack holds at most {} shaders",
                    ShaderStack::LENGTH_MAX
                ));
            }
        }
    }

    fn change_shaders(&mut self, stack: Result<ShaderStack, AppearanceError>) {
        match stack {
            Ok(stack) => self.draft.shaders = Some(stack),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn save(&mut self) {
        if self.draft != self.saved || self.state.preview == AppearancePreview::Editor {
            self.collapse();
            self.settle_preview();
            self.requests.push(Waiting::Save);
        }
    }

    fn revert(&mut self) {
        self.draft.clone_from(&self.saved);
        if let Some(Expansion::Shaders { highlighted }) = &mut self.expansion {
            *highlighted = None;
        }
        self.settle_preview();
        self.requests.push(Waiting::Revert);
    }

    /// Marks what the windows should preview as changed and as covered by the request the
    /// caller queues, which shows it.
    const fn settle_preview(&mut self) {
        self.revision += 1;
        self.previewed = self.revision;
    }

    /// What the panel draws.
    #[must_use]
    pub fn view(&self) -> AppearancePanelView {
        let inherited = self.inherited();
        let draft = &self.draft;
        let marks = |field: AppearanceField| FieldMarks {
            custom: field.is_custom(draft),
            unsaved: field.differs(draft, &self.saved),
        };
        let font = draft.font.as_ref().or(inherited.font.as_ref());
        let theme = draft.theme.as_ref().or(inherited.theme.as_ref());
        let size = draft
            .font_size
            .as_ref()
            .map_or(inherited.font_size_points, |size| *size.as_ref());
        let padding = draft
            .padding
            .as_ref()
            .map_or(inherited.padding_pixels, |padding| *padding.as_ref());
        let opacity = draft
            .opacity
            .as_ref()
            .map_or(inherited.opacity_percent, |opacity| *opacity.as_ref());
        let animate = draft.animate.unwrap_or(inherited.animate);
        let entries = self.stack_entries();
        let empty = ShaderCatalog::default();
        let catalog = self.catalog().unwrap_or(&empty);
        let saved_entries = shader_stack::entries(
            self.saved.shaders.as_ref(),
            &inherited.shader_names,
            catalog,
        );
        let saved_names = shader_stack::names(&saved_entries);
        AppearancePanelView {
            font: FieldView {
                value: font_label(font),
                inherited: font_label(inherited.font.as_ref()),
                marks: marks(AppearanceField::Font),
            },
            size: FieldView {
                value: size,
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
                value: padding,
                inherited: format!("{} px", inherited.padding_pixels),
                marks: marks(AppearanceField::Padding),
            },
            opacity: FieldView {
                value: opacity,
                inherited: format!("{}%", inherited.opacity_percent),
                marks: marks(AppearanceField::Opacity),
            },
            shaders: FieldView {
                value: entries
                    .iter()
                    .map(|entry| ShaderRowView {
                        name: entry.name.clone(),
                        role: entry.catalog.map(|index| catalog.shader(index).role),
                        added: !saved_names.contains(entry.name.as_str()),
                    })
                    .collect(),
                inherited: shader_names_label(&inherited.shader_names),
                marks: marks(AppearanceField::Shaders),
            },
            animation: FieldView {
                value: animate,
                inherited: animation_label(inherited.animate).to_owned(),
                marks: marks(AppearanceField::Animation),
            },
            shader_fps: FieldView {
                value: draft.shader_fps.unwrap_or(inherited.shader_fps),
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

    fn swatch(&self, theme: &Theme) -> Option<ThemeSwatch> {
        self.choices
            .as_ref()?
            .themes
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
        let choices = self.choices.as_ref();
        Some(match self.expansion.as_ref()? {
            Expansion::Fonts { query } => {
                let matches = choices.map_or_else(Vec::new, |choices| {
                    search(&choices.fonts, query, AsRef::as_ref)
                });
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
                    loading: choices.is_none(),
                })
            }
            Expansion::Themes { query } => {
                let matches = choices.map_or_else(Vec::new, |choices| {
                    search(&choices.themes, query, |choice| choice.theme.as_ref())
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
                    loading: choices.is_none(),
                })
            }
            Expansion::Shaders { highlighted } => {
                let Some(choices) = choices else {
                    return Some(ExpandedView::Shaders(ShaderCatalogView {
                        roles: Vec::new(),
                        loading: true,
                        failure: None,
                    }));
                };
                let catalog = &choices.shaders.catalog;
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
                    failure: choices
                        .shaders
                        .failure
                        .as_ref()
                        .map(|failure| format!("{failure:#}")),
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
    /// The stack in the order its shaders run.
    pub shaders: FieldView<Vec<ShaderRowView>>,
    /// Whether shaders animate while the terminal has focus.
    pub animation: FieldView<bool>,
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
    /// The lists are still being read.
    pub loading: bool,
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

/// The words for whether shaders animate: `true` animates while the terminal has focus.
#[must_use]
pub const fn animation_label(animate: bool) -> &'static str {
    if animate { "While focused" } else { "Off" }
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

fn shader_names_label(names: &[String]) -> String {
    if names.is_empty() {
        return "no shaders".to_owned();
    }
    names.join(", ")
}

fn limited<T>(mut matches: Vec<T>) -> Vec<T> {
    matches.truncate(CHOICE_ROWS_MAX);
    matches
}

fn stepped(value: u16, step: u16, forward: bool) -> u16 {
    if forward {
        value.saturating_add(step)
    } else {
        value.saturating_sub(step)
    }
}

/// The item after or before `current` in `items`, stopping at either end; the first or last
/// when `current` is not among them.
fn adjacent<'a, T: PartialEq>(
    items: &[&'a T],
    current: Option<&T>,
    forward: bool,
) -> Option<&'a T> {
    let position = current.and_then(|current| items.iter().position(|item| *item == current));
    let next = match (position, forward) {
        (Some(index), true) => (index + 1).min(items.len().checked_sub(1)?),
        (Some(index), false) => index.saturating_sub(1),
        (None, true) => 0,
        (None, false) => items.len().checked_sub(1)?,
    };
    items.get(next).copied()
}

/// The item after or before `current` in `items`, wrapping around; the first or last when
/// `current` is not among them.
fn cycle<'a, T: PartialEq>(items: &'a [T], current: Option<&T>, forward: bool) -> Option<&'a T> {
    let position = current.and_then(|current| items.iter().position(|item| item == current));
    let next = match (position, forward) {
        (Some(index), true) => (index + 1) % items.len(),
        (Some(index), false) => (index + items.len() - 1) % items.len(),
        (None, true) => 0,
        (None, false) => items.len().checked_sub(1)?,
    };
    items.get(next)
}

#[cfg(test)]
mod tests;
