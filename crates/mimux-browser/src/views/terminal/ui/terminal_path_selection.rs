//! Holding a path selects it once the session's machine confirms it, and the selection's actions
//! offer to open it while the selection stays within it.

use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::{HostSession, terminal::TerminalPathToken};

use super::{
    super::{
        api::resolve_terminal_path::resolve_terminal_path,
        terminal_model::{
            terminal_path::ResolvedTerminalPath,
            terminal_selection::{TerminalBufferCell, TerminalSelectionRange},
        },
        terminal_state::TerminalSessionsContext,
    },
    terminal_path_viewer::TerminalPathViewer,
    terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::shared::error::log_error;

#[derive(Clone, Debug, Eq, PartialEq)]
struct HeldTerminalPath {
    session: HostSession,
    path: ResolvedTerminalPath,
    /// The token as the row showed it when held, which output may replace afterwards.
    token: TerminalPathToken,
    buffer_row: u32,
    cells: TerminalSelectionRange,
}

#[derive(Clone)]
pub(in crate::views::terminal) struct TerminalPathSelection {
    held: RwSignal<Option<HeldTerminalPath>>,
    /// Retires resolutions a later hold or the selection's end replaced.
    resolution_generation: StoredValue<u64>,
    /// A path confirmed while the hold's finger was still down selects once it lifts.
    select_on_release: StoredValue<bool>,
    selection: TerminalSelectionInteraction,
    sessions: TerminalSessionsContext,
    viewer: TerminalPathViewer,
    client: MimuxClient,
}

impl TerminalPathSelection {
    pub(in crate::views::terminal) fn provide() {
        let path_selection = Self {
            held: RwSignal::new(None),
            resolution_generation: StoredValue::new(0),
            select_on_release: StoredValue::new(false),
            selection: expect_context::<TerminalSelectionInteraction>(),
            sessions: expect_context::<TerminalSessionsContext>(),
            viewer: expect_context::<TerminalPathViewer>(),
            client: expect_context::<MimuxClient>(),
        };
        let ended = path_selection.clone();
        Effect::new(move |_| {
            if !ended.selection.is_selecting() {
                ended.forget();
            }
        });
        provide_context(path_selection);
    }

    /// Asks the session's machine about the token under a hold that began a selection.
    pub(in crate::views::terminal) fn resolve_held(&self, cell: TerminalBufferCell) {
        self.forget();
        let generation = self.resolution_generation.get_value();
        let Some(session) = self.sessions.active_terminal.get_untracked() else {
            return;
        };
        let Some(row) = self
            .sessions
            .map_active_capabilities_untracked(|capabilities| (capabilities.screen_row)(cell.row))
            .flatten()
        else {
            return;
        };
        let Ok(column) = u16::try_from(cell.column) else {
            return;
        };
        let Some(token) = row.cells.path_token_at(column) else {
            return;
        };
        let path_selection = self.clone();
        spawn_local(async move {
            let resolved =
                resolve_terminal_path(&path_selection.client, &session, row, column).await;
            if path_selection.resolution_generation.try_get_value() != Some(generation) {
                return;
            }
            match resolved {
                Ok(Some(path)) => path_selection.hold(session, path, token, cell.row),
                Ok(None) => {}
                Err(error) => log_error("resolving a held terminal path failed", error),
            }
        });
    }

    /// Selects a path confirmed while the hold's finger was down, once that drag finished.
    pub(in crate::views::terminal) fn hold_released(&self) {
        if self.select_on_release.try_get_value() == Some(true) {
            self.select_on_release.set_value(false);
            self.select_held();
        }
    }

    /// Whether the selection lies within a confirmed path, which Open then opens.
    pub(in crate::views::terminal) fn is_openable(&self) -> bool {
        self.sessions.selection_layout_changed.track();
        self.held.with(|held| {
            held.as_ref().is_some_and(|held| {
                self.selection
                    .selection_range_untracked()
                    .is_some_and(|range| held.cells.contains(range))
                    && self.shows_token(held.buffer_row, &held.token)
            })
        })
    }

    pub(in crate::views::terminal) fn open(&self) {
        let Some(held) = self.held.get_untracked() else {
            return;
        };
        if !self.shows_token(held.buffer_row, &held.token) {
            self.forget();
            return;
        }
        self.selection.cancel_selection();
        self.viewer.open(held.session, held.path);
    }

    fn hold(
        &self,
        session: HostSession,
        path: ResolvedTerminalPath,
        token: TerminalPathToken,
        buffer_row: u32,
    ) {
        let Some(cells) = path.cells(buffer_row) else {
            return;
        };
        if !self.selection.is_selecting_untracked()
            || self.sessions.active_terminal.get_untracked().as_ref() != Some(&session)
            || !self.shows_token(buffer_row, &token)
        {
            return;
        }
        self.held.set(Some(HeldTerminalPath {
            session,
            path,
            token,
            buffer_row,
            cells,
        }));
        if self.selection.is_dragging_untracked() {
            self.select_on_release.set_value(true);
        } else {
            self.select_held();
        }
    }

    /// Widens a selection still inside the path, such as the hold's first cell, to the path.
    fn select_held(&self) {
        let Some(held) = self.held.get_untracked() else {
            return;
        };
        let cells = held.cells;
        if self.shows_token(held.buffer_row, &held.token)
            && self
                .selection
                .selection_range_untracked()
                .is_some_and(|range| cells.contains(range))
        {
            self.selection.select_range(cells);
        }
    }

    /// Whether the row still shows `token` where it was held.
    fn shows_token(&self, buffer_row: u32, token: &TerminalPathToken) -> bool {
        self.sessions
            .map_active_capabilities_untracked(|capabilities| (capabilities.screen_row)(buffer_row))
            .flatten()
            .and_then(|row| row.cells.path_token_at(token.columns().start))
            .is_some_and(|shown| shown == *token)
    }

    fn forget(&self) {
        self.resolution_generation
            .try_update_value(|generation| *generation = generation.wrapping_add(1));
        self.select_on_release.try_set_value(false);
        self.held.try_set(None);
    }
}
