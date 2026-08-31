//! Terminal quick-read control and file-viewer shelf.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::RecentFiles;
use mimux_ui_contracts::test_ids;

use super::{
    super::terminal_state::TerminalSessionsContext,
    terminal_floating_control_visibility::{
        TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
    },
};
use crate::{
    entities::files::{FileViewerShelf, file_name},
    shared::ui::{
        disclosure::{Disclosure, use_disclosure_with_initial},
        lucide_icon::LucideIcon,
    },
};

const RECENT_FILES_MENU_ID: &str = "terminal-recent-files-menu";

/// Opens recently detected terminal files in the shared file-viewer shelf.
#[component]
pub fn TerminalQuickRead() -> impl IntoView {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let recent_files = Signal::derive(move || terminal_sessions_ctx.active_recent_files());
    let selected_file = RwSignal::new(None::<String>);
    let restore_terminal_focus = Callback::new(move |()| {
        terminal_sessions_ctx.restore_keyboard_focus();
    });
    Effect::new(move |_| {
        let _ = terminal_sessions_ctx.active_terminal.get();
        selected_file.set(None);
    });

    view! {
        <RecentFilesControl recent_files selected_file />
        <FileViewerShelf viewing=selected_file on_dismissed=restore_terminal_focus />
    }
}

#[component]
fn RecentFilesControl(
    recent_files: Signal<RecentFiles>,
    selected_file: RwSignal<Option<String>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let disclosure = use_disclosure_with_initial(false);
    let floating_control_interaction = TerminalFloatingControlInteraction::new();
    let select_file = Callback::new(move |path: String| {
        disclosure.close();
        terminal_sessions_ctx.blur_active_terminal();
        selected_file.set(Some(path));
    });

    Effect::new(move |_| {
        let _ = terminal_sessions_ctx.active_terminal.get();
        disclosure.close();
    });

    view! {
        <Show when=move || !recent_files.get().is_empty() fallback=|| ()>
            <div node_ref=disclosure.container_ref() class="relative -translate-y-2">
                <TerminalFloatingControlSurface interaction=floating_control_interaction>
                    <button
                        node_ref=disclosure.trigger_ref()
                        type="button"
                        data-testid=test_ids::TERMINAL_RECENT_FILES.value()
                        class="group relative grid h-touch-target w-touch-target place-items-center rounded-xl border border-line bg-surface text-text shadow-popover cursor-pointer motion-safe:transition-transform motion-safe:active:scale-95 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                        aria-label=move || {
                            td_string!(
                                i18n.get_locale(),
                                terminal.open_recent_files,
                                count = recent_files.get().len()
                            )
                        }
                        aria-controls=RECENT_FILES_MENU_ID
                        aria-expanded=move || disclosure.is_open().to_string()
                        on:click=move |_| {
                            floating_control_interaction.pulse_interaction();
                            disclosure.toggle();
                        }
                        on:keydown=move |event| disclosure.close_on_escape(&event)
                    >
                        <LucideIcon icon=icondata::LuFiles size=20 />
                        <span
                            class="pointer-events-none absolute -right-0.5 -top-0.5 grid h-5 min-w-5 select-none place-items-center rounded-full border-2 border-bg bg-accent px-1 text-micro font-bold leading-none text-bg"
                            aria-hidden="true"
                        >
                            {move || recent_files.get().len()}
                        </span>
                    </button>
                </TerminalFloatingControlSurface>
                <Show when=move || disclosure.is_open() fallback=|| ()>
                    <RecentFilesDropdown recent_files disclosure on_select=select_file />
                </Show>
            </div>
        </Show>
    }
}

#[component]
fn RecentFilesDropdown(
    recent_files: Signal<RecentFiles>,
    disclosure: Disclosure,
    on_select: Callback<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <section
            id=RECENT_FILES_MENU_ID
            data-testid=test_ids::TERMINAL_RECENT_FILES_MENU.value()
            class="absolute right-full top-0 z-(--z-popover) mr-2 w-72 max-w-[calc(100vw-5rem)] origin-right overflow-hidden rounded-2xl border border-line bg-bg shadow-dialog motion-safe:animate-entry-scale"
            aria-labelledby="terminal-recent-files-title"
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <div class="border-b border-line bg-surface px-3 py-2">
                <h2 id="terminal-recent-files-title" class="text-sm font-bold tracking-tight">
                    {move || t_string!(i18n, terminal.recent_files)}
                </h2>
            </div>
            <div class="max-h-[min(60dvh,24rem)] overflow-y-auto p-1.5">
                {move || {
                    recent_files
                        .get()
                        .iter()
                        .map(|path| {
                            view! { <RecentFileButton path=path.to_string() on_select /> }
                        })
                        .collect_view()
                }}
            </div>
        </section>
    }
}

#[component]
fn RecentFileButton(path: String, on_select: Callback<String>) -> impl IntoView {
    let i18n = use_i18n();
    let name = file_name(&path);
    let aria_label = td_string!(
        i18n.get_locale(),
        terminal.read_recent_file,
        file_name = name.as_str()
    )
    .to_owned();
    let name = StoredValue::new(name);
    let aria_label = StoredValue::new(aria_label);
    let path = StoredValue::new(path);
    view! {
        <button
            type="button"
            class="flex min-h-touch-target w-full items-center gap-2.5 rounded-xl px-2.5 py-2 text-left text-text cursor-pointer hover:bg-surface focus:outline-none focus-visible:bg-surface2 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
            aria-label=aria_label.get_value()
            title=path.get_value()
            on:click=move |_| on_select.run(path.get_value())
        >
            <span class="grid h-8 w-8 flex-none place-items-center rounded-lg bg-accent/10 text-accent">
                <LucideIcon icon=icondata::LuFileText size=17 />
            </span>
            <span class="min-w-0 flex-1">
                <span class="block truncate text-sm font-semibold">{name.get_value()}</span>
                <span class="mt-0.5 block truncate font-mono text-micro text-faint">
                    {path.get_value()}
                </span>
            </span>
        </button>
    }
}
