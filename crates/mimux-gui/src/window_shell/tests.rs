use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use mimux_models::{
    ProjectAppearance, ProjectIcon, ProjectName,
    agents::{AgentHarness, AgentStatuses, AgentTaskId, AgentTime},
    connections::ConfiguredServerPort,
    project::terminal_tab_title::ProjectTerminalTabTitle,
    task_session::{AgentChoice, TaskSessionDefaults, TaskSessionEffort, TaskSessionOptions},
    task_tracker::{TrackedTask, TrackedTaskBody, TrackedTaskListing, TrackedTaskTitle},
    terminal_catalog::TerminalCatalogSession,
};
use mimux_wire::terminal::TerminalRejection;
use tokio::sync::oneshot;

use super::{
    palette::{AppearanceOffer, PaletteCommand, PaletteEffect, PaletteSection, SettingsOffer},
    settings_program::{ProgramSearch, SettingsProgram},
    task_picker::{
        TaskPickerCommand, TaskPickerCommandLine, TaskPickerDispatchOutcome, TaskPickerFetched,
        TaskPickerTab, TaskPickerTarget,
    },
    *,
};
use crate::test_fixtures::{
    HeadlessWindow, agent_status, local, project_id, session_name, session_tab,
};

mod agent_tour;
mod catalog_editor;
mod host_shelf;
mod local_shell;
mod palette;
mod settings_tab;
mod side_panels;
mod tab_lifecycle;
mod tab_row;
mod task_picker;
mod uploads;

const WAIT_MAX: Duration = Duration::from_secs(10);
/// A picker that stays open until its terminal hangs up.
const PICKER_STAYS: &str = "exec sleep 600";

/// A visible headless window whose Settings tab finds the invented `mimux` in `directory`.
struct Window {
    shell: WindowShell,
    events: mpsc::UnboundedReceiver<ShellEvent>,
    notices: TerminalNotices,
    directory: tempfile::TempDir,
    runtime: tokio::runtime::Runtime,
}

/// `mimux` records its arguments, `MIMUX_CONFIG`, and `TERM` in `call` and appends its process
/// id to `pids`, replacing each file whole so one that exists is complete, then runs `script`;
/// `None` installs no `mimux`.
fn window(script: Option<&str>, sessions: WindowCapabilities) -> Window {
    let directory = tempfile::tempdir().unwrap();
    if let Some(script) = script {
        install_mimux(directory.path(), script);
    }
    let settings = sessions.settings_tab.then(|| {
        SettingsProgram::new(
            ConfiguredServerPort::try_new(7681).unwrap(),
            directory.path().join("config.toml"),
            ProgramSearch::new(Some(&directory.path().join("mimux-gui")), None),
        )
    });
    let HeadlessWindow {
        shell,
        events,
        notices,
        runtime,
    } = HeadlessWindow::with_settings(sessions, settings);
    Window {
        shell,
        events,
        notices,
        directory,
        runtime,
    }
}

fn install_mimux(directory: &Path, script: &str) {
    let path = directory.join("mimux");
    fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
             directory=\"$(dirname \"$0\")\"\n\
             printf '%s\\n' \"$@\" \"$MIMUX_CONFIG\" \"$TERM\" >\"$directory/call.partial\"\n\
             mv \"$directory/call.partial\" \"$directory/call\"\n\
             {{ cat \"$directory/pids\" 2>/dev/null; echo $$; }} >\"$directory/pids.partial\"\n\
             mv \"$directory/pids.partial\" \"$directory/pids\"\n\
             {script}\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Window {
    /// Answers `request` as the desktop's renderer port asks it.
    fn render<T>(&mut self, request: impl FnOnce(Reply<T>) -> RenderRequest) -> T {
        let (reply, answer) = oneshot::channel();
        self.shell.handle(ShellCommand::Render(request(reply)));
        answer.blocking_recv().unwrap().unwrap()
    }

    /// The keys of the tabs the desktop sees.
    fn desktop_keys(&mut self) -> Vec<String> {
        self.render(RenderRequest::Tabs)
            .into_iter()
            .map(|tab| tab.key)
            .collect()
    }

    /// Applies a desktop batch closing `close`, creating `create`, and ordering `order`.
    fn update(&mut self, close: &[NativeTabId], create: &[&str], order: &[&str]) {
        let update = NativeTabUpdate {
            close: close.iter().map(|id| id.get()).collect(),
            create: create.iter().map(|name| session_tab(name, None)).collect(),
            order: order.iter().map(|name| format!("1:{name}")).collect(),
        };
        self.render(|reply| RenderRequest::UpdateTabs(update, reply));
    }

    /// The tab row's labels, the selected one marked `*` and stopped ones `!`.
    fn row(&self) -> Vec<String> {
        self.shell
            .tab_row()
            .into_iter()
            .map(|entry| {
                format!(
                    "{}{}{}",
                    if entry.selected { "*" } else { "" },
                    entry.label.primary,
                    if entry.stopped { "!" } else { "" }
                )
            })
            .collect()
    }

    fn session(&self, name: &str) -> NativeTabId {
        self.shell
            .tabs()
            .sessions()
            .iter()
            .find(|tab| tab.session().name().as_ref() == name)
            .unwrap()
            .id()
    }

    fn settings(&self) -> NativeTabId {
        self.shell.tabs().settings().unwrap()
    }

    /// Applies terminal notices until a terminal finished.
    fn until_finished(&mut self) {
        loop {
            let notices = &mut self.notices;
            let notice = self
                .runtime
                .block_on(async { tokio::time::timeout(WAIT_MAX, notices.next()).await })
                .unwrap()
                .unwrap();
            let finished = matches!(notice, TerminalNotice::Finished(..));
            self.shell.terminal_notice(notice);
            if finished {
                return;
            }
        }
    }

    /// Waits for `mimux` to write `name` and returns its lines.
    fn recorded(&self, name: &str) -> Vec<String> {
        let path = self.directory.path().join(name);
        let deadline = Instant::now() + WAIT_MAX;
        while !path.exists() {
            assert!(Instant::now() < deadline, "mimux never wrote {name}");
            std::thread::sleep(Duration::from_millis(10));
        }
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn closes_reported(&mut self) -> usize {
        std::iter::from_fn(|| self.events.try_recv().ok())
            .filter(|event| matches!(event, ShellEvent::Closed { .. }))
            .count()
    }
}

/// A window whose startup picker gave way to session tabs `names`, the first one shown.
fn window_with_tabs(names: &[&str]) -> Window {
    let mut window = window(None, WindowCapabilities::MAIN);
    window.update(&[], names, names);
    let picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(picker.get(), reply));
    let first = window.session(names[0]);
    window.shell.select(first);
    window
}

#[test]
fn bounded_text_keeps_whole_characters_up_to_its_limit() {
    assert_eq!(truncated_to_chars("añbç".to_owned(), 3), "añb");
    assert_eq!(truncated_to_chars("añb".to_owned(), 3), "añb");
    assert_eq!(truncated_to_chars("añb".to_owned(), 0), "");
}
