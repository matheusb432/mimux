use std::{
    io::{self, BufWriter, Stdout},
    path::Path,
    time::Duration,
};

use futures_util::{StreamExt as _, stream::FuturesUnordered};
use gtl_client::{RequestFailure, terminal_diff::TerminalDiffError};
use gtl_models::{
    failure::{Failure, RepositoryFailure},
    paths::ProjectName,
    projects::scope::ProjectScopeFilter,
    settings::{ProjectsSort, TuiPreferences},
};
use gtl_wire::{
    terminal_diff::overview::TerminalOverview,
    viewer::{
        EditSettingsRequest, FieldUpdate, ResetSettingsOk,
        commit_search::{SearchViewerCommits, ViewerCommitSearchResult},
        projects::{SetViewerProjectStatus, ViewerProjectPage},
        push::CreateViewerPush,
    },
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    crossterm::{
        cursor::Show,
        event::{DisableMouseCapture, EnableMouseCapture, EventStream},
        execute,
        terminal::{EnterAlternateScreen, enable_raw_mode},
    },
};
use tokio::{
    task::{JoinError, JoinHandle},
    time::{Instant, MissedTickBehavior},
};

use self::{
    frames::{FramePacer, frame_due},
    pushes::{PushOrigin, PushStep, Pushes},
    status_retry::{StatusRetry, status_retry_due},
};
use super::{
    Launch, Presentation,
    app::{App, AppCommand, SETTINGS_INVALID},
    backend::{self, Reports, Snapshot, StatusReport, UserSettingsRead},
    clipboard::Clipboard,
    editor_process,
    input::Action,
    motion::Direction,
    overview::{HistoryFilesRead, OverviewCommand, SectionLoaded, pending::ProjectListing},
    projects::ProjectsCommand,
    push::{self, PushId},
    settings::SettingsCommand,
    views::View,
};

mod frames;
mod pushes;
mod status_retry;

const OUTPUT_BUFFER_BYTES: usize = 64 * 1024;
const WRITES_WAIT_MAX: Duration = Duration::from_secs(3);

type Screen = Terminal<CrosstermBackend<BufWriter<Stdout>>>;

pub(super) async fn run(
    launch: Launch,
    scope: ProjectScopeFilter,
    presentation: Presentation,
) -> anyhow::Result<()> {
    gtl_stage_trace::mark!("client.runtime.ready");
    let read = backend::read_user_settings().await?;
    let invalid_at_start = matches!(read, UserSettingsRead::Invalid(_));
    install_panic_hook();
    let _restore = TerminalGuard;
    gtl_stage_trace::mark!("terminal.start");
    let mut terminal = enter_terminal()?;
    gtl_stage_trace::mark!("terminal.ready");
    let first_read_exits = matches!(launch, Launch::Comparison(_));
    let mut app = App::new(read, launch, scope, presentation, colors_enabled());
    let mut tasks = Tasks::new(app.saved_preferences(), first_read_exits);
    if invalid_at_start {
        app.show(View::Settings);
    }
    let mut events = EventStream::new();
    let mut frames = FramePacer::new(Instant::now());
    let mut animation = tokio::time::interval(push::ANIMATION_INTERVAL);
    animation.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tasks.sync(&mut app);
        let animating = app.animating();
        tokio::select! {
            biased;
            done = tasks.next_done() => {
                tasks.apply_paced(done?, &mut app, terminal.backend_mut(), &mut frames)?;
            }
            () = frame_due(frames.deadline()), if frames.wants_frame() => {
                gtl_stage_trace::mark!("draw.start");
                terminal.draw(|frame| {
                    app.prepare_frame(frame.area().width, frame.area().height);
                    gtl_stage_trace::mark!("draw.prepared");
                    app.draw(frame, tasks.snapshot.is_some());
                    gtl_stage_trace::mark!("draw.rendered");
                })?;
                gtl_stage_trace::mark!("draw.end");
                frames.frame_drawn(Instant::now());
            }
            _ = animation.tick(), if animating => frames.request_frame(),
            event = events.next() => {
                let Some(event) = event else { break; };
                gtl_stage_trace::mark!("input.event");
                let (command, changed) = app.handle(&event?);
                frames.input_applied(changed, Instant::now());
                match command {
                    AppCommand::Quit => break,
                    AppCommand::Settings(SettingsCommand::EditFile(path)) => {
                        drop(events);
                        edit_file(&mut app, &path).await;
                        events = EventStream::new();
                        terminal = new_terminal()?;
                        frames.request_frame();
                    }
                    command => tasks.act(command, &mut app, terminal.backend_mut()),
                }
                tasks.save_preferences(&app);
                tokio::task::consume_budget().await;
            }
        }
    }
    let preferences = app.preferences();
    tasks.finish(preferences, terminal.backend_mut()).await
}

async fn edit_file(app: &mut App, path: &Path) {
    let result = editor_process::edit(path).await;
    app.settings.reload();
    app.set_status(match result {
        Ok(()) => String::new(),
        Err(error) => format!("{error:#}"),
    });
}

enum Done {
    Clipboard(anyhow::Result<()>),
    CopyText(anyhow::Result<String>),
    Preferences(anyhow::Result<()>),
    Push(PushId, PushStep),
    Snapshot(anyhow::Result<Snapshot>),
    Section(SectionLoaded),
    Listing(anyhow::Result<ProjectListing>),
    OverviewCommitSearch(anyhow::Result<ViewerCommitSearchResult>),
    HistoryFiles(anyhow::Result<TerminalOverview>),
    Rows(super::paging::RowRead),
    Search(super::paging::SearchRead),
    ProjectsPage(anyhow::Result<ViewerProjectPage>),
    Status(Option<StatusReport>),
    StatusRetry,
    ProjectStatusSaved(anyhow::Result<()>),
    ProjectSaved(anyhow::Result<()>),
    SortSaved(anyhow::Result<()>),
    SettingsRead(anyhow::Result<UserSettingsRead>),
    SettingsSaved(anyhow::Result<()>),
    SettingsReset(anyhow::Result<ResetSettingsOk>),
}

struct Tasks {
    clipboard: Clipboard,
    copy_read: Option<JoinHandle<anyhow::Result<String>>>,
    copy_pending: Option<super::paging::CopyRequest>,
    /// Whether failing to read the explicit comparison ends the session, until it is read.
    first_read_exits: bool,
    /// Section reads, which the Overview bounds.
    sections: FuturesUnordered<JoinHandle<SectionLoaded>>,
    listing: Option<JoinHandle<anyhow::Result<ProjectListing>>>,
    overview_search: Option<JoinHandle<anyhow::Result<ViewerCommitSearchResult>>>,
    overview_search_request: Option<SearchViewerCommits>,
    history_files: Option<JoinHandle<anyhow::Result<TerminalOverview>>>,
    history_files_request: Option<HistoryFilesRead>,
    snapshot: Option<JoinHandle<anyhow::Result<Snapshot>>>,
    rows: Option<JoinHandle<super::paging::RowRead>>,
    search: Option<JoinHandle<super::paging::SearchRead>>,
    pushes: Pushes,
    preferences: Option<JoinHandle<anyhow::Result<()>>>,
    /// The layout last sent to or read from the server.
    preferences_saved: TuiPreferences,
    projects_page: Option<JoinHandle<anyhow::Result<ViewerProjectPage>>>,
    statuses: Option<Reports<StatusReport>>,
    status_retry: StatusRetry,
    project_status: Option<JoinHandle<anyhow::Result<()>>>,
    project_status_request: Option<SetViewerProjectStatus>,
    project_save: Option<JoinHandle<anyhow::Result<()>>>,
    project_save_name: Option<ProjectName>,
    sort_save: Option<JoinHandle<anyhow::Result<()>>>,
    /// A sort chosen while an earlier one was still saving.
    sort_unsaved: Option<ProjectsSort>,
    settings_read: Option<JoinHandle<anyhow::Result<UserSettingsRead>>>,
    settings_save: Option<JoinHandle<anyhow::Result<()>>>,
    settings_reset: Option<JoinHandle<anyhow::Result<ResetSettingsOk>>>,
}

impl Tasks {
    fn new(preferences_saved: TuiPreferences, first_read_exits: bool) -> Self {
        Self {
            clipboard: Clipboard::new(),
            copy_read: None,
            copy_pending: None,
            first_read_exits,
            sections: FuturesUnordered::new(),
            listing: None,
            overview_search: None,
            overview_search_request: None,
            history_files: None,
            history_files_request: None,
            snapshot: None,
            rows: None,
            search: None,
            pushes: Pushes::default(),
            preferences: None,
            preferences_saved,
            projects_page: None,
            statuses: None,
            status_retry: StatusRetry::new(),
            project_status: None,
            project_status_request: None,
            project_save: None,
            project_save_name: None,
            sort_save: None,
            sort_unsaved: None,
            settings_read: None,
            settings_save: None,
            settings_reset: None,
        }
    }

    async fn next_done(&mut self) -> Result<Done, JoinError> {
        Ok(tokio::select! {
            biased;
            result = self.clipboard.completed() => Done::Clipboard(result),
            result = join_pending(&mut self.copy_read) => { self.copy_read = None; Done::CopyText(result?) },
            result = join_pending(&mut self.preferences) => Done::Preferences(result?),
            (push, step) = self.pushes.next() => Done::Push(push, step?),
            result = join_pending(&mut self.snapshot) => Done::Snapshot(result?),
            Some(result) = self.sections.next(), if !self.sections.is_empty() => Done::Section(result?),
            result = join_pending(&mut self.listing) => { self.listing = None; Done::Listing(result?) },
            result = join_pending(&mut self.overview_search) => Done::OverviewCommitSearch(result?),
            result = join_pending(&mut self.history_files) => Done::HistoryFiles(result?),
            result = join_pending(&mut self.rows) => { self.rows = None; Done::Rows(result?) },
            result = join_pending(&mut self.search) => { self.search = None; Done::Search(result?) },
            result = join_pending(&mut self.projects_page) => Done::ProjectsPage(result?),
            report = next_report(&mut self.statuses) => Done::Status(report),
            () = status_retry_due(self.status_retry.deadline()) => Done::StatusRetry,
            result = join_pending(&mut self.project_status) => Done::ProjectStatusSaved(result?),
            result = join_pending(&mut self.project_save) => Done::ProjectSaved(result?),
            result = join_pending(&mut self.sort_save) => Done::SortSaved(result?),
            result = join_pending(&mut self.settings_read) => Done::SettingsRead(result?),
            result = join_pending(&mut self.settings_save) => Done::SettingsSaved(result?),
            result = join_pending(&mut self.settings_reset) => Done::SettingsReset(result?),
        })
    }

    /// Starts the reads the shown screen needs, stops following statuses nobody sees, and
    /// releases a closed diff's page session, which holds one of the server's few readers.
    fn sync(&mut self, app: &mut App) {
        self.pushes.offer_waiting(app);
        self.sync_overview_reads(app);
        if let Some(diff) = &mut app.diff
            && !app.views.contains(View::Diff)
        {
            if let Some(task) = self.snapshot.take() {
                task.abort();
            }
            diff.pager.release();
        } else if let Some(diff) = &app.diff {
            if self.snapshot.is_none() && diff.pager.needs_context() {
                self.snapshot = Some(backend::read_snapshot(
                    diff.request.clone(),
                    false,
                    diff.pager.preferences(),
                    diff.pager.row_anchor(),
                ));
            }
            if self.snapshot.is_none() && self.rows.is_none() {
                self.rows = diff.pager.row_request().map(backend::read_rows);
            }
            if self.snapshot.is_none() && self.search.is_none() {
                self.search = diff.pager.search_request().map(backend::search_rows);
            }
        }
        if self.settings_read.is_none() && app.settings.take_reload() {
            self.settings_read = Some(backend::reread_user_settings());
        }
        if app.views.top() != View::Projects {
            let retrying = self.status_retry.deadline().is_some();
            if self.statuses.take().is_some() || retrying {
                self.status_retry.stopped();
                app.projects.statuses_stopped();
            }
            return;
        }
        if self.projects_page.is_some() {
            return;
        }
        if let Some(request) = app.projects.take_page_request() {
            self.projects_page = Some(backend::list_projects(request));
        } else if let Some(selection) = app.projects.take_status_selection() {
            self.statuses = Some(backend::follow_project_statuses(selection));
            self.status_retry.followed(Instant::now());
        }
    }

    fn sync_overview_reads(&mut self, app: &mut App) {
        let overview = &mut app.overview;
        while let Some(read) = overview.take_read_request() {
            self.sections.push(backend::read_section(read));
        }
        if let Some(request) = overview.take_listing_request() {
            if let Some(task) = self.listing.take() {
                task.abort();
            }
            self.listing = Some(backend::list_pending_projects(request));
        }
        let search = overview.commit_search_request();
        if search != self.overview_search_request {
            if let Some(task) = self.overview_search.take() {
                task.abort();
            }
            self.overview_search = search.clone().map(backend::search_commits);
            self.overview_search_request = search;
        }
        let files = overview.history_files_request();
        if files != self.history_files_request {
            if let Some(task) = self.history_files.take() {
                task.abort();
            }
            self.history_files = files
                .as_ref()
                .map(|read| backend::read_overview(read.request.clone()));
            self.history_files_request = files;
        }
    }

    /// Applies `done`, whose frame draws at once when it replaces the top screen's placeholder.
    fn apply_paced(
        &mut self,
        done: Done,
        app: &mut App,
        output: &mut impl io::Write,
        frames: &mut FramePacer,
    ) -> anyhow::Result<()> {
        let placeholder_shown = !app.shows_content();
        self.apply(done, app, output)?;
        frames.task_applied(placeholder_shown && app.shows_content());
        Ok(())
    }

    fn apply(
        &mut self,
        done: Done,
        app: &mut App,
        output: &mut impl io::Write,
    ) -> anyhow::Result<()> {
        let describe_failure = app.presentation.describe_failure;
        match done {
            Done::CopyText(result) => self.copy_text_read(app, output, result),
            Done::Clipboard(result) => {
                let busy = self.clipboard.busy();
                if let Some(diff) = &mut app.diff {
                    diff.pager.status = copy_status(result, busy);
                }
            }
            Done::Preferences(result) => {
                self.preferences = None;
                if let (Err(error), Some(diff)) = (result, &mut app.diff) {
                    diff.pager.status = describe_failure(&error);
                }
            }
            Done::Push(push, step) => self.pushes.advance(push, step, app),
            Done::Snapshot(result) => {
                gtl_stage_trace::mark!("snapshot.done");
                self.snapshot_read(app, result);
                gtl_stage_trace::mark!("snapshot.applied");
            }
            Done::Section(loaded) => {
                gtl_stage_trace::mark!("section.done");
                self.section_read(app, loaded)?;
                gtl_stage_trace::mark!("section.applied");
            }
            Done::Listing(result) => app
                .overview
                .listing_loaded(result.map_err(|error| describe_failure(&error))),
            Done::OverviewCommitSearch(result) => self.overview_search_done(app, result),
            Done::HistoryFiles(result) => self.history_files_done(app, result),
            Done::Rows(read) => {
                if let Some(diff) = &mut app.diff {
                    diff.pager.rows_read(read);
                }
            }
            Done::Search(read) => {
                if let Some(diff) = &mut app.diff {
                    diff.pager.search_read(read);
                }
            }
            Done::ProjectsPage(result) => {
                self.projects_page = None;
                app.projects.page_loaded(result, describe_failure);
            }
            Done::Status(Some(report)) => app.projects.status_reported(report),
            Done::Status(None) => {
                self.statuses = None;
                self.status_retry.ended(Instant::now());
                app.projects.statuses_ended();
            }
            Done::StatusRetry => {
                self.status_retry.fired();
                app.projects.statuses_stopped();
            }
            Done::ProjectStatusSaved(result) => {
                self.project_status = None;
                if let Some(request) = self.project_status_request.take() {
                    app.projects
                        .status_saved(result, &request, describe_failure);
                }
            }
            Done::ProjectSaved(result) => {
                self.project_save = None;
                if let Some(name) = self.project_save_name.take() {
                    app.projects.project_saved(result, &name, describe_failure);
                }
                app.settings.reload();
            }
            Done::SortSaved(result) => self.sort_saved(app, result),
            Done::SettingsRead(result) => {
                self.settings_read = None;
                match result {
                    Ok(read) => self.settings_read_done(app, read),
                    Err(error) => app.settings.reload_failed(describe_failure(&error)),
                }
            }
            Done::SettingsSaved(result) => {
                self.settings_save = None;
                app.settings.saved(result, describe_failure);
            }
            Done::SettingsReset(result) => {
                self.settings_reset = None;
                app.settings.reset_done(result, describe_failure);
            }
        }
        Ok(())
    }

    fn history_files_done(&mut self, app: &mut App, result: anyhow::Result<TerminalOverview>) {
        self.history_files = None;
        if let Some(read) = self.history_files_request.take() {
            let result = result.map_err(|error| (app.presentation.describe_failure)(&error));
            app.overview.history_files_loaded(read, result);
        }
    }

    fn overview_search_done(
        &mut self,
        app: &mut App,
        result: anyhow::Result<ViewerCommitSearchResult>,
    ) {
        self.overview_search = None;
        let overview = &mut app.overview;
        if overview.commit_search_request() != self.overview_search_request {
            return;
        }
        let result = result.unwrap_or_else(|error| {
            overview.status = (app.presentation.describe_failure)(&error);
            ViewerCommitSearchResult {
                commits: Vec::new(),
                total_matches: 0,
                branch: None,
            }
        });
        overview.commit_search_loaded(result);
    }

    fn settings_read_done(&mut self, app: &mut App, read: UserSettingsRead) {
        let layout_settled = self.preferences.is_none();
        app.apply_settings(read, layout_settled);
        if layout_settled && app.user_settings.valid().is_some() {
            self.preferences_saved = app.saved_preferences();
        }
    }

    /// Ends the session when the explicit comparison cannot open, unless Settings must stand
    /// in; a launch directory outside any repository only drops the pin.
    fn section_read(&mut self, app: &mut App, loaded: SectionLoaded) -> anyhow::Result<()> {
        let overview = &mut app.overview;
        if let Err(error) = &loaded.result
            && changed_during_read(error)
            && overview.read_raced_a_change(&loaded.read)
        {
            return Ok(());
        }
        let first_read_exits = std::mem::take(&mut self.first_read_exits);
        let result = match loaded.result {
            Ok(content) => Ok(content),
            Err(error)
                if outside_repository(&error) && overview.pin_outside_repository(&loaded.read) =>
            {
                return Ok(());
            }
            Err(error) if first_read_exits && app.user_settings.valid().is_some() => {
                return Err(error);
            }
            Err(error) => Err((app.presentation.describe_failure)(&error)),
        };
        overview.section_loaded(&loaded.read, result);
        if app.user_settings.valid().is_none() {
            SETTINGS_INVALID.clone_into(&mut overview.status);
        }
        Ok(())
    }

    fn snapshot_read(&mut self, app: &mut App, result: anyhow::Result<Snapshot>) {
        self.snapshot = None;
        let mut snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let message = (app.presentation.describe_failure)(&error);
                if let Some(diff) = &mut app.diff {
                    diff.pager.load_failed(message);
                }
                return;
            }
        };
        if let Some(read) = snapshot.settings {
            self.settings_read_done(app, read);
        }
        let invalid = app.user_settings.valid().is_none();
        let Some(diff) = &mut app.diff else {
            return;
        };
        if snapshot.anchor != diff.pager.row_anchor() {
            snapshot.document.initial_position = None;
        }
        diff.pager.replace(snapshot.document);
        if invalid {
            SETTINGS_INVALID.clone_into(&mut diff.pager.status);
        }
    }

    fn begin_copy(&mut self, pager: &mut super::pager::Pager, output: &mut impl io::Write) {
        let Some(request) = pager
            .selection
            .and_then(|selection| selection.remote_copy(pager))
        else {
            copy_selection(&mut self.clipboard, output, pager);
            return;
        };
        if self.copy_read.is_some() {
            self.copy_pending = Some(request);
        } else {
            self.copy_read = Some(backend::copy_selection(request));
        }
        pager.status = "Copying selection…".into();
    }

    fn copy_text_read(
        &mut self,
        app: &mut App,
        output: &mut impl io::Write,
        result: anyhow::Result<String>,
    ) {
        if let Some(request) = self.copy_pending.take() {
            self.copy_read = Some(backend::copy_selection(request));
            return;
        }
        let result = result.and_then(|text| self.clipboard.copy(output, text));
        app.set_status(copy_status(result, self.clipboard.busy()));
    }

    fn act(&mut self, command: AppCommand, app: &mut App, output: &mut impl io::Write) {
        match command {
            AppCommand::Overview(command) => self.act_overview(command, app),
            AppCommand::Diff(action) => self.act_diff(action, app, output),
            AppCommand::Projects(command) => self.act_projects(command, app),
            AppCommand::Settings(command) => self.act_settings(command),
            AppCommand::Continue | AppCommand::Quit => {}
        }
    }

    fn act_overview(&mut self, command: OverviewCommand, app: &mut App) {
        match command {
            OverviewCommand::OpenDiff(opening) => {
                gtl_stage_trace::mark!("diff.open");
                if let Some(task) = self.snapshot.take() {
                    task.abort();
                }
                app.open_diff(opening);
                self.read_diff(app, false);
            }
            OverviewCommand::Push(request) => self.pushes.plan(PushOrigin::Overview, request, app),
            OverviewCommand::StartPush(start) => self.pushes.start(PushOrigin::Overview, start),
            OverviewCommand::Refresh => {
                app.overview.refresh();
                app.settings.reload();
            }
            OverviewCommand::ToggleScope => app.overview.toggle_scope(),
            OverviewCommand::None | OverviewCommand::Show(_) | OverviewCommand::Close => {}
        }
    }

    fn act_diff(&mut self, action: Action, app: &mut App, output: &mut impl io::Write) {
        if let Action::Project(direction) = action {
            return self.open_project_diff(direction, app);
        }
        let Some(diff) = &mut app.diff else {
            return;
        };
        let pager = &mut diff.pager;
        match action {
            Action::CopySelection => self.begin_copy(pager, output),
            Action::Refresh if self.snapshot.is_none() => {
                self.snapshot = Some(backend::read_snapshot(
                    diff.request.clone(),
                    true,
                    pager.preferences(),
                    pager.row_anchor(),
                ));
                pager.status.clear();
            }
            Action::Push => {
                if let Some(request) = pager.begin_push() {
                    self.pushes.plan(PushOrigin::Diff, request, app);
                }
            }
            Action::StartPush(start) => self.pushes.start(PushOrigin::Diff, start),
            Action::Quit
            | Action::Show(_)
            | Action::Refresh
            | Action::Continue
            | Action::Project(_) => {}
        }
    }

    /// Replaces the diff with the adjacent section's.
    fn open_project_diff(&mut self, direction: Direction, app: &mut App) {
        if app.open_project_diff(direction) {
            if let Some(task) = self.snapshot.take() {
                task.abort();
            }
            self.read_diff(app, false);
        }
    }

    fn act_projects(&mut self, command: ProjectsCommand, app: &mut App) {
        match command {
            ProjectsCommand::Open(project) => {
                self.first_read_exits = false;
                app.projects.status.clear();
                app.pin_project(&project);
            }
            ProjectsCommand::Push(project) => self.pushes.plan(
                PushOrigin::Projects,
                CreateViewerPush::TerminalProject { path: project.path },
                app,
            ),
            ProjectsCommand::StartPush(start) => self.pushes.start(PushOrigin::Projects, start),
            ProjectsCommand::SetStatus(request) if self.project_status.is_none() => {
                self.project_status = Some(backend::set_project_status(request.clone()));
                self.project_status_request = Some(request);
            }
            ProjectsCommand::Save(save) if self.project_save.is_none() => {
                let save = *save;
                self.project_save = Some(backend::save_project(save.comparison, save.confirmation));
                self.project_save_name = Some(save.name);
            }
            ProjectsCommand::SaveSort(sort) => {
                if self.sort_save.is_some() {
                    self.sort_unsaved = Some(sort);
                } else {
                    self.save_sort(sort);
                }
            }
            ProjectsCommand::None
            | ProjectsCommand::Show(_)
            | ProjectsCommand::Close
            | ProjectsCommand::SetStatus(_)
            | ProjectsCommand::Save(_) => {}
        }
    }

    fn sort_saved(&mut self, app: &mut App, result: anyhow::Result<()>) {
        self.sort_save = None;
        if let Err(error) = result {
            app.projects.status = (app.presentation.describe_failure)(&error);
        }
        if let Some(sort) = self.sort_unsaved.take() {
            self.save_sort(sort);
        } else {
            app.settings.reload();
        }
    }

    fn save_sort(&mut self, sort: ProjectsSort) {
        self.sort_save = Some(backend::edit_settings(EditSettingsRequest {
            projects_sort: FieldUpdate::Update(sort),
            ..EditSettingsRequest::default()
        }));
    }

    fn act_settings(&mut self, command: SettingsCommand) {
        match command {
            SettingsCommand::Save(request) if self.settings_save.is_none() => {
                self.settings_save = Some(backend::edit_settings(*request));
            }
            SettingsCommand::Reset(request) if self.settings_reset.is_none() => {
                self.settings_reset = Some(backend::reset_settings(request));
            }
            SettingsCommand::None
            | SettingsCommand::Show(_)
            | SettingsCommand::Close
            | SettingsCommand::Save(_)
            | SettingsCommand::Reset(_)
            | SettingsCommand::EditFile(_) => {}
        }
    }

    fn read_diff(&mut self, app: &App, read_settings: bool) {
        if let Some(diff) = &app.diff {
            self.snapshot = Some(backend::read_snapshot(
                diff.request.clone(),
                read_settings,
                diff.pager.preferences(),
                diff.pager.row_anchor(),
            ));
        }
    }

    fn save_preferences(&mut self, app: &App) {
        let desired = app.preferences();
        if self.preferences.is_none() && desired != self.preferences_saved {
            self.preferences = Some(backend::save_preferences(self.preferences_saved, desired));
            self.preferences_saved = desired;
        }
    }

    /// Lets writes the server has not acknowledged reach it; the server owns the rest.
    async fn finish(
        mut self,
        preferences: TuiPreferences,
        output: &mut impl io::Write,
    ) -> anyhow::Result<()> {
        if let Some(read) = self.copy_read.take() {
            let abort = read.abort_handle();
            let result = tokio::time::timeout(WRITES_WAIT_MAX, async {
                let result = read.await?;
                match self.copy_pending.take() {
                    Some(request) => request.session.copy(&request.selection).await,
                    None => result,
                }
            })
            .await;
            abort.abort();
            let text = result.map_err(|_| {
                anyhow::anyhow!("Selection was not copied before the terminal closed")
            })??;
            self.clipboard.copy(output, text)?;
        }
        for task in [
            self.snapshot.map(|task| task.abort_handle()),
            self.listing.map(|task| task.abort_handle()),
            self.overview_search.map(|task| task.abort_handle()),
            self.history_files.map(|task| task.abort_handle()),
            self.rows.map(|task| task.abort_handle()),
            self.search.map(|task| task.abort_handle()),
            self.projects_page.map(|task| task.abort_handle()),
            self.settings_read.map(|task| task.abort_handle()),
        ]
        .into_iter()
        .flatten()
        {
            task.abort();
        }
        for task in &self.sections {
            task.abort();
        }
        drop(self.statuses.take());
        self.pushes.finish(WRITES_WAIT_MAX).await?;
        tokio::time::timeout(WRITES_WAIT_MAX, async {
            for task in [
                self.preferences.take(),
                self.project_status.take(),
                self.project_save.take(),
                self.sort_save.take(),
                self.settings_save.take(),
            ]
            .into_iter()
            .flatten()
            {
                task.await??;
            }
            if let Some(task) = self.settings_reset.take() {
                task.await??;
            }
            if preferences != self.preferences_saved {
                backend::save_preferences(self.preferences_saved, preferences).await??;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .map_err(|_| anyhow::anyhow!("the terminal layout was not saved before it closed"))??;
        self.clipboard.finish().await
    }
}

fn outside_repository(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<TerminalDiffError>(),
        Some(TerminalDiffError::Request(client)) if matches!(
            client.failure(),
            RequestFailure::Failed(Failure::Repository(RepositoryFailure::NotARepository { .. }))
        )
    )
}

fn changed_during_read(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<TerminalDiffError>(),
        Some(TerminalDiffError::Request(client))
            if matches!(client.failure(), RequestFailure::Failed(Failure::Changed))
    )
}

struct TerminalGuard;

fn install_panic_hook() {
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        previous_hook(info);
    }));
}

fn enter_terminal() -> io::Result<Screen> {
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)?;
    new_terminal()
}

/// A terminal whose first draw repaints every cell.
fn new_terminal() -> io::Result<Screen> {
    Terminal::new(CrosstermBackend::new(BufWriter::with_capacity(
        OUTPUT_BUFFER_BYTES,
        io::stdout(),
    )))
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn restore_terminal() {
    let _ = execute!(io::stdout(), DisableMouseCapture, Show);
    ratatui::restore();
}

fn colors_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
}

fn copy_selection(
    clipboard: &mut Clipboard,
    output: &mut impl io::Write,
    pager: &mut super::pager::Pager,
) {
    let Some(selection) = pager.selection else {
        return;
    };
    let result = selection
        .text(pager)
        .and_then(|text| clipboard.copy(output, text));
    pager.status = copy_status(result, clipboard.busy());
}

fn copy_status(result: anyhow::Result<()>, pending: bool) -> String {
    match result {
        Ok(()) if pending => "Copying selection…".into(),
        Ok(()) => "Selection sent to terminal clipboard".into(),
        Err(error) => format!("Could not copy: {error}"),
    }
}

async fn join_pending<T>(task: &mut Option<JoinHandle<T>>) -> Result<T, JoinError> {
    match task {
        Some(task) => task.await,
        None => std::future::pending().await,
    }
}

async fn next_report<T>(reports: &mut Option<Reports<T>>) -> Option<T> {
    match reports {
        Some(reports) => reports.next().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests;
