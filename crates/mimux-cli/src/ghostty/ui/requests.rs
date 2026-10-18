//! Runs remote picker effects without borrowing the input and rendering state across awaits.

use std::{future::Future, pin::Pin};

use anyhow::Context as _;
use mimux_application::ghostty::save_desktop_draft::{self, SaveDesktopDraft, SaveScope};
use mimux_client::{MimuxClient, request};
use mimux_infra::ghostty::controller::{Controller, DesktopRequestError};
use mimux_models::{ProfileId, TerminalTabTitleMode, ghostty::ShaderStack};
use mimux_wire::pb;

use super::{
    Connected, Focus, Notice, Picker, Section, cycle, profile_projects::ProfileProjectsEditor,
};
use crate::{
    error::Error,
    ghostty::desktop::{self, Action, State},
};

type RequestCompletion = Box<dyn FnOnce(&mut Picker) -> anyhow::Result<bool>>;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum RequestKind {
    Refresh,
    LoadProjects,
    Mutation,
}

pub(super) struct PendingRequest {
    pub(super) kind: RequestKind,
    pub(super) future: Pin<Box<dyn Future<Output = RequestCompletion>>>,
}

impl Picker {
    /// Reads may be superseded, but a mutation must finish before another request starts.
    fn ready_for_request(&mut self) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|request| request.kind != RequestKind::Refresh)
        {
            self.notice = Some(Notice::Hint(
                "Wait for the current request to finish.".to_owned(),
            ));
            return false;
        }
        self.pending = None;
        true
    }

    fn queue_request<T: 'static>(
        &mut self,
        kind: RequestKind,
        future: impl Future<Output = T> + 'static,
        apply: impl FnOnce(&mut Self, T) -> anyhow::Result<()> + 'static,
    ) {
        self.pending = Some(PendingRequest {
            kind,
            future: Box::pin(async move {
                let result = future.await;
                Box::new(move |picker: &mut Picker| apply(picker, result).map(|()| true))
                    as RequestCompletion
            }),
        });
    }

    fn server(&self) -> impl Future<Output = Result<MimuxClient, Error>> + use<> {
        let client = self.server.clone();
        let port = self.port;
        async move {
            match client {
                Some(client) => Ok(client),
                None => crate::rpc::connect(port).await,
            }
        }
    }

    fn finish_send(&mut self, result: Result<State, DesktopRequestError>) -> anyhow::Result<bool> {
        match result {
            Ok(state) => {
                self.update(state);
                self.notice = None;
                Ok(true)
            }
            Err(DesktopRequestError::NotRunning) => {
                self.disconnect();
                Ok(false)
            }
            Err(DesktopRequestError::Failed(error)) => Err(error),
        }
    }

    pub(super) fn select_shader(&mut self) -> anyhow::Result<()> {
        if !self.ready_for_request() {
            return Ok(());
        }
        let (Some(editor), Some(desktop)) = (&self.shader_editor, &self.desktop) else {
            return Ok(());
        };
        let mut selected = editor.clone();
        if !selected.select_highlighted(&self.choices.shaders) {
            self.notice = Some(Notice::Hint(format!(
                "A stack holds at most {} shaders.",
                ShaderStack::LENGTH_MAX
            )));
            return Ok(());
        }
        let stack = selected.selection.stack(&self.choices.shaders)?;
        let previous_selection = editor.selection.clone();
        let previous_shaders = desktop.draft.shaders.clone();
        let mut appearance = desktop.draft.clone();
        appearance.shaders = Some(stack.clone());
        let port = self.port;
        if let Some(editor) = &mut self.shader_editor {
            editor.selection = selected.selection.clone();
        }
        if let Some(desktop) = &mut self.desktop {
            desktop.draft.shaders = Some(stack.clone());
        }
        self.schedule_preview();
        self.queue_request(
            RequestKind::Mutation,
            async move {
                save_desktop_draft::execute(
                    SaveDesktopDraft {
                        appearance,
                        owner: std::process::id(),
                        scope: SaveScope::Shaders,
                    },
                    &Controller::new(port.get()),
                )
                .await
            },
            move |picker, result| {
                if result.is_err()
                    && let Some(editor) = &mut picker.shader_editor
                    && editor.selection == selected.selection
                {
                    editor.selection = previous_selection;
                }
                if result.is_err()
                    && let Some(desktop) = &mut picker.desktop
                    && desktop.draft.shaders.as_ref() == Some(&stack)
                {
                    desktop.draft.shaders = previous_shaders;
                }
                picker.schedule_preview();
                picker.update(result?);
                picker.notice = Some(Notice::Success("Shader selection applied.".to_owned()));
                Ok(())
            },
        );
        Ok(())
    }

    pub(super) fn open_profile_projects(&mut self) -> anyhow::Result<()> {
        if !self.ready_for_request() {
            return Ok(());
        }
        let Some(profile_id) = self
            .desktop
            .as_ref()
            .and_then(|desktop| desktop.state.catalog.profiles.get(self.selected_row()))
            .map(|profile| ProfileId::try_new(profile.id))
            .transpose()?
        else {
            return Ok(());
        };
        self.projects_generation = self.projects_generation.wrapping_add(1);
        let generation = self.projects_generation;
        let client = self.server();
        self.queue_request(
            RequestKind::LoadProjects,
            async move {
                let client = client.await?;
                let editor = ProfileProjectsEditor::load(&client, profile_id).await?;
                Ok::<_, anyhow::Error>((client, editor))
            },
            move |picker, result| {
                if picker.projects_generation != generation
                    || picker.section != Section::Profiles
                    || picker
                        .desktop
                        .as_ref()
                        .and_then(|desktop| {
                            desktop.state.catalog.profiles.get(picker.selected_row())
                        })
                        .is_none_or(|entry| entry.id != *profile_id.as_ref())
                {
                    return Ok(());
                }
                let (client, editor) = result?;
                picker.server = Some(client);
                picker.projects_editor = Some(editor);
                picker.focus = Focus::Content;
                Ok(())
            },
        );
        Ok(())
    }

    /// Saves and closes the editor, then refreshes the desktop's sessions from the new membership.
    pub(super) fn save_profile_projects(&mut self) {
        if !self.ready_for_request() {
            return;
        }
        let Some(mut editor) = self.projects_editor.clone() else {
            return;
        };
        if !editor.dirty() {
            self.notice = Some(Notice::Hint("No project changes to save.".to_owned()));
            return;
        }
        let name = editor.profile().name().to_string();
        let generation = self.projects_generation;
        let client = self.server();
        let port = self.port;
        self.queue_request(
            RequestKind::Mutation,
            async move {
                let client = client.await?;
                let saved = editor.save(&client).await;
                if saved.is_err() {
                    // Preserve the save error even when reconciliation also fails.
                    let _ = editor.reload(&client).await;
                }
                let refreshed = match saved {
                    Ok(_) => desktop::send(port.get(), Action::Refresh)
                        .await
                        .map_err(anyhow::Error::from)
                        .with_context(|| {
                            format!(
                                "Saved {name}'s projects, but the desktop kept its old sessions"
                            )
                        }),
                    Err(error) => Err(error.context(format!("Saving {name}'s projects failed"))),
                };
                Ok::<_, anyhow::Error>((client, editor, refreshed, name))
            },
            move |picker, result| {
                let (client, editor, refreshed, name) = result?;
                picker.server = Some(client);
                picker.finish_projects(generation, editor);
                picker.update(refreshed?);
                picker.notice = Some(Notice::Success(format!("Saved {name}'s projects.")));
                Ok(())
            },
        );
    }

    fn finish_projects(&mut self, generation: u64, editor: ProfileProjectsEditor) {
        if self.projects_generation != generation {
            return;
        }
        if !editor.dirty() {
            self.projects_editor = None;
        } else if let Some(current) = &mut self.projects_editor {
            current.reconcile(editor);
        }
    }

    /// Switches the desktop's profile and returns to its sessions.
    pub(super) fn select_profile(&mut self, row: usize) {
        if !self.ready_for_request() {
            return;
        }
        let Some(profile) = self
            .desktop
            .as_ref()
            .and_then(|desktop| desktop.state.catalog.profiles.get(row))
            .map(|profile| profile.id)
        else {
            return;
        };
        self.send(Action::Profile { profile });
        self.section = Section::Sessions;
        self.set_query(String::new());
    }

    /// Opens the highlighted search result, which the desktop creates when it is not running.
    pub(super) fn open_selected_session(&mut self) {
        if !self.ready_for_request() {
            return;
        }
        let Some(entry) = self.selected_session().cloned() else {
            self.notice = Some(Notice::Hint(if self.query.is_empty() {
                "No project sessions are available.".to_owned()
            } else {
                format!("No session matches “{}”.", self.query)
            }));
            return;
        };
        let Some(desktop) = &self.desktop else {
            return;
        };
        if entry.host_offer
            && let Some(offline) = super::offline_host(&desktop.state, &entry)
        {
            self.notice = Some(Notice::Failure(format!(
                "{} is unreachable: {}",
                offline.host, offline.reason
            )));
            return;
        }
        let profile_id = desktop.state.profile;
        let client = self.server();
        let port = self.port;
        self.queue_request(
            RequestKind::Mutation,
            async move {
                let client = if entry.in_profile {
                    None
                } else {
                    let client = client.await?;
                    client
                        .profiles()
                        .add_profile_projects(request(pb::AddProfileProjectsRequest {
                            profile_id,
                            project_ids: vec![entry.project],
                        }))
                        .await
                        .map_err(|status| crate::rpc::error(&status))?;
                    Some(client)
                };
                let state = desktop::send(
                    port.get(),
                    Action::Open {
                        session: entry.session,
                        host: entry.host,
                    },
                )
                .await;
                Ok::<_, anyhow::Error>((client, state))
            },
            |picker, result| {
                let (client, state) = result?;
                if let Some(client) = client {
                    picker.server = Some(client);
                }
                picker.finish_send(state).map(drop)
            },
        );
        self.set_query(String::new());
    }

    pub(super) fn close_selected_session(&mut self) {
        let Some((entry, has_tab)) = self.selected_session().map(|entry| {
            (
                entry.clone(),
                self.desktop
                    .as_ref()
                    .is_some_and(|desktop| super::has_tab(&desktop.state, entry)),
            )
        }) else {
            return;
        };
        if !has_tab {
            self.notice = Some(Notice::Hint(format!("{} has no open tab.", entry.session)));
            return;
        }
        self.send(Action::Close {
            session: entry.session,
            host: entry.host,
        });
    }

    pub(super) fn confirm_kill(&mut self) {
        if !self.ready_for_request() {
            return;
        }
        let Some(entry) = self.kill_pending.take() else {
            return;
        };
        let port = self.port;
        let session = super::session_label(&entry);
        let action = Action::Kill {
            session: entry.session,
            host: entry.host,
        };
        self.queue_request(
            RequestKind::Mutation,
            desktop::send(port.get(), action),
            move |picker, result| {
                if picker.finish_send(result)? {
                    picker.notice = Some(Notice::Success(format!("Killed {session}.")));
                }
                Ok(())
            },
        );
    }

    pub(super) fn save(&mut self) {
        if !self.ready_for_request() {
            return;
        }
        let Some(desktop) = &self.desktop else {
            return;
        };
        let revision = self.appearance_revision;
        let command = SaveDesktopDraft {
            appearance: desktop.draft.clone(),
            owner: std::process::id(),
            scope: SaveScope::Appearance,
        };
        let port = self.port;
        self.queue_request(
            RequestKind::Mutation,
            async move { save_desktop_draft::execute(command, &Controller::new(port.get())).await },
            move |picker, result| {
                picker.update(result?);
                if picker.shader_editor.is_none()
                    && picker.appearance_revision == revision
                    && let Some(desktop) = &mut picker.desktop
                {
                    desktop.preview_due = None;
                }
                picker.notice = Some(Notice::Success("Saved appearance.".to_owned()));
                Ok(())
            },
        );
    }

    pub(super) fn revert(&mut self) {
        if !self.ready_for_request() {
            return;
        }
        if self.desktop.is_none() {
            return;
        }
        let revision = self.appearance_revision;
        let port = self.port;
        self.queue_request(
            RequestKind::Mutation,
            desktop::send(
                port.get(),
                Action::Revert {
                    owner: std::process::id(),
                },
            ),
            move |picker, result| picker.finish_revert(revision, result),
        );
    }

    fn finish_revert(
        &mut self,
        revision: u64,
        result: Result<State, DesktopRequestError>,
    ) -> anyhow::Result<()> {
        self.finish_send(result)?;
        if self.appearance_revision == revision
            && let Some(desktop) = &mut self.desktop
        {
            desktop.draft = desktop.state.appearance.clone();
            desktop.preview_due = None;
        }
        Ok(())
    }

    /// Sends a desktop action, switching to the disconnected screen when the desktop is gone.
    pub(super) fn send(&mut self, action: Action) {
        if !self.ready_for_request() {
            return;
        }
        self.queue_request(
            RequestKind::Mutation,
            desktop::send(self.port.get(), action),
            |picker, result| picker.finish_send(result).map(drop),
        );
    }

    pub(super) fn refresh(&mut self) {
        if self.pending.is_some() {
            self.refresh_pending = true;
            return;
        }
        self.refresh_pending = false;
        let port = self.port;
        self.pending = Some(PendingRequest {
            kind: RequestKind::Refresh,
            future: Box::pin(async move {
                let result = desktop::state(port).await;
                Box::new(move |picker: &mut Picker| Ok(picker.finish_refresh(result)))
                    as RequestCompletion
            }),
        });
    }

    fn finish_refresh(&mut self, result: Result<State, DesktopRequestError>) -> bool {
        match result {
            Ok(state) => self.update(state),
            Err(DesktopRequestError::NotRunning) => self.disconnect(),
            Err(DesktopRequestError::Failed(error)) => {
                let notice = Some(Notice::Failure(format!("Desktop unavailable: {error:#}")));
                let changed = self.notice != notice;
                self.notice = notice;
                changed
            }
        }
    }

    pub(super) async fn release_preview(&self) {
        if self.desktop.as_ref().is_some_and(Connected::owns_preview) {
            let _ = desktop::send(
                self.port.get(),
                Action::Revert {
                    owner: std::process::id(),
                },
            )
            .await;
        }
    }

    pub(super) fn cycle_tab_title(&mut self, forward: bool) {
        if !self.ready_for_request() {
            return;
        }
        let Some(desktop) = &self.desktop else {
            return;
        };
        let Some(mode) = cycle(
            &TerminalTabTitleMode::ALL,
            Some(&desktop.state.tab_title_mode),
            forward,
        ) else {
            return;
        };
        let client = self.server();
        self.queue_request(
            RequestKind::Mutation,
            async move {
                let client = client.await?;
                client
                    .system_settings()
                    .set_terminal_tab_title_mode(request(pb::SetTerminalTabTitleModeRequest {
                        terminal_tab_title_mode: i32::from(pb::TerminalTabTitleMode::from(mode)),
                    }))
                    .await
                    .map_err(|status| crate::rpc::error(&status))?;
                Ok::<_, anyhow::Error>(client)
            },
            move |picker, result| {
                picker.server = Some(result?);
                // The desktop follows the server's stream; show this confirmed choice meanwhile.
                if let Some(desktop) = &mut picker.desktop {
                    desktop.state.tab_title_mode = mode;
                }
                Ok(())
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::ghostty::ui::{Section, tests::picker};

    #[test]
    fn delayed_revert_preserves_edits_made_while_it_was_pending() -> anyhow::Result<()> {
        let mut picker = picker();
        picker.section = Section::Appearance;
        picker.select_row(1);
        picker.adjust(true);
        let revision = picker.appearance_revision;
        let before = picker.desktop.as_ref().unwrap().draft.clone();
        let saved = picker.desktop.as_ref().unwrap().state.clone();

        // Returning to the same value is still a later editing decision.
        picker.adjust(true);
        picker.adjust(false);
        picker.finish_revert(revision, Ok(saved))?;

        let desktop = picker.desktop.as_ref().unwrap();
        assert_eq!(desktop.draft, before);
        assert!(desktop.preview_due.is_some());
        Ok(())
    }

    #[test]
    fn completed_revert_restores_saved_values_without_newer_edits() -> anyhow::Result<()> {
        let mut picker = picker();
        picker.section = Section::Appearance;
        picker.select_row(1);
        picker.adjust(true);
        let revision = picker.appearance_revision;
        let saved = picker.desktop.as_ref().unwrap().state.clone();

        picker.finish_revert(revision, Ok(saved.clone()))?;

        let desktop = picker.desktop.as_ref().unwrap();
        assert_eq!(desktop.draft, saved.appearance);
        assert_eq!(desktop.preview_due, None);
        Ok(())
    }
}
