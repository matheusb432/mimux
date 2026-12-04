#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the quake task and a window shell that keeps its own sessions against a real server, as
//! the quake window's tab row and list do; see [`Fixture`] for the profiles, projects, and
//! sessions.

use std::path::{Path, PathBuf};

use mimux_gui::{
    quake::{
        list::{Machine, QuakeContext, QuakeList, QuakeListCommand, QuakeRow, QuakeSection},
        sessions::QUAKE_SESSIONS_MAX,
    },
    summon_context::{SummonContext, SummonTab},
    tab_terminal::AttachmentState,
    window_shell::{
        ScratchFolder, WindowShell,
        host_wake::HostWakeOffer,
        palette::{PaletteCommand, PalettePage},
        row::TabLabel,
    },
};
use mimux_models::{HostSession, RemoteHost, RemoteHostListing, SessionName, agents::SessionMark};
use mimux_wire::pb;
use support::{
    LOCAL_NETWORKS_FILE,
    desktop::{
        Controller, Fixture, keys, pane_folders, panes_listing, refusable_listing, selected, shows,
        tab, type_into,
    },
    lines, local, project, remote_host,
};

use crate::support;

mod inbox;
mod local_shell;
mod paths;
mod remote_hosts;
mod sessions;
mod startup_projects;
mod tabs;

/// The shown tab the quake offers the Ask window.
fn summoned_tab(shell: &WindowShell) -> Option<SummonTab> {
    SummonContext::from_shell(shell, true).tab
}

/// The quake's sessions in order, by their tab keys.
fn quake_keys(shell: &WindowShell) -> Vec<String> {
    keys(shell)
}

/// Opens or closes the list as `toggle_command_palette` does.
fn toggle_list(shell: &mut WindowShell, list: &mut QuakeList) {
    list_command(shell, list, QuakeListCommand::Toggle);
}

/// Runs a list command as the quake window does, applying its effect to the shell.
fn list_command(shell: &mut WindowShell, list: &mut QuakeList, command: QuakeListCommand) {
    if let Some(effect) = list.command(command, &QuakeContext::from_shell(shell)) {
        effect.apply(shell);
    }
}

/// Whether the tab of `session` shows that its terminal stopped.
fn stopped(shell: &WindowShell, session: &str) -> bool {
    shell
        .tab_row()
        .iter()
        .any(|entry| entry.label.primary == session && entry.stopped)
}

/// Opens the list for keys, selects the row titled `title`, and runs it.
fn activate_row(shell: &mut WindowShell, list: &mut QuakeList, title: &str) {
    list_command(shell, list, QuakeListCommand::Toggle);
    let index = list
        .view(&QuakeContext::from_shell(shell))
        .unwrap()
        .rows
        .iter()
        .position(|row| row.title == title)
        .unwrap();
    list_command(shell, list, QuakeListCommand::Select(index));
    list_command(shell, list, QuakeListCommand::Activate);
}

/// The folder the stub multiplexer started `session` in, if it started it.
fn started_in(fixture: &Fixture, session: &str) -> Option<String> {
    fixture
        .started_sessions()
        .into_iter()
        .find(|(started, _)| started == session)
        .map(|(_, folder)| folder.display().to_string())
}

async fn work_saved(fixture: &mut Fixture) -> Vec<String> {
    let profile = fixture.work;
    fixture.saved_tabs(profile).await
}
