use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{Project, UploadDirectoryPath, terminal::shell_escaped_path};

use super::super::{
    profile_terminal_tabs::ProfileTerminalTabsContext, terminal_state::TerminalSessionsContext,
};
use crate::{
    shared::{clipboard, toast::toast_context::ToastContext},
    views::{
        files::{
            ui::copy_path::report_path_copy,
            upload_file::{
                UploadDestination, UploadFileAction, UploadFileControl, UploadTestIds,
                constraints::use_upload_file_constraints,
            },
        },
        projects::api::query::use_list_projects,
    },
};

#[derive(Clone, Copy)]
pub(super) struct QuickUploadContext(pub(super) UploadFileControl);

pub(in crate::views::terminal) fn provide_quick_upload() {
    provide_context(QuickUploadContext(UploadFileControl::new(
        mimux_ui_contracts::test_ids::TERMINAL_COMMAND_PALETTE.value(),
    )));
}

#[component]
pub(in crate::views::terminal) fn TerminalQuickUpload() -> impl IntoView {
    let control = expect_context::<QuickUploadContext>().0;
    let projects = use_list_projects();
    let tabs = expect_context::<ProfileTerminalTabsContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let constraints = use_upload_file_constraints();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    let directory = Signal::derive(move || {
        let active = sessions.active_terminal.get()?;
        let project_id = tabs.project_id_for_session(&active)?;
        let projects = projects.get()?.ok()?;
        let project = projects
            .into_iter()
            .find(|project| project.id() == &project_id);
        // Another host's Mimux resolves its own copy of the project and refuses a paused one.
        if let Some(host) = gateway.machine().relative_host(active.host()) {
            let project_name = project.map_or_else(
                || project_id.to_string(),
                |project| project.display_name().to_string(),
            );
            return Some(UploadDestination::RemoteProject {
                host,
                project_id,
                project_name,
            });
        }
        let project = project.filter(Project::is_active)?;
        let path = UploadDirectoryPath::try_new(project.upload_directory().resolve(project.path()))
            .ok()?;
        Some(UploadDestination::Project { project_id, path })
    });
    let toasts = expect_context::<ToastContext>();
    let i18n = use_i18n();
    let on_copy = Callback::new(move |path: String| {
        let copy = clipboard::copy_text(&path);
        spawn_local(async move {
            report_path_copy(copy.await, toasts, i18n.get_locale_untracked());
        });
    });
    let on_paste = Callback::new(move |path: String| {
        let path = shell_escaped_path(&path);
        let pasted = sessions
            .try_with_active_capabilities_untracked(|capabilities| (capabilities.paste)(&path));
        if !pasted {
            toasts.warning(t_string!(i18n, terminal_clipboard.not_ready_for_paste));
        }
        sessions.restore_keyboard_focus();
    });
    view! {
        <UploadFileAction
            directory
            constraints
            control
            test_ids=UploadTestIds::QUICK
            on_copy
            on_paste
        />
    }
}
