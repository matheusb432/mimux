use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::{RecentFiles, terminal_controls::TerminalControlOpacityBehavior};
use mimux_ui_contracts::test_ids;

use super::{
    super::terminal_state::TerminalSessionsContext,
    terminal_floating_control_visibility::{
        TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
    },
};
use crate::{
    shared::ui::{
        dialog::{DialogModal, DialogRoot},
        file_system_browser::{
            FileSystemEntryRow, FileSystemEntryRowPresentation, FileSystemRowKind, file_name,
        },
        lucide_icon::LucideIcon,
    },
    views::files::{read_file::FileLocation, ui::file_viewer::FileViewerShelf},
};

#[derive(Clone, Copy)]
struct QuickReadContext {
    recent_files: Memo<RecentFiles>,
    open: RwSignal<bool>,
    selected_file: RwSignal<Option<FileLocation>>,
}
pub(in crate::views::terminal) fn provide_terminal_quick_read() {
    let sessions = expect_context::<TerminalSessionsContext>();
    let context = QuickReadContext {
        recent_files: Memo::new(move |_| sessions.active_recent_files()),
        open: RwSignal::new(false),
        selected_file: RwSignal::new(None),
    };
    Effect::new(move |_| {
        sessions.active_terminal.track();
        context.open.set(false);
        context.selected_file.set(None);
    });
    Effect::new(move |_| {
        if context.recent_files.with(RecentFiles::is_empty) {
            context.open.set(false);
            context.selected_file.set(None);
        }
    });
    provide_context(context);
}
#[component]
pub fn TerminalQuickRead(
    #[prop(into)] opacity_behavior: Signal<TerminalControlOpacityBehavior>,
) -> impl IntoView {
    let i18n = use_i18n();
    let context = expect_context::<QuickReadContext>();
    let interaction = TerminalFloatingControlInteraction::new();
    view! {
        <Show when=move || !context.recent_files.with(RecentFiles::is_empty)>
            <TerminalFloatingControlSurface interaction opacity_behavior>
                <button
                    type="button"
                    class="terminal-recent-files-trigger"
                    data-testid=test_ids::TERMINAL_RECENT_FILES.value()
                    aria-label=move || {
                        td_string!(
                            i18n.get_locale(),terminal.open_recent_files,count=context.recent_files.with(RecentFiles::len)
                        )
                    }
                    aria-expanded=move || context.open.get().to_string()
                    on:click=move |_| {
                        interaction.pulse_interaction();
                        context.open.set(true);
                    }
                >
                    <LucideIcon icon=icondata::LuFiles size=20 />
                    <span class="terminal-recent-files-count" aria-hidden="true">
                        {move || context.recent_files.with(RecentFiles::len)}
                    </span>
                </button>
            </TerminalFloatingControlSurface>
        </Show>
    }
}
#[component]
pub(in crate::views::terminal) fn TerminalQuickReadSurface() -> impl IntoView {
    let i18n = use_i18n();
    let context = expect_context::<QuickReadContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let select_file = Callback::new(move |path: String| {
        context.open.set(false);
        sessions.blur_active_terminal();
        context.selected_file.set(Some(FileLocation::local(path)));
    });
    view! {
        <DialogRoot open=context.open trigger_test_id=test_ids::TERMINAL_RECENT_FILES.value()>
            <DialogModal
                title=t_string!(i18n,terminal.recent_files)
                description=""
                close_label=t_string!(i18n,common.close)
            >
                <div data-testid=test_ids::TERMINAL_RECENT_FILES_MENU
                    .value()>
                    {move || {
                        context
                            .recent_files
                            .get()
                            .iter()
                            .map(|path| {
                                view! {
                                    <RecentFileButton path=path.to_string() on_select=select_file />
                                }
                            })
                            .collect_view()
                    }}
                </div>
            </DialogModal>
        </DialogRoot>
        <FileViewerShelf
            viewing=context.selected_file
            on_dismissed=Callback::new(move |()| sessions.restore_keyboard_focus())
        />
    }
}
#[component]
fn RecentFileButton(path: String, on_select: Callback<String>) -> impl IntoView {
    let i18n = use_i18n();
    let name = file_name(&path);
    let label = td_string!(
        i18n.get_locale(),
        terminal.read_recent_file,
        file_name = name.as_str()
    );
    let path = StoredValue::new(path);
    view! {
        <FileSystemEntryRow
            label=name
            detail=path.get_value()
            kind=FileSystemRowKind::File
            presentation=FileSystemEntryRowPresentation::CompactMenu
            aria_label=label
            on_click=Callback::new(move |()| on_select.run(path.get_value()))
        />
    }
}
