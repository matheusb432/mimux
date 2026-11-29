//! Paths opened from the terminal, read on the session's machine: files in the shared read-only
//! viewer, and folders as a tree whose files open in that viewer over it.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{list_files_error_message, use_i18n};
use mimux_models::{HostSession, terminal::TerminalPathKind};

use super::super::{
    api::list_terminal_folder::list_terminal_folder,
    terminal_model::terminal_path::{ResolvedTerminalPath, TerminalFolderEntry},
    terminal_state::TerminalSessionsContext,
};
use crate::{
    shared::{
        device_time::device_time,
        grpc::report_request_error,
        ui::{
            bottom_shelf::BottomShelf,
            file_size::format_file_size,
            file_system_browser::file_name,
            lucide_icon::LucideIcon,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::files::{read_file::FileLocation, ui::file_viewer::FileViewerShelf},
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct OpenedTerminalFolder {
    session: HostSession,
    /// An absolute path on the session's machine.
    path: String,
}

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalPathViewer {
    file: RwSignal<Option<FileLocation>>,
    folder: RwSignal<Option<OpenedTerminalFolder>>,
    sessions: TerminalSessionsContext,
}

impl TerminalPathViewer {
    /// Closes whatever is open once another session becomes active.
    pub(in crate::views::terminal) fn provide() {
        let sessions = expect_context::<TerminalSessionsContext>();
        let viewer = Self {
            file: RwSignal::new(None),
            folder: RwSignal::new(None),
            sessions,
        };
        Effect::new(move |_| {
            sessions.active_terminal.track();
            viewer.file.set(None);
            viewer.folder.set(None);
        });
        provide_context(viewer);
    }

    pub(in crate::views::terminal) fn open(self, session: HostSession, path: ResolvedTerminalPath) {
        self.sessions.blur_active_terminal();
        match path.kind {
            TerminalPathKind::File => self.file.set(Some(FileLocation {
                host: session.host().cloned(),
                path: path.path,
            })),
            TerminalPathKind::Directory => self.folder.set(Some(OpenedTerminalFolder {
                session,
                path: path.path,
            })),
        }
    }
}

#[component]
pub(in crate::views::terminal) fn TerminalPathSurface() -> impl IntoView {
    let viewer = expect_context::<TerminalPathViewer>();
    let open_file = Callback::new(move |location: FileLocation| viewer.file.set(Some(location)));
    view! {
        <TerminalFolderShelf viewer open_file />
        <FileViewerShelf
            viewing=viewer.file
            on_dismissed=Callback::new(move |()| {
                if viewer.folder.with_untracked(Option::is_none) {
                    viewer.sessions.restore_keyboard_focus();
                }
            })
        />
    }
}

#[component]
fn TerminalFolderShelf(
    viewer: TerminalPathViewer,
    open_file: Callback<FileLocation>,
) -> impl IntoView {
    let i18n = use_i18n();
    let open = Signal::derive(move || viewer.folder.with(Option::is_some));
    let title = Signal::derive(move || {
        viewer.folder.with(|folder| {
            folder
                .as_ref()
                .map_or_default(|folder| file_name(&folder.path))
        })
    });
    let close_label =
        Signal::derive(move || format!("{}: {}", t_string!(i18n, common.close), title.get()));
    let dismiss = Callback::new(move |()| {
        viewer.folder.set(None);
        viewer.sessions.restore_keyboard_focus();
    });
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    view! {
        <BottomShelf open title close_label on_dismiss=dismiss>
            {move || {
                viewer
                    .folder
                    .get()
                    .map(|OpenedTerminalFolder { session, path }| {
                        let location = gateway
                            .machine()
                            .relative_host(session.host())
                            .map_or_else(|| path.clone(), |host| format!("{host}:{path}"));
                        view! {
                            <div class="terminal-folder-tree">
                                <p class="terminal-folder-location">{location}</p>
                                <ul role="tree" aria-label=title>
                                    <TerminalFolderLevel session path depth=0 open_file />
                                </ul>
                            </div>
                        }
                    })
            }}
        </BottomShelf>
    }
}

/// One folder's entries, listed once the folder is shown; subfolders list theirs when expanded.
#[component]
fn TerminalFolderLevel(
    session: HostSession,
    path: String,
    depth: u16,
    open_file: Callback<FileLocation>,
) -> AnyView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let request = StoredValue::new((session.clone(), path.clone()));
    let listing = LocalResource::new(move || {
        let client = client.clone();
        let (session, path) = request.get_value();
        async move { list_terminal_folder(&client, &session, &path).await }
    });
    let note = move |message: String, variant: StatusStateVariant| {
        view! {
            <li class="terminal-folder-note" style=indent(depth)>
                <StatusState message variant />
            </li>
        }
        .into_any()
    };
    (move || match listing.get() {
        None => note(
            t_string!(i18n, files.loading).to_owned(),
            StatusStateVariant::Loading,
        ),
        Some(Err(error)) => note(
            report_request_error(
                "listing a terminal folder failed",
                i18n.get_locale(),
                &error,
                |locale, error| list_files_error_message(locale, error, device_time(locale)),
            ),
            StatusStateVariant::Error,
        ),
        Some(Ok(listing)) if listing.entries.is_empty() => note(
            t_string!(i18n, files.empty_listing).to_owned(),
            StatusStateVariant::Neutral,
        ),
        Some(Ok(listing)) => {
            let truncated = listing.truncated.then(|| {
                note(
                    t_string!(i18n, terminal_paths.folder_truncated).to_owned(),
                    StatusStateVariant::Neutral,
                )
            });
            let (session, parent) = request.get_value();
            view! {
                {listing
                    .entries
                    .into_iter()
                    .map(|entry| {
                        view! {
                            <TerminalFolderRow
                                session=session.clone()
                                parent=parent.clone()
                                entry
                                depth
                                open_file
                            />
                        }
                    })
                    .collect_view()}
                {truncated}
            }
            .into_any()
        }
    })
    .into_any()
}

#[component]
fn TerminalFolderRow(
    session: HostSession,
    parent: String,
    entry: TerminalFolderEntry,
    depth: u16,
    open_file: Callback<FileLocation>,
) -> impl IntoView {
    let path = format!("{}/{}", parent.trim_end_matches('/'), entry.name);
    let name = entry.name;
    match entry.kind {
        TerminalPathKind::Directory => {
            let expanded = RwSignal::new(false);
            view! {
                <li role="treeitem" aria-expanded=move || expanded.get().to_string()>
                    <button
                        type="button"
                        class="terminal-folder-row"
                        style=indent(depth)
                        on:click=move |_| expanded.update(bool::toggle)
                    >
                        <span class="terminal-folder-twisty" aria-hidden="true">
                            {move || {
                                let icon = if expanded.get() {
                                    icondata::LuChevronDown
                                } else {
                                    icondata::LuChevronRight
                                };
                                view! { <LucideIcon icon size=14 /> }
                            }}
                        </span>
                        <span class="terminal-folder-icon" data-kind="directory" aria-hidden="true">
                            <LucideIcon icon=icondata::LuFolder size=16 />
                        </span>
                        <span class="terminal-folder-name">{name}</span>
                    </button>
                    <Show when=move || expanded.get()>
                        <ul role="group">
                            <TerminalFolderLevel
                                session=session.clone()
                                path=path.clone()
                                depth=depth.saturating_add(1)
                                open_file
                            />
                        </ul>
                    </Show>
                </li>
            }
            .into_any()
        }
        TerminalPathKind::File => {
            let location = FileLocation {
                host: session.host().cloned(),
                path,
            };
            let size = entry.size_bytes.map(format_file_size);
            view! {
                <li role="treeitem">
                    <button
                        type="button"
                        class="terminal-folder-row"
                        style=indent(depth)
                        on:click=move |_| open_file.run(location.clone())
                    >
                        <span class="terminal-folder-twisty" aria-hidden="true"></span>
                        <span class="terminal-folder-icon" aria-hidden="true">
                            <LucideIcon icon=icondata::LuFile size=16 />
                        </span>
                        <span class="terminal-folder-name">{name}</span>
                        <span class="terminal-folder-size">{size}</span>
                    </button>
                </li>
            }
            .into_any()
        }
    }
}

fn indent(depth: u16) -> String {
    format!("--terminal-folder-depth:{depth}")
}
