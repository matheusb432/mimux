//! The Appearance panel's rules, without a toolkit, after the MUX-0287 grouped list pick: one
//! draft of every appearance choice over the values the user's Ghostty configuration resolves
//! to, which values the draft customizes (`custom ↺`) and which differ from the saved choices
//! (unsaved), the row the keyboard is on and the list a row expands in place, and the requests
//! the window sends its [`AppearanceEditor`] one at a time. Every value belongs to one window:
//! the panel edits the window its Editing row selects, which starts as the one that shows it.
//!
//! The window applies [`AppearanceCommand`]s and draws [`AppearancePanel::view`]. Every change
//! of what the windows should preview bumps [`AppearancePanel::revision`]; the window waits
//! [`PREVIEW_DEBOUNCE`] after the last one, calls [`AppearancePanel::preview_due`], and sends
//! [`AppearancePanel::next_request`] until none is left, reporting each answer through
//! [`AppearancePanel::finished`]. Tab title is the server's setting every client shares: it
//! applies at once and stays out of the draft.
//!
//! [`AppearanceEditor`]: crate::desktop::appearance::AppearanceEditor

mod choice_lists;
mod requests;
mod shader_stack;
mod view;

use std::time::Duration;

use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{
        Appearance, AppearanceError, DesktopWindow, FontFamily, FontSize, InheritedAppearance,
        Opacity, Padding, ShaderStack, Theme, WindowAppearance,
        config::{CustomShaderAnimation, ShaderFrameRate},
        shader_catalog::{CatalogShader, CatalogShaderIndex, ShaderCatalog, ShaderRole},
    },
};

use self::{
    choice_lists::ChoiceLists,
    requests::{InFlight, RequestQueue, Waiting},
    shader_stack::StackEntry,
};
pub use self::{
    requests::EditorRequest,
    view::{
        AppearancePanelView, ChoiceListView, ChoiceRowView, ChosenShaderView, EditedWindowView,
        ExpandedView, FieldMarks, FieldView, OutsideShaderView, PanelNotice, ShaderRoleRowView,
        ShaderStripView, ShadersView, StripCardView, StripDescriptionView, StripTabView,
        animation_label, role_title, shader_fps_label,
    },
};
use crate::{
    appearance_choices::{AppearanceChoices, search},
    desktop::appearance::{AppearancePreview, AppearanceState},
};

/// How long the draft stays unchanged before the windows preview it.
pub const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(200);
/// How long a closed panel waits before it tries again to end a preview whose revert failed.
pub const REVERT_RETRY_DELAY: Duration = Duration::from_secs(1);
/// Failed reverts a closed panel tries again; a preview left after them ends with its window.
const REVERT_RETRIES_MAX: u8 = 5;
/// Rows an expanded font or theme list shows at most; a search reaches the rest.
pub const CHOICE_ROWS_MAX: usize = 400;
/// Bounds what a font or theme search holds.
pub const QUERY_CHARS_MAX: usize = 64;
/// How far a key moves the opacity, in percent.
const OPACITY_STEP_PERCENT: u16 = 5;
/// The roles in the order the panel's rows and the strip's tabs show them: the scene first, then
/// what follows the cursor, then what lies over everything.
pub const STRIP_ROLES: [ShaderRole; 5] = [
    ShaderRole::Landscape,
    ShaderRole::Cursor,
    ShaderRole::Trail,
    ShaderRole::Typing,
    ShaderRole::Overlay,
];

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
    pub const fn is_custom(self, appearance: &WindowAppearance) -> bool {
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

    fn differs(self, left: &WindowAppearance, right: &WindowAppearance) -> bool {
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

    fn inherit(self, appearance: &mut WindowAppearance) {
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
    /// The window whose values the rows below it edit.
    EditedWindow,
    /// The Shaders group's heading, whose `custom ↺` returns the stack to Ghostty's.
    Shaders,
    /// A role's row, which opens the shader strip on it.
    ShaderRole(ShaderRole),
    /// The shader outside the catalog at this position among them.
    OutsideShader(usize),
    Animation,
    ShaderFps,
    Font,
    Size,
    Theme,
    Padding,
    Opacity,
    TabTitle,
}

impl AppearanceRow {
    /// The row the panel shows first, which picks the window whose values the rows below it edit.
    pub const FIRST: Self = Self::EditedWindow;

    /// The value the row shows; a shader of the stack belongs to the Shaders value.
    #[must_use]
    pub const fn field(self) -> Option<AppearanceField> {
        match self {
            Self::Font => Some(AppearanceField::Font),
            Self::Size => Some(AppearanceField::Size),
            Self::Theme => Some(AppearanceField::Theme),
            Self::Padding => Some(AppearanceField::Padding),
            Self::Opacity => Some(AppearanceField::Opacity),
            Self::Shaders | Self::ShaderRole(_) | Self::OutsideShader(_) => {
                Some(AppearanceField::Shaders)
            }
            Self::Animation => Some(AppearanceField::Animation),
            Self::ShaderFps => Some(AppearanceField::ShaderFps),
            Self::EditedWindow | Self::TabTitle => None,
        }
    }
}

/// What the user asks of the panel, from the keyboard or the pointer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppearanceCommand {
    /// Moves the keyboard to the previous row; in an expanded font or theme list, chooses the
    /// previous match, and in the shader strip, shows the previous role.
    Up,
    Down,
    /// Steps the keyboard row's value back; in the shader strip, highlights the previous shader,
    /// which previews.
    Left,
    Right,
    /// Expands or collapses the keyboard row's list or strip, or keeps the strip's highlighted
    /// shader.
    Activate,
    /// Returns the keyboard row's value to the Ghostty configuration's, clears the role's
    /// shaders, or removes the row's shader outside the catalog.
    Reset,
    /// Closes the shader strip, returning to the kept shaders, or collapses the expanded list, or
    /// else closes the panel.
    Dismiss,
    Save,
    /// Drops the unsaved changes.
    Revert,
    /// Expands or collapses `row`'s list: fonts, themes, or the shader strip on a role.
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
    SetAnimation(CustomShaderAnimation),
    SetShaderFps(ShaderFrameRate),
    /// Edits `window`'s values.
    SetEditedWindow(DesktopWindow),
    SetTabTitle(TerminalTabTitleMode),
    /// Removes the shader outside the catalog at this position among them.
    RemoveShader(usize),
    /// Shows `role`'s shaders in the open strip.
    ShowStripRole(ShaderRole),
    /// Highlights and keeps a card of the strip: a shader in place of its exclusive role's, an
    /// overlay turned on or off, or none for the strip's role.
    ChooseShader(StripCard),
}

/// A card of the shader strip.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StripCard {
    /// No shader for the strip's exclusive role.
    None,
    Shader(CatalogShaderIndex),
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
    /// The shader strip over the terminal on `role`: the highlighted card, whose shader the
    /// current catalog holds, previews in place of what the draft keeps for the role.
    Shaders {
        role: ShaderRole,
        highlighted: StripCard,
    },
}

/// The panel's state between the window's commands and the editor's answers.
pub struct AppearancePanel {
    state: AppearanceState,
    /// The saved choices, as the panel last learned them.
    saved: Appearance,
    draft: Appearance,
    /// The window that shows the panel, whose cursor moves for a previewed cursor shader.
    window: DesktopWindow,
    /// The window whose values the panel edits.
    edited_window: DesktopWindow,
    choices: ChoiceLists,
    shown: bool,
    /// Reverts that failed since the panel closed.
    revert_failures: u8,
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
    /// Whether the last change of what the windows preview changed more than the shader stack,
    /// so its preview waits for the draft to settle.
    preview_waits: bool,
    /// The tab title mode asked for and not yet reported by the server.
    tab_title_asked: Option<TerminalTabTitleMode>,
}

impl AppearancePanel {
    /// A panel over the desktop's `state`, whose shown choices are the saved ones unless an
    /// editor previews, editing the values of `window`, the one that shows it, first.
    #[must_use]
    pub fn new(state: AppearanceState, window: DesktopWindow) -> Self {
        Self {
            saved: state.saved.clone(),
            draft: if state.preview == AppearancePreview::Editor {
                state.appearance.clone()
            } else {
                state.saved.clone()
            },
            window,
            edited_window: window,
            state,
            choices: ChoiceLists::default(),
            shown: false,
            revert_failures: 0,
            row: AppearanceRow::FIRST,
            keyboard: false,
            expansion: None,
            requests: RequestQueue::default(),
            error: None,
            revision: 0,
            previewed: 0,
            preview_waits: true,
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

    /// Takes the lists the panel offers once they are read; a list that failed to read keeps the
    /// one read before. A highlighted shader stays highlighted when a new catalog lists its file,
    /// and is no longer highlighted otherwise.
    pub fn set_choices(&mut self, choices: AppearanceChoices) {
        let preview_before = self.preview_appearance();
        let highlighted_path = self
            .highlighted_shader()
            .map(|(_, shader)| shader.path.clone());
        let catalog_read = choices.shaders.is_ok();
        self.choices.take(choices);
        if catalog_read
            && let Some(Expansion::Shaders { role, highlighted }) = self.expansion
            && let StripCard::Shader(_) = highlighted
        {
            let card = highlighted_path
                .and_then(|path| self.catalog()?.index_of(&path))
                .map_or_else(|| self.kept_card(role), StripCard::Shader);
            self.expansion = Some(Expansion::Shaders {
                role,
                highlighted: card,
            });
        }
        if self.preview_appearance() != preview_before {
            self.revision += 1;
        }
    }

    /// Starts showing: editing the values of the window that shows the panel, the keyboard
    /// on the first row, every list collapsed, and the Ghostty configuration's values read again.
    pub fn open(&mut self) {
        self.shown = true;
        self.revert_failures = 0;
        self.edited_window = self.window;
        self.row = AppearanceRow::FIRST;
        self.keyboard = false;
        self.collapse();
        self.error = None;
        self.requests.push(Waiting::Refresh);
    }

    /// Stops showing; unsaved changes and the panel's preview go, and a failed revert is tried
    /// again through [`Self::retry_revert`].
    pub fn close(&mut self) {
        self.shown = false;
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
        let preview = self.preview_appearance();
        if self.revision == revision_before && preview != preview_before {
            self.revision += 1;
            self.preview_waits = !only_shaders_differ(&preview, &preview_before);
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
            AppearanceCommand::Left | AppearanceCommand::Right
                if matches!(self.expansion, Some(Expansion::Shaders { .. })) =>
            {
                self.highlight_adjacent(command == AppearanceCommand::Right);
            }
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
                self.edited_draft_mut().font = Some(font);
            }
            AppearanceCommand::ChooseTheme(theme) => {
                self.row = AppearanceRow::Theme;
                self.edited_draft_mut().theme = Some(theme);
            }
            AppearanceCommand::Inherit(field) => field.inherit(self.edited_draft_mut()),
            AppearanceCommand::Step { row, forward } => {
                self.row = row;
                self.step_row(row, forward);
            }
            AppearanceCommand::SetOpacity(opacity) => {
                self.row = AppearanceRow::Opacity;
                self.edited_draft_mut().opacity = Some(opacity);
            }
            AppearanceCommand::SetAnimation(animate) => {
                self.row = AppearanceRow::Animation;
                self.edited_draft_mut().animate = Some(animate);
            }
            AppearanceCommand::SetShaderFps(rate) => {
                self.row = AppearanceRow::ShaderFps;
                self.edited_draft_mut().shader_fps = Some(rate);
            }
            AppearanceCommand::SetEditedWindow(window) => {
                self.row = AppearanceRow::EditedWindow;
                self.set_edited_window(window);
            }
            AppearanceCommand::SetTabTitle(mode) => {
                self.row = AppearanceRow::TabTitle;
                self.set_tab_title(mode);
            }
            AppearanceCommand::RemoveShader(position) => self.remove_outside_shader(position),
            AppearanceCommand::ShowStripRole(role) => self.open_strip(role),
            AppearanceCommand::ChooseShader(StripCard::Shader(index))
                if self.catalog_shader(index).is_none() => {}
            AppearanceCommand::ChooseShader(card) => {
                if let Some(Expansion::Shaders { role, .. }) = self.expansion {
                    let role = match card {
                        StripCard::Shader(index) => self
                            .catalog_shader(index)
                            .map_or(role, |shader| shader.role),
                        StripCard::None => role,
                    };
                    self.expansion = Some(Expansion::Shaders {
                        role,
                        highlighted: card,
                    });
                    self.keep_card(role, card);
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
                InFlight::Save(Box::new(self.draft.clone())),
            ),
            Waiting::Revert => (EditorRequest::Revert, InFlight::Revert),
            Waiting::TabTitle(mode) => (EditorRequest::TabTitle(mode), InFlight::TabTitle(mode)),
        };
        self.requests.start(in_flight);
        Some(request)
    }

    /// Takes the editor's answer to the request in flight; a failure shows in the panel. Returns
    /// how long to wait before [`Self::retry_revert`] when a closed panel's revert failed.
    pub fn finished(&mut self, answer: Result<(), String>) -> Option<Duration> {
        let finished = self.requests.finish()?;
        match (finished, answer) {
            (InFlight::Save(saved), Ok(())) => {
                if self.draft == self.saved {
                    self.draft.clone_from(&saved);
                }
                self.saved = *saved;
                self.error = None;
            }
            (InFlight::Revert, Ok(())) => {
                self.revert_failures = 0;
                self.error = None;
            }
            (InFlight::Revert, Err(error)) => {
                self.error = Some(error);
                if !self.shown && self.revert_failures < REVERT_RETRIES_MAX {
                    self.revert_failures += 1;
                    return Some(REVERT_RETRY_DELAY);
                }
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
        None
    }

    /// Asks again to end the preview of a panel that stayed closed since its revert failed.
    pub fn retry_revert(&mut self) {
        if !self.shown {
            self.requests.push(Waiting::Revert);
        }
    }

    /// Whether a shader the panel's own window previews follows the cursor, so its terminal
    /// should move the cursor for the shader to draw: while the shader strip highlights a
    /// shader of a role that follows it for that window.
    #[must_use]
    pub fn cursor_motion(&self) -> bool {
        self.edited_window == self.window
            && self
                .highlighted_shader()
                .is_some_and(|(_, shader)| shader.role.follows_cursor())
    }

    /// How many values the draft changes from the saved choices, counting each window's.
    #[must_use]
    pub fn unsaved(&self) -> usize {
        DesktopWindow::ALL
            .into_iter()
            .map(|window| {
                AppearanceField::ALL
                    .into_iter()
                    .filter(|field| field.differs(self.draft.get(window), self.saved.get(window)))
                    .count()
            })
            .sum()
    }

    /// The draft, with the strip's highlighted card in place of what the draft keeps for its
    /// exclusive role: a shader standing in for the role's, or none.
    #[must_use]
    pub fn preview_appearance(&self) -> Appearance {
        let mut appearance = self.draft.clone();
        if let Some(Expansion::Shaders { role, highlighted }) = self.expansion
            && let Some(catalog) = self.catalog()
            && let Some(Ok(stack)) =
                shader_stack::previewing(&self.stack_entries(), catalog, role, highlighted)
        {
            appearance.get_mut(self.edited_window).shaders = Some(stack);
        }
        appearance
    }

    /// How long the window waits for the draft to settle before previewing it: none after a
    /// shader choice, which a key or click makes one at a time, and [`PREVIEW_DEBOUNCE`]
    /// otherwise, as for a value a held key steps.
    #[must_use]
    pub const fn preview_delay(&self) -> Duration {
        if self.preview_waits {
            PREVIEW_DEBOUNCE
        } else {
            Duration::ZERO
        }
    }

    #[must_use]
    pub const fn draft(&self) -> &Appearance {
        &self.draft
    }

    /// The window whose values the panel edits.
    #[must_use]
    pub const fn edited_window(&self) -> DesktopWindow {
        self.edited_window
    }

    /// The draft's values for the window the panel edits.
    const fn edited_draft(&self) -> &WindowAppearance {
        self.draft.get(self.edited_window)
    }

    const fn edited_draft_mut(&mut self) -> &mut WindowAppearance {
        self.draft.get_mut(self.edited_window)
    }

    /// Edits `window`'s values; an open shader catalog closes, so its highlighted shader stops
    /// previewing in the window it was chosen for.
    fn set_edited_window(&mut self, window: DesktopWindow) {
        if window == self.edited_window {
            return;
        }
        self.edited_window = window;
        if matches!(self.expansion, Some(Expansion::Shaders { .. })) {
            self.collapse();
        }
    }

    /// The font the draft shows: its own, or else the Ghostty configuration's.
    fn shown_font(&self) -> Option<&FontFamily> {
        self.edited_draft()
            .font
            .as_ref()
            .or(self.inherited().font.as_ref())
    }

    fn shown_theme(&self) -> Option<&Theme> {
        self.edited_draft()
            .theme
            .as_ref()
            .or(self.inherited().theme.as_ref())
    }

    fn shown_size_points(&self) -> u16 {
        self.edited_draft()
            .font_size
            .as_ref()
            .map_or(self.inherited().font_size_points, |size| *size.as_ref())
    }

    fn shown_padding_points(&self) -> u16 {
        self.edited_draft()
            .padding
            .as_ref()
            .map_or(self.inherited().padding_points, |padding| *padding.as_ref())
    }

    fn shown_opacity_percent(&self) -> u16 {
        self.edited_draft()
            .opacity
            .as_ref()
            .map_or(self.inherited().opacity_percent, |opacity| {
                *opacity.as_ref()
            })
    }

    /// The edited window's animation the draft shows.
    fn shown_animation(&self) -> CustomShaderAnimation {
        self.edited_draft()
            .animate
            .unwrap_or(self.inherited().animate)
    }

    /// The edited window's shader rate the draft shows.
    fn shown_shader_fps(&self) -> ShaderFrameRate {
        self.edited_draft()
            .shader_fps
            .unwrap_or(self.inherited().shader_fps)
    }

    fn catalog(&self) -> Option<&ShaderCatalog> {
        self.choices.shaders.list().map(|shaders| &shaders.catalog)
    }

    fn catalog_shader(&self, index: CatalogShaderIndex) -> Option<&CatalogShader> {
        self.catalog()?.get(index)
    }

    /// The shader the strip highlights.
    fn highlighted_shader(&self) -> Option<(CatalogShaderIndex, &CatalogShader)> {
        let Some(Expansion::Shaders {
            highlighted: StripCard::Shader(index),
            ..
        }) = &self.expansion
        else {
            return None;
        };
        Some((*index, self.catalog_shader(*index)?))
    }

    fn inherited(&self) -> &InheritedAppearance {
        &self.state.inherited
    }

    /// The draft's stack, in the order its shaders run.
    fn stack_entries(&self) -> Vec<StackEntry> {
        let empty = ShaderCatalog::default();
        shader_stack::entries(
            self.edited_draft().shaders.as_ref(),
            &self.inherited().shaders,
            self.catalog().unwrap_or(&empty),
        )
    }

    /// The rows in the order they show: the window they edit, its shader values, its other values,
    /// and the tab title every window shares.
    fn rows(&self) -> Vec<AppearanceRow> {
        let outside = (0..shader_stack::outside_count(&self.stack_entries()))
            .map(AppearanceRow::OutsideShader);
        [AppearanceRow::EditedWindow, AppearanceRow::Shaders]
            .into_iter()
            .chain(STRIP_ROLES.map(AppearanceRow::ShaderRole))
            .chain(outside)
            .chain([
                AppearanceRow::Animation,
                AppearanceRow::ShaderFps,
                AppearanceRow::Font,
                AppearanceRow::Size,
                AppearanceRow::Theme,
                AppearanceRow::Padding,
                AppearanceRow::Opacity,
                AppearanceRow::TabTitle,
            ])
            .collect()
    }

    fn step_vertically(&mut self, forward: bool) {
        match &self.expansion {
            Some(Expansion::Fonts { .. } | Expansion::Themes { .. }) => {
                self.choose_adjacent(forward);
            }
            Some(Expansion::Shaders { role, .. }) => {
                let role = *role;
                if let Some(next) = adjacent(
                    &STRIP_ROLES.iter().collect::<Vec<_>>(),
                    Some(&role),
                    forward,
                ) {
                    self.open_strip(*next);
                }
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
        match &self.expansion {
            Some(Expansion::Fonts { query }) => {
                let Some(fonts) = self.choices.fonts.list() else {
                    return;
                };
                let matches = limited(search(fonts, query, AsRef::as_ref));
                if let Some(font) = adjacent(&matches, self.shown_font(), forward) {
                    self.edited_draft_mut().font = Some(font.clone());
                }
            }
            Some(Expansion::Themes { query }) => {
                let Some(themes) = self.choices.themes.list() else {
                    return;
                };
                let matches = limited(search(themes, query, |choice| choice.theme.as_ref()));
                let names: Vec<&Theme> = matches.iter().map(|choice| &choice.theme).collect();
                if let Some(theme) = adjacent(&names, self.shown_theme(), forward) {
                    self.edited_draft_mut().theme = Some(theme.clone());
                }
            }
            Some(Expansion::Shaders { .. }) | None => {}
        }
    }

    /// Highlights the strip's card after or before the highlighted one, stopping at either end.
    fn highlight_adjacent(&mut self, forward: bool) {
        let Some(Expansion::Shaders { role, highlighted }) = self.expansion else {
            return;
        };
        let cards = self.strip_cards(role);
        if let Some(next) = adjacent(
            &cards.iter().collect::<Vec<_>>(),
            Some(&highlighted),
            forward,
        ) {
            self.expansion = Some(Expansion::Shaders {
                role,
                highlighted: *next,
            });
        }
    }

    /// Steps `row`'s value: numbers by one, opacity by [`OPACITY_STEP_PERCENT`], fonts and themes
    /// through their lists, and animation and the tab title through their choices.
    fn step_row(&mut self, row: AppearanceRow, forward: bool) {
        match row {
            AppearanceRow::Font => {
                let Some(fonts) = self.choices.fonts.list() else {
                    return;
                };
                if let Some(font) = cycle(fonts, self.shown_font(), forward) {
                    self.edited_draft_mut().font = Some(font.clone());
                }
            }
            AppearanceRow::Theme => {
                let Some(themes) = self.choices.themes.list() else {
                    return;
                };
                let names: Vec<&Theme> = themes.iter().map(|choice| &choice.theme).collect();
                if let Some(theme) = cycle(&names, self.shown_theme().as_ref(), forward) {
                    self.edited_draft_mut().theme = Some((*theme).clone());
                }
            }
            AppearanceRow::Size => {
                let points = stepped(self.shown_size_points(), 1, forward)
                    .clamp(FontSize::MIN, FontSize::MAX);
                self.edited_draft_mut().font_size = FontSize::try_new(points).ok();
            }
            AppearanceRow::Padding => {
                let points = stepped(self.shown_padding_points(), 1, forward)
                    .clamp(Padding::MIN, Padding::MAX);
                self.edited_draft_mut().padding = Padding::try_new(points).ok();
            }
            AppearanceRow::Opacity => {
                let percent = stepped(self.shown_opacity_percent(), OPACITY_STEP_PERCENT, forward)
                    .clamp(Opacity::MIN, Opacity::MAX);
                self.edited_draft_mut().opacity = Opacity::try_new(percent).ok();
            }
            AppearanceRow::EditedWindow => {
                if let Some(window) = cycle(&DesktopWindow::ALL, Some(&self.edited_window), forward)
                {
                    self.set_edited_window(*window);
                }
            }
            AppearanceRow::Animation => {
                let current = self.shown_animation();
                if let Some(animation) =
                    cycle(&CustomShaderAnimation::CHOICES, Some(&current), forward)
                {
                    self.edited_draft_mut().animate = Some(*animation);
                }
            }
            AppearanceRow::ShaderFps => {
                let current = self.shown_shader_fps();
                if let Some(rate) = cycle(&ShaderFrameRate::CHOICES, Some(&current), forward) {
                    self.edited_draft_mut().shader_fps = Some(*rate);
                }
            }
            AppearanceRow::TabTitle => {
                let current = self.tab_title_mode();
                if let Some(mode) = cycle(&TerminalTabTitleMode::ALL, Some(&current), forward) {
                    self.set_tab_title(*mode);
                }
            }
            AppearanceRow::Shaders
            | AppearanceRow::ShaderRole(_)
            | AppearanceRow::OutsideShader(_) => {}
        }
    }

    fn activate(&mut self) {
        match (&self.expansion, self.row) {
            (Some(Expansion::Shaders { role, highlighted }), _) => {
                let (role, card) = (*role, *highlighted);
                self.keep_card(role, card);
            }
            (Some(_), _) | (None, AppearanceRow::Font | AppearanceRow::Theme) => {
                self.toggle_list();
            }
            (None, AppearanceRow::Shaders) => self.open_strip(STRIP_ROLES[0]),
            (None, AppearanceRow::ShaderRole(role)) => self.open_strip(role),
            (
                None,
                AppearanceRow::EditedWindow
                | AppearanceRow::Animation
                | AppearanceRow::ShaderFps
                | AppearanceRow::TabTitle,
            ) => {
                self.step_row(self.row, true);
            }
            (
                None,
                AppearanceRow::Size
                | AppearanceRow::Padding
                | AppearanceRow::Opacity
                | AppearanceRow::OutsideShader(_),
            ) => {}
        }
    }

    fn reset_row(&mut self) {
        match self.row {
            AppearanceRow::OutsideShader(position) => self.remove_outside_shader(position),
            AppearanceRow::ShaderRole(role) => self.clear_role(role),
            row => {
                if let Some(field) = row.field() {
                    field.inherit(self.edited_draft_mut());
                }
            }
        }
    }

    /// Expands the row's list or opens the strip on its role, or collapses the expanded one.
    fn toggle_list(&mut self) {
        let opening_strip = match (self.row, &self.expansion) {
            (AppearanceRow::ShaderRole(role), Some(Expansion::Shaders { role: open, .. })) => {
                (role != *open).then_some(role)
            }
            (AppearanceRow::ShaderRole(role), _) => Some(role),
            _ => None,
        };
        if let Some(role) = opening_strip {
            self.open_strip(role);
            return;
        }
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
            _ => None,
        };
    }

    /// Opens the shader strip on `role`, highlighting what the draft keeps for it.
    fn open_strip(&mut self, role: ShaderRole) {
        self.row = AppearanceRow::ShaderRole(role);
        self.expansion = Some(Expansion::Shaders {
            role,
            highlighted: self.kept_card(role),
        });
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

    /// Removes the shader outside the catalog at `position` among them.
    fn remove_outside_shader(&mut self, position: usize) {
        let entries = self.stack_entries();
        let Some(entry) = shader_stack::outside_position(&entries, position) else {
            return;
        };
        self.change_shaders(shader_stack::without(&entries, entry));
        // Removing one shader can drop others the edited stack does not keep.
        let remaining = shader_stack::outside_count(&self.stack_entries());
        if let AppearanceRow::OutsideShader(row) = self.row {
            self.row = match remaining.checked_sub(1) {
                Some(last) => AppearanceRow::OutsideShader(row.min(last)),
                None => AppearanceRow::ShaderRole(STRIP_ROLES[STRIP_ROLES.len() - 1]),
            };
        }
    }

    /// Keeps `card` for `role`: a shader in place of the exclusive role's, an overlay turned on or
    /// off, or no shader for the role.
    fn keep_card(&mut self, role: ShaderRole, card: StripCard) {
        let Some(catalog) = self.catalog() else {
            return;
        };
        match shader_stack::kept(&self.stack_entries(), catalog, role, card) {
            Some(stack) => self.change_shaders(stack),
            None => {
                self.error = Some(format!(
                    "A shader stack holds at most {} shaders",
                    ShaderStack::LENGTH_MAX
                ));
            }
        }
    }

    /// Drops every shader of `role` from the edited stack.
    fn clear_role(&mut self, role: ShaderRole) {
        let Some(catalog) = self.catalog() else {
            return;
        };
        let stack = shader_stack::cleared(&self.stack_entries(), catalog, role);
        self.change_shaders(stack);
    }

    /// The card that shows what the draft keeps for `role`: its exclusive shader or none, or the
    /// first overlay on.
    fn kept_card(&self, role: ShaderRole) -> StripCard {
        let Some(catalog) = self.catalog() else {
            return StripCard::None;
        };
        let entries = self.stack_entries();
        shader_stack::kept_card(&entries, catalog, role).unwrap_or_else(|| {
            self.strip_cards(role)
                .first()
                .copied()
                .unwrap_or(StripCard::None)
        })
    }

    /// The strip's cards for `role`, by title: None first for an exclusive role.
    fn strip_cards(&self, role: ShaderRole) -> Vec<StripCard> {
        let Some(catalog) = self.catalog() else {
            return Vec::new();
        };
        let mut shaders: Vec<(String, CatalogShaderIndex)> = catalog
            .role_shaders(role)
            .map(|index| (view::shader_title(&catalog.shader(index).name), index))
            .collect();
        shaders.sort_by_key(|(title, _)| title.to_lowercase());
        role.is_exclusive()
            .then_some(StripCard::None)
            .into_iter()
            .chain(
                shaders
                    .into_iter()
                    .map(|(_, index)| StripCard::Shader(index)),
            )
            .collect()
    }

    fn change_shaders(&mut self, stack: Result<ShaderStack, AppearanceError>) {
        match stack {
            Ok(stack) => self.edited_draft_mut().shaders = Some(stack),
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
        if let Some(Expansion::Shaders { role, .. }) = self.expansion {
            self.open_strip(role);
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
}

/// Whether `left` and `right` differ in their shader stacks alone.
fn only_shaders_differ(left: &Appearance, right: &Appearance) -> bool {
    DesktopWindow::ALL.into_iter().all(|window| {
        let (left, right) = (left.get(window), right.get(window));
        AppearanceField::ALL
            .into_iter()
            .filter(|field| *field != AppearanceField::Shaders)
            .all(|field| !field.differs(left, right))
    })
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
