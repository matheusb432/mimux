use gtl_models::{
    projects::scope::ProjectScopeFilter,
    settings::{ProjectsSort, TuiPreferences},
    tui_keybindings::TuiKeybindings,
};
use gtl_wire::{
    diff_target::DiffTarget,
    terminal_diff::ReadTerminalDiff,
    viewer::{ViewerTheme, projects::ViewerProject},
};
use ratatui::{
    Frame,
    crossterm::event::{Event, KeyEvent, KeyEventKind, MouseEvent, MouseEventKind},
    layout::Rect,
};

use super::{
    Launch, Presentation,
    backend::UserSettingsRead,
    help::HelpTexts,
    input::{self, Action},
    keys,
    motion::Direction,
    overview::{
        self, DiffOpening, Overview, OverviewCommand, pending::project_source,
        section::SectionSource,
    },
    pager::{ComparisonSource, Mode, Pager},
    projects::{self, Projects, ProjectsCommand},
    push::PushLanding,
    render,
    screen::ScreenExit,
    settings::{self, Settings, SettingsCommand, UserSettingsState},
    theme::ThemeStyles,
    views::{View, Views},
};

pub(super) const SETTINGS_INVALID: &str = "Settings are invalid; open Settings to repair them";

/// The open diff: the pager, which keeps the one file it shows, the request it rereads, and the
/// Overview section it came from.
pub(super) struct DiffSlot {
    pub pager: Pager,
    pub request: ReadTerminalDiff,
    pub section: SectionSource,
}

pub(super) enum AppCommand {
    Continue,
    Quit,
    Overview(OverviewCommand),
    Diff(Action),
    Projects(ProjectsCommand),
    Settings(SettingsCommand),
}

pub(super) struct App {
    pub views: Views,
    pub overview: Overview,
    pub diff: Option<DiffSlot>,
    pub projects: Projects,
    pub settings: Settings,
    pub user_settings: UserSettingsState,
    pub theme: ThemeStyles,
    pub keybindings: TuiKeybindings,
    pub presentation: Presentation,
    help: HelpTexts,
    colors: bool,
}

impl App {
    pub fn new(
        read: UserSettingsRead,
        launch: Launch,
        scope: ProjectScopeFilter,
        presentation: Presentation,
        colors: bool,
    ) -> Self {
        let (user_settings, theme, keybindings, sort) = match read {
            UserSettingsRead::Valid(settings) => {
                let theme = ThemeStyles::new(settings.effective_theme, colors);
                let keybindings = settings.tui_keybindings.clone();
                let sort = settings.projects_sort;
                (UserSettingsState::Valid(settings), theme, keybindings, sort)
            }
            UserSettingsRead::Invalid(recovery) => (
                UserSettingsState::Invalid(recovery),
                ThemeStyles::new(ViewerTheme::default(), colors),
                TuiKeybindings::default(),
                ProjectsSort::default(),
            ),
        };
        let files_sort = user_settings
            .valid()
            .map_or_else(TuiPreferences::default, |settings| settings.tui_preferences)
            .files_sort;
        let overview = match launch {
            Launch::Comparison(request) => {
                Overview::comparison(SectionSource::from_request(request), files_sort)
            }
            Launch::Pending { pinned } => Overview::pending(
                pinned.as_deref().map(project_source),
                scope,
                sort,
                files_sort,
            ),
        };
        Self {
            views: Views::new(View::Overview),
            overview,
            diff: None,
            projects: Projects::new(sort, scope),
            settings: Settings::default(),
            user_settings,
            help: HelpTexts::new(&keybindings),
            theme,
            keybindings,
            presentation,
            colors,
        }
    }

    /// The terminal preferences saved in settings, or their defaults while settings are invalid.
    pub fn saved_preferences(&self) -> TuiPreferences {
        self.user_settings
            .valid()
            .map_or_else(TuiPreferences::default, |settings| settings.tui_preferences)
    }

    /// The terminal preferences to save: the diff's wrapping and context, with the Overview's
    /// files sort.
    pub fn preferences(&self) -> TuiPreferences {
        let mut preferences = self
            .diff
            .as_ref()
            .map_or_else(|| self.saved_preferences(), |diff| diff.pager.preferences());
        preferences.files_sort = self.overview.files_sort();
        preferences
    }

    /// Shows the Overview with `project` pinned first and highlighted, closing any diff above it.
    pub fn pin_project(&mut self, project: &ViewerProject) {
        self.overview.pin(
            project_source(project.path.as_ref()),
            Some(project.name.to_string()),
            self.projects.scope(),
            self.projects.sort(),
        );
        self.views.show(View::Overview);
    }

    /// Replaces the diff with the one `opening` scopes, keeping the current diff's preferences;
    /// a named file opens the diff showing that file alone.
    pub fn open_diff(&mut self, opening: DiffOpening) {
        let source = match opening.request {
            ReadTerminalDiff::Repository { .. } => ComparisonSource::Repository,
            ReadTerminalDiff::Text { .. } => ComparisonSource::Text,
        };
        let pushed = self.overview.pushed_tip(&opening.section).cloned();
        let mut pager = Pager::new(self.theme.clone(), source, self.keybindings.clone())
            .with_preferences(self.preferences())
            .with_pushed(pushed);
        if let Some(previous) = self.diff.take() {
            pager.push_progress = previous.pager.push_progress;
        }
        let pager = match opening.file {
            Some(file) => pager.with_file(file),
            None => pager,
        };
        self.diff = Some(DiffSlot {
            pager,
            request: opening.request,
            section: opening.section,
        });
        self.views.show(View::Diff);
    }

    /// Replaces the diff with the previous or next section's whole comparison, showing one
    /// file when the diff did, and reports whether it did.
    pub fn open_project_diff(&mut self, direction: Direction) -> bool {
        let Some(diff) = &mut self.diff else {
            return false;
        };
        match self
            .overview
            .project_diff(direction, diff.pager.shows_one_file())
        {
            Ok(opening) => {
                self.open_diff(opening);
                true
            }
            Err(message) => {
                message.clone_into(&mut diff.pager.status);
                false
            }
        }
    }

    /// Shows `landing` in every screen of its repository: the Overview and the open diff keep
    /// the pushed commits and mark them, and an unpushed diff rereads the kept comparison.
    pub fn push_landed(&mut self, landing: &PushLanding) {
        self.projects.push_landed();
        let root = self.overview.landing_root(landing);
        self.overview.push_landed(landing);
        let Some(diff) = &mut self.diff else {
            return;
        };
        if diff
            .pager
            .document()
            .checkout()
            .is_none_or(|checkout| *checkout.repository != *root)
        {
            return;
        }
        diff.pager.push_landed(&landing.commit);
        if let (ReadTerminalDiff::Repository { target, .. }, Some(SectionSource::Repository(kept))) = (
            &mut diff.request,
            self.overview.kept_comparison(&diff.section),
        ) && *target == DiffTarget::Unpushed
        {
            target.clone_from(&kept.target);
        }
    }

    /// Shows settings the server returned; `preferences` also moves the diff to their terminal
    /// layout.
    pub fn apply_settings(&mut self, read: UserSettingsRead, preferences: bool) {
        let settings = match read {
            UserSettingsRead::Valid(settings) => settings,
            UserSettingsRead::Invalid(recovery) => {
                self.user_settings = UserSettingsState::Invalid(recovery);
                return;
            }
        };
        self.theme = ThemeStyles::new(settings.effective_theme, self.colors);
        if settings.tui_keybindings != self.keybindings {
            self.keybindings = settings.tui_keybindings.clone();
            self.help = HelpTexts::new(&self.keybindings);
        }
        self.overview.restyle();
        if self.overview.status == SETTINGS_INVALID {
            self.overview.status.clear();
        }
        if preferences {
            self.overview
                .set_files_sort(settings.tui_preferences.files_sort);
        }
        self.overview.set_projects_sort(settings.projects_sort);
        if let Some(diff) = &mut self.diff {
            diff.pager
                .restyle(self.theme.clone(), self.keybindings.clone());
            if diff.pager.status == SETTINGS_INVALID {
                diff.pager.status.clear();
            }
            if preferences {
                diff.pager.set_preferences(settings.tui_preferences);
            }
        }
        self.projects.set_sort(settings.projects_sort);
        self.user_settings = UserSettingsState::Valid(settings);
    }

    pub fn show(&mut self, view: View) {
        match view {
            View::Diff if self.diff.is_none() => return,
            View::Overview | View::Diff => {}
            View::Projects => self.projects.refresh(),
            View::Settings => {
                self.settings.status.clear();
                self.settings.reload();
            }
        }
        self.views.show(view);
    }

    pub fn close(&mut self) -> bool {
        self.views.close()
    }

    pub fn set_status(&mut self, status: String) {
        match self.views.top() {
            View::Overview => self.overview.status = status,
            View::Diff => {
                if let Some(diff) = &mut self.diff {
                    diff.pager.status = status;
                }
            }
            View::Projects => self.projects.status = status,
            View::Settings => self.settings.status = status,
        }
    }

    /// Routes an input to the shown screen, reporting what the runtime must do and whether the
    /// frame changed.
    pub fn handle(&mut self, event: &Event) -> (AppCommand, bool) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if keys::is_fixed_quit(*key) {
                    return (AppCommand::Quit, true);
                }
                let command = self.key(*key);
                (self.navigate(command), true)
            }
            Event::Resize(_, _) => (AppCommand::Continue, true),
            Event::Mouse(mouse) => {
                let (command, changed) = self.mouse(*mouse);
                (self.navigate(command), changed)
            }
            _ => (AppCommand::Continue, false),
        }
    }

    fn key(&mut self, key: KeyEvent) -> AppCommand {
        let settings = self.user_settings.valid();
        match self.views.top() {
            View::Overview => AppCommand::Overview(self.overview.key(
                key,
                &self.keybindings,
                self.help.overview(),
            )),
            View::Diff => self.diff.as_mut().map_or(AppCommand::Continue, |diff| {
                AppCommand::Diff(input::handle(&mut diff.pager, key))
            }),
            View::Projects => AppCommand::Projects(self.projects.key(
                key,
                &self.keybindings,
                settings,
                self.help.projects(),
            )),
            View::Settings => AppCommand::Settings(self.settings.key(
                key,
                &self.keybindings,
                &self.user_settings,
                self.help.settings(),
            )),
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) -> (AppCommand, bool) {
        let resting = matches!(mouse.kind, MouseEventKind::Moved | MouseEventKind::Up(_));
        match self.views.top() {
            View::Overview => {
                let overview = &mut self.overview;
                let hover = overview.hover;
                let command = overview.mouse(mouse, &self.keybindings, self.help.overview());
                let changed = hover != overview.hover || !resting;
                (AppCommand::Overview(command), changed)
            }
            View::Diff => {
                let Some(diff) = &mut self.diff else {
                    return (AppCommand::Continue, false);
                };
                let pager = &mut diff.pager;
                let (hover, selection) = (pager.hover, pager.selection);
                let action = input::mouse(pager, mouse);
                let changed = hover != pager.hover || selection != pager.selection || !resting;
                (AppCommand::Diff(action), changed)
            }
            View::Projects => {
                let hover = self.projects.hover;
                let command =
                    self.projects
                        .mouse(mouse, self.user_settings.valid(), self.help.projects());
                let changed = hover != self.projects.hover || !resting;
                (AppCommand::Projects(command), changed)
            }
            View::Settings => {
                let hover = self.settings.hover;
                let command = self
                    .settings
                    .mouse(mouse, &self.user_settings, self.help.settings());
                let changed = hover != self.settings.hover || !resting;
                (AppCommand::Settings(command), changed)
            }
        }
    }

    /// Performs screen changes itself and passes on every other command.
    fn navigate(&mut self, command: AppCommand) -> AppCommand {
        match command {
            AppCommand::Overview(OverviewCommand::Close)
            | AppCommand::Diff(Action::Quit)
            | AppCommand::Projects(ProjectsCommand::Close)
            | AppCommand::Settings(SettingsCommand::Close) => {
                if self.close() {
                    AppCommand::Continue
                } else {
                    AppCommand::Quit
                }
            }
            AppCommand::Overview(OverviewCommand::Show(view))
            | AppCommand::Diff(Action::Show(view))
            | AppCommand::Projects(ProjectsCommand::Show(view))
            | AppCommand::Settings(SettingsCommand::Show(view)) => {
                self.show(view);
                AppCommand::Continue
            }
            command => command,
        }
    }

    pub fn prepare_frame(&mut self, width: u16, height: u16) {
        let exit = if self.views.has_previous() {
            ScreenExit::Back
        } else {
            ScreenExit::Quit
        };
        let area = Rect::new(0, 0, width, height);
        match self.views.top() {
            View::Overview => {
                self.overview.exit = exit;
                self.overview
                    .prepare_frame(area, &self.keybindings, &self.theme);
            }
            View::Diff => {
                if let Some(diff) = &mut self.diff {
                    diff.pager.exit = exit;
                    diff.pager.prepare_frame(width, height);
                }
            }
            View::Projects => {
                self.projects.exit = exit;
                self.projects.prepare_frame(area, &self.keybindings);
            }
            View::Settings => {
                self.settings.exit = exit;
                self.settings
                    .prepare_frame(area, &self.keybindings, &self.user_settings);
            }
        }
    }

    pub fn draw(&self, frame: &mut Frame<'_>, diff_loading: bool) {
        match self.views.top() {
            View::Overview => overview::draw(
                frame,
                &self.overview,
                &self.theme,
                &self.keybindings,
                self.help.overview(),
            ),
            View::Diff => {
                if let Some(diff) = &self.diff {
                    render::draw(frame, &diff.pager, diff_loading);
                }
            }
            View::Projects => projects::draw(
                frame,
                &self.projects,
                &self.theme,
                &self.keybindings,
                self.help.projects(),
                self.presentation.describe_failure,
            ),
            View::Settings => settings::draw(
                frame,
                &self.settings,
                &self.user_settings,
                &self.theme,
                &self.keybindings,
                self.help.settings(),
            ),
        }
    }

    /// Whether the top screen shows what it read rather than a loading placeholder.
    pub fn shows_content(&self) -> bool {
        match self.views.top() {
            View::Overview => self.overview.has_section_content(),
            View::Diff => self
                .diff
                .as_ref()
                .is_some_and(|diff| diff.pager.has_loaded()),
            View::Projects | View::Settings => true,
        }
    }

    pub fn animating(&self) -> bool {
        match self.views.top() {
            View::Overview => self.overview.push_progress.is_running(),
            View::Diff => self.diff.as_ref().is_some_and(|diff| {
                diff.pager.push_progress.is_running() && !matches!(diff.pager.mode, Mode::Search(_))
            }),
            View::Projects => self.projects.push_progress.is_running(),
            View::Settings => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use gtl_wire::{
        diff_target::DiffTarget,
        terminal_diff::{TerminalChanges, overview::ReadTerminalOverview},
        viewer::push::ViewerPushPreview,
    };
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    use super::{App, AppCommand, ProjectScopeFilter};
    use crate::{
        Launch, Presentation,
        backend::UserSettingsRead,
        dialog::Confirmation,
        overview::{DiffOpening, section::SectionSource},
        screen::ScreenExit,
        tests::user_settings,
        views::View,
    };

    fn confirmation(_: &ViewerPushPreview) -> Confirmation {
        Confirmation {
            heading: String::new(),
            details: Vec::new(),
            question: String::new(),
        }
    }

    fn source() -> SectionSource {
        SectionSource::Repository(ReadTerminalOverview {
            working_directory: "/fixture/repositories/example-app".into(),
            target: DiffTarget::Unpushed,
        })
    }

    fn app() -> App {
        App::new(
            UserSettingsRead::Valid(Box::new(user_settings())),
            Launch::Comparison(source().diff_request(TerminalChanges::Comparison)),
            ProjectScopeFilter::DefaultScope,
            Presentation {
                describe_failure: |error| error.to_string(),
                push_confirmation: confirmation,
            },
            true,
        )
    }

    fn press(app: &mut App, character: char) -> AppCommand {
        app.handle(&Event::Key(KeyEvent::new(
            KeyCode::Char(character),
            KeyModifiers::NONE,
        )))
        .0
    }

    #[test]
    fn screens_open_over_the_overview_and_quit_only_from_the_last_one() {
        let mut app = app();
        assert_eq!(app.views.top(), View::Overview);
        app.prepare_frame(100, 30);
        assert_eq!(app.overview.exit, ScreenExit::Quit);
        assert!(matches!(press(&mut app, 'P'), AppCommand::Continue));
        assert_eq!(app.views.top(), View::Projects);
        app.prepare_frame(100, 30);
        assert_eq!(app.projects.exit, ScreenExit::Back);
        assert!(matches!(press(&mut app, ','), AppCommand::Continue));
        assert_eq!(app.views.top(), View::Settings);
        assert!(matches!(press(&mut app, 'P'), AppCommand::Continue));
        assert!(matches!(press(&mut app, 'q'), AppCommand::Continue));
        assert_eq!(app.views.top(), View::Settings);
        assert!(matches!(press(&mut app, 'q'), AppCommand::Continue));
        assert_eq!(app.views.top(), View::Overview);
        assert!(matches!(press(&mut app, 'q'), AppCommand::Quit));
    }

    #[test]
    fn the_diff_opens_above_the_overview_and_returns_to_it() {
        let mut app = app();
        app.open_diff(DiffOpening {
            request: source().diff_request(TerminalChanges::Uncommitted),
            file: Some("src/lib.rs".into()),
            section: source(),
        });
        assert_eq!(app.views.top(), View::Diff);
        assert!(matches!(press(&mut app, 'P'), AppCommand::Continue));
        assert!(matches!(press(&mut app, 'D'), AppCommand::Continue));
        assert_eq!(app.views.top(), View::Overview);
        assert!(!app.views.contains(View::Diff));
        app.views.show(View::Diff);
        assert!(matches!(press(&mut app, 'q'), AppCommand::Continue));
        assert_eq!(app.views.top(), View::Overview);
    }
}
