//! Follows the git module for the window: connects through mimux-server's listener, watches the
//! viewer's version and project statuses, reloads the shell the module keeps, and runs the pages'
//! requests off the GTK thread, handing their results back to it.

use std::{
    cell::{Cell, OnceCell, RefCell},
    future::Future,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

use gtk4::glib;
use gtl_client::{ViewerClient, ViewerClientError};
use gtl_models::{
    failure::{Failure, SettingsFailure},
    viewer::ViewerVersion,
};
use gtl_wire::viewer::{
    EditSettingsRequest, ViewerActiveState, ViewerShell, ViewerStateChanged, ViewerTabRequest,
    ViewerUserSettings, WatchViewer, projects::ViewerProjectSelection,
};
use libadwaita::prelude::*;
use mimux_client::local_server;
use mimux_gui::{git_viewer::labels::error_text, server_access::ServerAccess};
use mimux_models::connections::ConfiguredServerPort;

use super::{diff_page::DiffPage, projects_page::ProjectsPage};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const RECONNECT_DELAY: Duration = Duration::from_secs(2);
const SETTINGS_RETRY_DELAY: Duration = Duration::from_secs(5);
/// Bounds the watch events waiting for the GTK thread.
const WATCH_EVENTS_MAX: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Projects,
    Diff,
}

/// The widgets the controller updates, which the window builds once.
pub(super) struct Ui {
    pub(super) stack: gtk4::Stack,
    pub(super) banner: libadwaita::Banner,
    pub(super) toasts: libadwaita::ToastOverlay,
    pub(super) projects_button: gtk4::ToggleButton,
    pub(super) projects: Rc<ProjectsPage>,
    pub(super) diff: Rc<DiffPage>,
}

pub(super) struct Controller {
    port: ConfiguredServerPort,
    runtime: tokio::runtime::Handle,
    client: RefCell<Option<ViewerClient>>,
    /// The server instance the shell came from; a restarted server numbers versions anew.
    instance: RefCell<Option<String>>,
    /// Counts connections, so a reply from an earlier one is dropped.
    session: Cell<u64>,
    shell: RefCell<Option<Rc<ViewerShell>>>,
    observed_version: Cell<Option<ViewerVersion>>,
    focus_version: Cell<Option<ViewerVersion>>,
    watch: tokio::sync::watch::Sender<WatchViewer>,
    reconnect: Arc<tokio::sync::Notify>,
    settings: RefCell<Option<ViewerUserSettings>>,
    page: Cell<Page>,
    ui: OnceCell<Ui>,
    window_visible: Cell<bool>,
    closed: Cell<bool>,
    /// Whether the last shell read found gtl's settings invalid.
    settings_invalid: Cell<bool>,
    /// Pushes the window prepared or follows, by source, so one source runs one push at a time.
    pushes: RefCell<std::collections::HashSet<String>>,
    window: OnceCell<gtk4::Widget>,
}

impl Controller {
    pub(super) fn new(port: ConfiguredServerPort, runtime: tokio::runtime::Handle) -> Rc<Self> {
        Rc::new(Self {
            port,
            runtime,
            client: RefCell::default(),
            instance: RefCell::default(),
            session: Cell::new(0),
            shell: RefCell::default(),
            observed_version: Cell::new(None),
            focus_version: Cell::new(None),
            watch: tokio::sync::watch::Sender::new(WatchViewer::default()),
            reconnect: Arc::default(),
            settings: RefCell::default(),
            page: Cell::new(Page::Projects),
            ui: OnceCell::new(),
            window_visible: Cell::new(true),
            closed: Cell::new(false),
            settings_invalid: Cell::new(false),
            pushes: RefCell::default(),
            window: OnceCell::new(),
        })
    }

    pub(super) fn attach(self: &Rc<Self>, window: &gtk4::Widget, ui: Ui) {
        if self.ui.set(ui).is_err() || self.window.set(window.clone()).is_err() {
            return;
        }
        glib::spawn_future_local(Self::maintain_connection(Rc::downgrade(self)));
    }

    /// The window's widgets, which [`Self::attach`] gave before anything runs.
    #[expect(
        clippy::expect_used,
        reason = "the window attaches its widgets before it runs"
    )]
    pub(super) fn ui(&self) -> &Ui {
        self.ui
            .get()
            .expect("the window attaches its widgets before it runs")
    }

    /// The window, which dialogs present over.
    #[expect(
        clippy::expect_used,
        reason = "the window attaches itself before it runs"
    )]
    pub(super) fn window_widget(&self) -> &gtk4::Widget {
        self.window
            .get()
            .expect("the window attaches itself before it runs")
    }

    pub(super) fn diff_page(&self) -> Option<Rc<DiffPage>> {
        self.ui.get().map(|ui| Rc::clone(&ui.diff))
    }

    pub(super) fn reload_projects(&self) {
        if let Some(ui) = self.ui.get() {
            ui.projects.reload();
        }
    }

    pub(super) fn is_pushing(&self, key: &str) -> bool {
        self.pushes.borrow().contains(key)
    }

    /// Records a push from `key`, refusing a second one while the first runs.
    pub(super) fn begin_push(&self, key: &str) -> bool {
        let began = self.pushes.borrow_mut().insert(key.to_owned());
        if !began {
            self.toast("A push from here is already running.");
        }
        began
    }

    pub(super) fn end_push(&self, key: &str) {
        self.pushes.borrow_mut().remove(key);
    }

    pub(super) fn close(&self) {
        self.closed.set(true);
        self.reconnect.notify_one();
    }

    pub(super) fn connected(&self) -> bool {
        self.client.borrow().is_some()
    }

    pub(super) fn shell(&self) -> Option<Rc<ViewerShell>> {
        self.shell.borrow().clone()
    }

    pub(super) fn settings(&self) -> Option<ViewerUserSettings> {
        self.settings.borrow().clone()
    }

    pub(super) fn page(&self) -> Page {
        self.page.get()
    }

    // Connection

    async fn maintain_connection(controller: Weak<Self>) {
        loop {
            let Some(this) = controller.upgrade() else {
                return;
            };
            if this.closed.get() {
                return;
            }
            this.show_connection(Some(format!(
                "Connecting to mimux-server on port {}…",
                this.port
            )));
            let failure = match this.connect().await {
                Ok(client) => this.follow(client).await.err(),
                Err(error) => Some(error),
            };
            this.disconnected();
            let reason = failure.as_deref().unwrap_or("The connection closed.");
            this.show_connection(Some(format!("{reason} Retrying…")));
            let reconnect = this.reconnect.clone();
            drop(this);
            let wait = glib::timeout_future(RECONNECT_DELAY);
            let notified = async move { reconnect.notified().await };
            futures_util::future::select(Box::pin(wait), Box::pin(notified)).await;
        }
    }

    async fn connect(&self) -> Result<ViewerClient, String> {
        let credential = local_server::read_host_credential()
            .map_err(|error| format!("mimux-server's credential is unreadable: {error}."))?;
        let access = ServerAccess::loopback(self.port.get(), &credential)
            .map_err(|error| format!("mimux-server's address is invalid: {error}."))?;
        let connecting = self.runtime.spawn(async move {
            tokio::time::timeout(CONNECT_TIMEOUT, access.connect_git_viewer())
                .await
                .unwrap_or(Err(ViewerClientError::Disconnected))
        });
        match connecting.await {
            Ok(Ok(client)) => Ok(client),
            Ok(Err(error)) => Err(error_text(&error)),
            Err(_) => Err(error_text(&ViewerClientError::Disconnected)),
        }
    }

    /// Follows the server until the connection drops, returning why.
    async fn follow(self: &Rc<Self>, client: ViewerClient) -> Result<(), String> {
        let instance = client.server_instance_id().to_owned();
        if self.instance.borrow().as_deref() != Some(instance.as_str()) {
            self.shell.replace(None);
            self.observed_version.set(None);
            self.focus_version.set(None);
        }
        self.instance.replace(Some(instance));
        self.session.set(self.session.get().wrapping_add(1));
        self.client.replace(Some(client.clone()));
        let (events, mut received) = tokio::sync::mpsc::channel(WATCH_EVENTS_MAX);
        let watching = self.runtime.spawn(watch_viewer(
            client,
            self.watch.subscribe(),
            events,
            self.reconnect.clone(),
        ));
        let _abort_watch = AbortOnDrop(watching.abort_handle());
        self.reload_shell();
        self.load_settings();
        self.show_connection(None);
        self.ui().projects.connected(self);
        while let Some(event) = received.recv().await {
            if self.closed.get() {
                return Ok(());
            }
            match event {
                Ok(change) => self.observe(change),
                Err(error) => return Err(error_text(&error)),
            }
        }
        Err(error_text(&ViewerClientError::Disconnected))
    }

    fn disconnected(&self) {
        self.client.replace(None);
        self.session.set(self.session.get().wrapping_add(1));
        if let Some(ui) = self.ui.get() {
            ui.projects.disconnected();
            ui.diff.disconnected();
        }
    }

    fn show_connection(&self, problem: Option<String>) {
        let banner = &self.ui().banner;
        match problem {
            Some(text) => {
                banner.set_title(&text);
                banner.set_revealed(true);
            }
            None => banner.set_revealed(false),
        }
    }

    /// Drops the connection and connects again at once, as after a request found it broken.
    pub(super) fn reconnect_now(&self) {
        self.reconnect.notify_one();
    }

    fn observe(self: &Rc<Self>, change: ViewerStateChanged) {
        if let Some(update) = change.project_status {
            self.ui().projects.status_update(update);
        }
        if let Some(check) = change.live_check {
            self.ui().diff.live_check(check);
        }
        let newer = self
            .observed_version
            .get()
            .is_none_or(|observed| change.version > observed);
        let shell_older = self
            .shell
            .borrow()
            .as_ref()
            .is_none_or(|shell| change.version > shell.version);
        if newer {
            self.observed_version.set(Some(change.version));
        }
        if shell_older {
            self.reload_shell();
        }
    }

    // Requests

    /// Runs `work` on a clone of the connected client off the GTK thread and hands its result to
    /// `done` on it. Without a connection, or when the connection changed meanwhile, `done` gets
    /// `Disconnected`.
    pub(super) fn request<T, Work, Running>(
        self: &Rc<Self>,
        work: Work,
        done: impl FnOnce(&Rc<Self>, Result<T, ViewerClientError>) + 'static,
    ) where
        T: Send + 'static,
        Work: FnOnce(ViewerClient) -> Running + Send + 'static,
        Running: Future<Output = Result<T, ViewerClientError>> + Send + 'static,
    {
        self.request_for(REQUEST_TIMEOUT, work, done);
    }

    /// As [`Self::request`], bounded by `timeout` instead of the usual one.
    pub(super) fn request_for<T, Work, Running>(
        self: &Rc<Self>,
        timeout: Duration,
        work: Work,
        done: impl FnOnce(&Rc<Self>, Result<T, ViewerClientError>) + 'static,
    ) where
        T: Send + 'static,
        Work: FnOnce(ViewerClient) -> Running + Send + 'static,
        Running: Future<Output = Result<T, ViewerClientError>> + Send + 'static,
    {
        let Some(client) = self.client.borrow().clone() else {
            done(self, Err(ViewerClientError::Disconnected));
            return;
        };
        let session = self.session.get();
        let running = self.runtime.spawn(async move {
            tokio::time::timeout(timeout, work(client))
                .await
                .unwrap_or(Err(ViewerClientError::Disconnected))
        });
        let controller = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = running
                .await
                .unwrap_or(Err(ViewerClientError::Disconnected));
            let Some(controller) = controller.upgrade() else {
                return;
            };
            let result = if controller.session.get() == session {
                result
            } else {
                Err(ViewerClientError::Disconnected)
            };
            if matches!(
                result,
                Err(ViewerClientError::Disconnected | ViewerClientError::StreamClosed)
            ) && controller.session.get() == session
            {
                controller.reconnect_now();
            }
            done(&controller, result);
        });
    }

    /// Runs a request that returns the shell, and applies it.
    pub(super) fn request_shell<Work, Running>(self: &Rc<Self>, work: Work)
    where
        Work: FnOnce(ViewerClient) -> Running + Send + 'static,
        Running: Future<Output = Result<ViewerShell, ViewerClientError>> + Send + 'static,
    {
        self.request(work, |controller, result| match result {
            Ok(shell) => controller.apply_shell(shell),
            Err(error) => controller.error(&error),
        });
    }

    /// Runs a request that changes the shell without returning it, then reloads the shell.
    pub(super) fn request_then_reload<Work, Running>(self: &Rc<Self>, work: Work)
    where
        Work: FnOnce(ViewerClient) -> Running + Send + 'static,
        Running: Future<Output = Result<(), ViewerClientError>> + Send + 'static,
    {
        self.request(work, |controller, result| match result {
            Ok(()) => controller.reload_shell(),
            Err(error) => controller.error(&error),
        });
    }

    pub(super) fn error(&self, error: &ViewerClientError) {
        if matches!(error, ViewerClientError::Disconnected) && !self.connected() {
            return;
        }
        self.toast(&error_text(error));
    }

    pub(super) fn toast(&self, text: &str) {
        let toast = libadwaita::Toast::new(text);
        toast.set_timeout(5);
        self.ui().toasts.add_toast(toast);
    }

    // Shell

    pub(super) fn reload_shell(self: &Rc<Self>) {
        self.request(
            |mut client| async move { client.get_shell().await },
            |controller, result| match result {
                Ok(shell) => controller.apply_shell(shell),
                Err(ViewerClientError::Failed(Failure::Settings(SettingsFailure::Invalid {
                    ..
                }))) => controller.settings_invalid(),
                Err(error) => controller.error(&error),
            },
        );
    }

    /// Says once that gtl's settings file is invalid, and reads the shell again after a pause
    /// until the file is repaired or the connection drops.
    fn settings_invalid(self: &Rc<Self>) {
        if !self.settings_invalid.replace(true) {
            self.toast("gtl's config.toml is invalid, so the git module shows no diffs until the file is repaired.");
        }
        let weak = Rc::downgrade(self);
        let session = self.session.get();
        glib::timeout_add_local_once(SETTINGS_RETRY_DELAY, move || {
            if let Some(controller) = weak.upgrade()
                && controller.session.get() == session
            {
                controller.reload_shell();
            }
        });
    }

    pub(super) fn apply_shell(self: &Rc<Self>, shell: ViewerShell) {
        self.settings_invalid.set(false);
        if self
            .observed_version
            .get()
            .is_some_and(|observed| shell.version < observed)
            || self
                .shell
                .borrow()
                .as_ref()
                .is_some_and(|current| shell.version < current.version)
        {
            return;
        }
        self.observed_version.set(Some(shell.version));
        let focus = shell.focus_request_version;
        let focus_requested = focus.is_some() && focus != self.focus_version.get();
        self.focus_version.set(focus);
        let empty = matches!(shell.active, ViewerActiveState::Empty);
        let shell = Rc::new(shell);
        self.shell.replace(Some(Rc::clone(&shell)));
        if focus_requested && !empty {
            self.show_page(Page::Diff);
        } else if empty && self.page.get() == Page::Diff {
            self.show_page(Page::Projects);
        }
        self.ui().diff.show_shell(self, &shell);
        self.update_watch();
    }

    // Pages

    pub(super) fn show_page(self: &Rc<Self>, page: Page) {
        let ui = self.ui();
        let previous = self.page.replace(page);
        ui.projects_button.set_active(page == Page::Projects);
        ui.stack.set_visible_child_name(match page {
            Page::Projects => "projects",
            Page::Diff => "diff",
        });
        if page == Page::Projects && previous != Page::Projects {
            ui.projects.load(self);
        }
        self.update_watch();
        if page == Page::Diff {
            ui.diff.visible_again(self);
        }
    }

    /// Shows the diff page on `tab`, which the module just opened.
    pub(super) fn open_tab(self: &Rc<Self>, tab: gtl_models::viewer::ViewerTabId) {
        self.show_page(Page::Diff);
        self.request_shell(move |mut client| async move {
            client.activate_tab(ViewerTabRequest { tab_id: tab }).await
        });
    }

    pub(super) fn set_window_visible(self: &Rc<Self>, visible: bool) {
        if self.window_visible.replace(visible) != visible {
            self.update_watch();
        }
    }

    /// Asks the module for the project statuses the dashboard shows and the live checks of the
    /// shown live tab, while the window shows them.
    pub(super) fn update_watch(&self) {
        let Some(ui) = self.ui.get() else {
            return;
        };
        let request = if self.window_visible.get() {
            let projects = if self.page.get() == Page::Projects {
                ui.projects.watched_projects()
            } else {
                ViewerProjectSelection::default()
            };
            let live_tab_id = (self.page.get() == Page::Diff)
                .then(|| {
                    self.shell
                        .borrow()
                        .as_ref()
                        .and_then(|shell| live_tab(shell))
                })
                .flatten();
            WatchViewer {
                live_tab_id,
                projects,
            }
        } else {
            WatchViewer::default()
        };
        self.watch.send_if_modified(|current| {
            let changed = *current != request;
            *current = request;
            changed
        });
    }

    // Settings

    fn load_settings(self: &Rc<Self>) {
        self.request(
            |mut client| async move { client.get_settings().await },
            |controller, result| match result {
                Ok(settings) => {
                    controller.settings.replace(Some(settings));
                    controller.ui().projects.settings_loaded(controller);
                }
                Err(error) => controller.error(&error),
            },
        );
    }

    /// Writes `edit` against the settings last read, then reads them again and calls `done`.
    pub(super) fn edit_settings(
        self: &Rc<Self>,
        mut edit: EditSettingsRequest,
        done: impl FnOnce(&Rc<Self>, Result<ViewerUserSettings, ViewerClientError>) + 'static,
    ) {
        edit.expected_revision = self
            .settings
            .borrow()
            .as_ref()
            .map(|settings| settings.revision);
        self.request(
            move |mut client| async move {
                client.edit_settings(edit).await?;
                client.get_settings().await
            },
            move |controller, result| {
                if let Ok(settings) = &result {
                    controller.settings.replace(Some(settings.clone()));
                }
                done(controller, result);
            },
        );
    }
}

fn live_tab(shell: &ViewerShell) -> Option<gtl_models::viewer::ViewerTabId> {
    let active = match &shell.active {
        ViewerActiveState::Pending { tab_id }
        | ViewerActiveState::Broken { tab_id, .. }
        | ViewerActiveState::Error { tab_id, .. } => *tab_id,
        ViewerActiveState::Ready { view } => view.identity.tab_id,
        ViewerActiveState::Empty => return None,
    };
    shell
        .tabs
        .iter()
        .find(|tab| tab.id == active && tab.live)
        .map(|tab| tab.id)
}

/// Follows the module's version stream, opening it again whenever the window asks to watch
/// something else, and forwards each change, then the error that ended it.
async fn watch_viewer(
    mut client: ViewerClient,
    mut selection: tokio::sync::watch::Receiver<WatchViewer>,
    events: tokio::sync::mpsc::Sender<Result<ViewerStateChanged, ViewerClientError>>,
    reconnect: Arc<tokio::sync::Notify>,
) {
    let request = selection.borrow_and_update().clone();
    let mut stream = match tokio::time::timeout(REQUEST_TIMEOUT, client.watch(request))
        .await
        .unwrap_or(Err(ViewerClientError::Disconnected))
    {
        Ok(stream) => stream,
        Err(error) => {
            drop(events.send(Err(error)).await);
            return;
        }
    };
    loop {
        tokio::select! {
            changed = selection.changed() => {
                if changed.is_err() {
                    return;
                }
                let request = selection.borrow_and_update().clone();
                match tokio::time::timeout(REQUEST_TIMEOUT, client.watch(request))
                    .await
                    .unwrap_or(Err(ViewerClientError::Disconnected))
                {
                    Ok(replacement) => stream = replacement,
                    Err(error) => {
                        drop(events.send(Err(error)).await);
                        return;
                    }
                }
            }
            () = reconnect.notified() => {
                drop(events.send(Err(ViewerClientError::Disconnected)).await);
                return;
            }
            message = stream.message() => {
                let event = match message {
                    Ok(Some(change)) => Ok(change),
                    Ok(None) => Err(ViewerClientError::StreamClosed),
                    Err(error) => Err(error),
                };
                let ended = event.is_err();
                if events.send(event).await.is_err() || ended {
                    return;
                }
            }
        }
    }
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
