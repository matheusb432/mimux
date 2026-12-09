//! The tabs' terminals: starting them, their settings and layout, reattaching them, retiring
//! them, and the bells, clipboard requests, shown terminals, and ends their workers report to the
//! window, and the links Ctrl+clicked in them.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use mimux_application::ghostty::ports::NativeTabCloseReason;
use mimux_models::{HostSession, terminal::LinkClick};
use mimux_terminal_engine::{EngineOptions, SurfaceLayout, TerminalDefaults};
use mimux_wire::terminal::{AttachedTerminal, SessionCompanion, TerminalRejection};
use tokio::sync::{mpsc, watch};

use super::{
    ShellEvent, WindowEffect, WindowShell, local_shell::LocalShellProgram,
    settings_program::SettingsProgram, tabs::NativeTabId,
};
use crate::{
    link_opener::LinkOpener,
    server_link::ServerReach,
    tab_terminal::{
        AttachmentState, ClipboardRequest, TabTerminal, TabTerminalEnd, TabTerminalEvent,
        TabTerminalEvents, TabTerminalOptions, TerminalSettings, TerminalStreamConnector,
    },
};

/// Where a new tab beside the shown one starts its shell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NewTabFolder {
    /// The folder of the pane the shown tab shows.
    Inherited,
    Home,
}

/// Bells, clipboard requests, shown terminals, and finished terminals waiting for the window; a
/// full queue drops bells and clipboard requests only. Each tab has at most one bell waiting, so a
/// flood of bells leaves room for the others.
const NOTICE_CAPACITY: usize = 64;

pub(super) fn notice_channel() -> (mpsc::Sender<TerminalNotice>, TerminalNotices) {
    let (notices, receiver) = mpsc::channel(NOTICE_CAPACITY);
    (notices, TerminalNotices(receiver))
}

/// Something a tab terminal's workers report to the window.
#[derive(Debug)]
pub enum TerminalNotice {
    Bell(NativeTabId, PendingBell),
    Clipboard(NativeTabId, ClipboardRequest),
    /// The tab's attachment shows another terminal: its session's own, or its scratch.
    Attached(NativeTabId, AttachedTerminal),
    /// Both workers stopped.
    Finished(NativeTabId, TabTerminalEnd),
}

pub struct TerminalNotices(mpsc::Receiver<TerminalNotice>);

impl TerminalNotices {
    pub async fn next(&mut self) -> Option<TerminalNotice> {
        self.0.recv().await
    }

    /// Waits for a notice, then moves it and those already waiting into `batch`, up to `limit` in
    /// all; returns how many it moved, which is 0 only once the shell and every terminal are gone.
    pub async fn next_batch(&mut self, batch: &mut Vec<TerminalNotice>, limit: usize) -> usize {
        self.0.recv_many(batch, limit).await
    }
}

/// A tab's bell on its way to the window, which lets the tab ring again once the window handled
/// or dropped it. A bell only marks its tab, so the ones that ring meanwhile add nothing.
#[derive(Debug)]
pub struct PendingBell(Arc<AtomicBool>);

impl Drop for PendingBell {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Lets one bell of a tab wait for the window at a time.
#[derive(Debug, Default)]
struct BellGate(Arc<AtomicBool>);

impl BellGate {
    /// The bell to send, or none while the previous one still waits.
    fn ring(&self) -> Option<PendingBell> {
        (!self.0.swap(true, Ordering::AcqRel)).then(|| PendingBell(Arc::clone(&self.0)))
    }
}

/// Why a tab's terminal stopped while its tab stays open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TabStop {
    /// The session exited or its client detached.
    SessionEnded,
    /// The session is not running.
    SessionMissing,
    /// The server could not attach the session.
    AttachFailed,
    /// The terminal failed; the message explains how.
    TerminalFailed(String),
    /// The Settings tab's picker could not run or failed; the message explains how.
    SettingsFailed(String),
    /// A local shell tab's terminal could not start or failed; the message explains how.
    LocalShellFailed(String),
}

impl TabStop {
    /// Why a session tab's terminal stopped; `None` for a terminal the window closed itself.
    #[must_use]
    pub fn from_end(end: &TabTerminalEnd) -> Option<Self> {
        Some(match end {
            TabTerminalEnd::Closed => return None,
            // Only the window's own tabs run a program.
            TabTerminalEnd::SessionEnded | TabTerminalEnd::ProgramFailed(_) => Self::SessionEnded,
            TabTerminalEnd::Rejected(TerminalRejection::SessionNotFound { .. }) => {
                Self::SessionMissing
            }
            TabTerminalEnd::Rejected(_) => Self::AttachFailed,
            TabTerminalEnd::TerminalFailed(error) => Self::TerminalFailed(error.to_string()),
        })
    }
}

pub(super) struct TabRuntime {
    /// Absent when the terminal could not start.
    pub(super) terminal: Option<TabTerminal>,
    pub(super) stop: Option<TabStop>,
}

/// Starts tab terminals; the composition root supplies the runtime and server.
pub struct TerminalLauncher {
    pub runtime: tokio::runtime::Handle,
    /// Opens session tabs' streams; absent until the server first answers, which the desktop
    /// reports with [`ShellCommand::ServerConnected`](super::ShellCommand::ServerConnected).
    pub connector: Option<TerminalStreamConnector>,
    pub engine: EngineOptions,
    pub defaults: TerminalDefaults,
    /// What the Settings tab runs; a window without one, such as the quake, has none.
    pub settings: Option<SettingsProgram>,
    /// What a local shell tab runs; a window without them has none.
    pub local_shell: Option<LocalShellProgram>,
}

impl WindowShell {
    pub(super) fn start_terminal(&mut self, id: NativeTabId) {
        let Some(tab) = self.tabs.session(id) else {
            return;
        };
        let options = TabTerminalOptions {
            target: tab.session().clone(),
            engine: self.launcher.engine,
            defaults: self.launcher.defaults.clone(),
            visibility: self.visibility(id),
        };
        let Some(connector) = self.launcher.connector.clone() else {
            tracing::warn!(session = %tab.session(), "the tab terminal has no server to attach to");
            let stop = TabStop::TerminalFailed("the Mimux server has not answered yet".to_owned());
            self.adopt_terminal(id, Err(stop));
            return;
        };
        let started =
            TabTerminal::start(&self.launcher.runtime, connector, options).map_err(|error| {
                tracing::warn!(%error, session = %tab.session(), "the tab terminal did not start");
                self.send(ShellEvent::Closed {
                    key: tab.key().to_owned(),
                    session: tab.session().clone(),
                    reason: NativeTabCloseReason::Detached,
                });
                TabStop::TerminalFailed(error.to_string())
            });
        self.adopt_terminal(id, started);
    }

    /// Keeps tab `id`'s terminal, which takes the window's settings and forwards its notices; a
    /// terminal that did not start leaves the tab stopped with the reason.
    pub(super) fn adopt_terminal(
        &mut self,
        id: NativeTabId,
        started: Result<(TabTerminal, TabTerminalEvents), TabStop>,
    ) {
        let runtime = match started {
            Ok((terminal, events)) => {
                terminal.set_settings(self.terminal_settings());
                let links = self
                    .tabs
                    .session(id)
                    .zip(self.launcher.connector.as_ref())
                    .map(|(tab, connector)| TabLinks {
                        opener: LinkOpener::new(connector.client().clone()),
                        session: tab.session().clone(),
                    });
                self.launcher.runtime.spawn(forward_notices(
                    id,
                    terminal.finished(),
                    TerminalReports {
                        events,
                        attached: terminal.attached_terminal(),
                        links,
                    },
                    self.notices.clone(),
                ));
                TabRuntime {
                    terminal: Some(terminal),
                    stop: None,
                }
            }
            Err(stop) => TabRuntime {
                terminal: None,
                stop: Some(stop),
            },
        };
        self.terminals.insert(id, runtime);
    }

    /// Applies a configuration's terminal settings to every running terminal and to those started
    /// later, as when it reloads.
    pub fn set_terminal_settings(&mut self, settings: TerminalSettings) {
        self.launcher.defaults = settings.defaults;
        self.input_settings = settings.input;
        let settings = self.terminal_settings();
        for terminal in self
            .terminals
            .values()
            .filter_map(|runtime| runtime.terminal.as_ref())
        {
            terminal.set_settings(settings.clone());
        }
    }

    /// Has new tabs start in the folder of the pane the shown tab shows, or in the home folder, as
    /// Ghostty's `tab-inherit-working-directory` does.
    pub const fn set_tab_inherit_working_directory(&mut self, inherit: bool) {
        self.new_tab_folder = if inherit {
            NewTabFolder::Inherited
        } else {
            NewTabFolder::Home
        };
    }

    fn terminal_settings(&self) -> TerminalSettings {
        TerminalSettings {
            defaults: self.launcher.defaults.clone(),
            input: self.input_settings,
        }
    }

    /// Closes the tab's terminal and keeps its surface listed until both workers stop.
    pub(super) fn retire(&mut self, id: NativeTabId) {
        self.uploads.tab_closed(id);
        self.bells.remove(&id);
        self.companions_shown.remove(&id);
        if let Some(runtime) = self.terminals.remove(&id)
            && let Some(terminal) = runtime.terminal
        {
            terminal.close();
            if !matches!(*terminal.attachment().borrow(), AttachmentState::Ended(_)) {
                self.retiring.insert(id);
            }
        }
    }

    /// Reattaches tab `id`'s disconnected terminal without waiting for its backoff, and for a tab
    /// on another host has the server try the hosts now, as the phone's Check again does, rather
    /// than when its own backoff comes round.
    pub fn retry(&self, id: NativeTabId) {
        if self
            .tabs
            .session(id)
            .is_some_and(|tab| tab.session().host().is_some())
        {
            self.send(ShellEvent::TryRemoteHosts);
        }
        if let Some(terminal) = self.terminal(id) {
            terminal.retry_now();
        }
    }

    /// Follows the window's connection to its server. Once the server answers again, every tab
    /// terminal reattaches at once instead of waiting out its own backoff.
    pub fn set_server_reach(&mut self, reach: ServerReach) {
        let regained = reach == ServerReach::Reached && self.server_reach != reach;
        self.server_reach = reach;
        if regained {
            self.retry_terminals();
        }
    }

    /// Reattaches every disconnected session tab terminal without waiting for its backoff.
    pub fn retry_terminals(&self) {
        for terminal in self
            .terminals
            .iter()
            .filter(|(id, _)| self.tabs.session(**id).is_some())
            .filter_map(|(_, runtime)| runtime.terminal.as_ref())
        {
            terminal.retry_now();
        }
    }

    /// Opens session tabs' streams through `connector` from now on, once the server first
    /// answered.
    pub(super) fn server_connected(&mut self, connector: TerminalStreamConnector) {
        self.launcher.connector = Some(connector);
    }

    /// Lays out the shown tab's terminal for its resized surface; later tabs start with it.
    pub fn resize(&mut self, id: NativeTabId, layout: SurfaceLayout) {
        self.launcher.engine.layout = layout;
        if let Some(terminal) = self.terminal(id) {
            terminal.set_layout(layout);
        }
    }

    pub fn terminal_notice(&mut self, notice: TerminalNotice) {
        match notice {
            TerminalNotice::Bell(id, _pending) => {
                if self.terminals.contains_key(&id) && self.shown() != Some(id) {
                    self.bells.insert(id);
                }
            }
            TerminalNotice::Clipboard(id, request) => {
                if !self.closing && self.terminals.contains_key(&id) {
                    self.effects.push(WindowEffect::Clipboard(id, request));
                }
            }
            TerminalNotice::Attached(id, attached) => {
                if !self.terminals.contains_key(&id) {
                    return;
                }
                match attached.companion() {
                    Some(companion) => self.companions_shown.insert(id, companion),
                    None => self.companions_shown.remove(&id),
                };
            }
            TerminalNotice::Finished(id, end) => {
                self.companions_shown.remove(&id);
                if self.retiring.remove(&id) {
                    return;
                }
                if self.tabs.settings() == Some(id) {
                    self.settings_finished(id, &end);
                    return;
                }
                if self.tabs.is_local_shell(id) {
                    self.local_shell_finished(id, &end);
                    return;
                }
                let Some(stop) = TabStop::from_end(&end) else {
                    return;
                };
                let Some(runtime) = self.terminals.get_mut(&id) else {
                    return;
                };
                runtime.stop = Some(stop);
                if let Some(tab) = self.tabs.session(id) {
                    self.send(ShellEvent::Closed {
                        key: tab.key().to_owned(),
                        session: tab.session().clone(),
                        reason: NativeTabCloseReason::Detached,
                    });
                }
                self.after_selection();
            }
        }
    }

    #[must_use]
    pub fn terminal(&self, id: NativeTabId) -> Option<&TabTerminal> {
        if self.closing {
            return None;
        }
        self.terminals.get(&id)?.terminal.as_ref()
    }

    #[must_use]
    pub fn stop(&self, id: NativeTabId) -> Option<&TabStop> {
        self.terminals.get(&id)?.stop.as_ref()
    }

    /// The companion of its session that tab `id`'s attachment shows, if any.
    #[must_use]
    pub fn shown_companion(&self, id: NativeTabId) -> Option<SessionCompanion> {
        self.companions_shown.get(&id).copied()
    }

    /// The shown tab and the session whose terminal it shows, its own or one of its companions,
    /// while the tab has a terminal.
    #[must_use]
    pub fn shown_terminal_session(&self) -> Option<(NativeTabId, HostSession)> {
        let id = self.tabs.shown_in_row()?;
        self.terminals.get(&id)?;
        let session = self.tabs.session(id)?.session();
        let shown = match self.shown_companion(id) {
            Some(companion) => session.companion(companion)?,
            None => session.clone(),
        };
        Some((id, shown))
    }
}

/// What a tab terminal reports to the window while it runs.
struct TerminalReports {
    events: TabTerminalEvents,
    attached: watch::Receiver<AttachedTerminal>,
    /// Opens the tab's Ctrl+clicked links; a tab without a session has none.
    links: Option<TabLinks>,
}

struct TabLinks {
    opener: LinkOpener,
    session: HostSession,
}

impl TabLinks {
    /// Opens `click`, made while the tab showed `shown`, beside the tab's other reports.
    fn open(&self, shown: AttachedTerminal, click: LinkClick) {
        let opener = self.opener.clone();
        let session = self.session.clone();
        tokio::spawn(async move { opener.open(&session, shown, click).await });
    }
}

/// Forwards a tab terminal's bells, clipboard requests, and shown terminal, and opens its
/// Ctrl+clicked links, then forwards its end once both workers stopped.
async fn forward_notices(
    id: NativeTabId,
    finished: impl Future<Output = TabTerminalEnd>,
    reports: TerminalReports,
    notices: mpsc::Sender<TerminalNotice>,
) {
    let TerminalReports {
        mut events,
        mut attached,
        links,
    } = reports;
    tokio::pin!(finished);
    let bells = BellGate::default();
    let mut events_open = true;
    let mut attached_open = true;
    loop {
        let event = tokio::select! {
            end = &mut finished => {
                let _ = notices.send(TerminalNotice::Finished(id, end)).await;
                return;
            }
            changed = attached.changed(), if attached_open => {
                if changed.is_err() {
                    attached_open = false;
                    continue;
                }
                let shown = *attached.borrow_and_update();
                // Unlike a bell, the window must learn the latest terminal shown.
                let _ = notices.send(TerminalNotice::Attached(id, shown)).await;
                continue;
            }
            event = events.next(), if events_open => event,
        };
        match event {
            Some(TabTerminalEvent::Bell) => {
                if let Some(pending) = bells.ring() {
                    let _ = notices.try_send(TerminalNotice::Bell(id, pending));
                }
            }
            Some(TabTerminalEvent::Clipboard(request)) => {
                let _ = notices.try_send(TerminalNotice::Clipboard(id, request));
            }
            Some(TabTerminalEvent::OpenLink(click)) => {
                if let Some(links) = &links {
                    links.open(*attached.borrow(), click);
                }
            }
            None => events_open = false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_rings_again_only_once_the_window_handled_or_dropped_its_waiting_bell() {
        let bells = BellGate::default();
        let dropped = bells.ring().unwrap();
        assert!(bells.ring().is_none());
        drop(dropped);
        let (notices, mut queue) = mpsc::channel(1);
        notices
            .try_send(TerminalNotice::Bell(
                NativeTabId::for_tests(1),
                bells.ring().unwrap(),
            ))
            .unwrap();
        assert!(bells.ring().is_none());
        let notice = queue.try_recv().unwrap();
        assert!(bells.ring().is_none());
        drop(notice);
        assert!(bells.ring().is_some());
    }
}
