use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        lucide_icon::LucideIcon,
        radial_menu::{
            RadialMenu, RadialMenuAction, RadialMenuGraph, RadialMenuItem, RadialMenuItems,
            RadialMenuLabels, RadialMenuWheel, use_radial_menu::use_radial_menu,
        },
        tab_rail::{
            TabRail, TabRailAction, TabRailActionTone, TabRailDismissButton, TabRailItem,
            TabRailItemTrigger, TabRailLabel,
        },
    },
    tab_rail_multi_option::TabRailMultiOption,
};

fn preview_action(selected_action: RwSignal<String>, label: &'static str) -> RadialMenuAction {
    RadialMenuAction::new(
        || true,
        move || {
            selected_action.set(label.to_owned());
            true
        },
    )
}

#[variant]
fn orbit() -> AnyView {
    let selected_action = RwSignal::new("No action selected".to_owned());
    let root_items = match RadialMenuItems::try_new(
        [
            ("new-session", "Sessions", icondata::LuSquarePlus),
            ("paste", "Paste", icondata::LuClipboardPaste),
            ("settings", "Settings", icondata::LuSettings2),
            ("select-text", "Select text", icondata::LuTextSelect),
            ("clear-screen", "Clear screen", icondata::LuEraser),
        ]
        .into_iter()
        .map(|(key, label, icon)| {
            RadialMenuItem::action(key, label, icon, preview_action(selected_action, label))
        })
        .chain(std::iter::once(RadialMenuItem::menu(
            "tools",
            "Tools",
            icondata::LuWrench,
            "tools",
        )))
        .collect(),
    ) {
        Ok(items) => items,
        Err(error) => {
            return view! {
                <ComponentPreview>
                    <span class="text-sm text-danger">{error.to_string()}</span>
                </ComponentPreview>
            }
            .into_any();
        }
    };
    let tools_items = match RadialMenuItems::try_new(vec![RadialMenuItem::action(
        "find",
        "Find",
        icondata::LuSearch,
        preview_action(selected_action, "Find"),
    )]) {
        Ok(items) => items,
        Err(error) => {
            return view! {
                <ComponentPreview>
                    <span class="text-sm text-danger">{error.to_string()}</span>
                </ComponentPreview>
            }
            .into_any();
        }
    };
    let graph = match RadialMenuGraph::try_new(
        "root",
        vec![
            RadialMenuWheel::new("root", "Actions", icondata::LuCommand, root_items),
            RadialMenuWheel::new("tools", "Tools", icondata::LuWrench, tools_items),
        ],
    ) {
        Ok(graph) => graph,
        Err(error) => {
            return view! {
                <ComponentPreview>
                    <span class="text-sm text-danger">{error.to_string()}</span>
                </ComponentPreview>
            }
            .into_any();
        }
    };
    let graph = StoredValue::new(graph);
    let state = use_radial_menu(Signal::derive(move || Some(graph.get_value())));

    view! {
        <ComponentPreview>
            <div class="flex w-full flex-col items-center gap-2">
                <div class="relative h-80 w-full">
                    <div class="absolute bottom-0 right-0">
                        <RadialMenu
                            state
                            actions_id="radial-menu-preview-actions"
                            labels=RadialMenuLabels {
                                actions: "Preview actions".to_owned(),
                                open: "Open actions".to_owned(),
                                close: "Close actions".to_owned(),
                                back: "Back".to_owned(),
                                trigger: "Actions".to_owned(),
                            }
                        />
                    </div>
                </div>
                <span class="text-xs text-dim" aria-live="polite">
                    {move || selected_action.get()}
                </span>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

fn session_option_labels(session_names: &[String]) -> Vec<String> {
    let session_count = session_names.len();
    session_names
        .iter()
        .enumerate()
        .map(|(index, name)| format!("{name} - session {} of {session_count}", index + 1))
        .collect()
}

fn active_session_name(session_names: &[String], selected_index: usize) -> String {
    session_names
        .get(selected_index)
        .cloned()
        .unwrap_or_else(|| "mux".to_owned())
}

#[variant]
fn grouped_session_tabs() -> AnyView {
    let session_names = RwSignal::new(vec![
        "mux".to_owned(),
        "mux-1".to_owned(),
        "mux-2".to_owned(),
    ]);
    let selected_session_index = RwSignal::new(0_usize);
    let status = RwSignal::new("Switch sessions within the project tab.".to_owned());
    let session_options =
        Signal::derive(move || session_names.with(|names| session_option_labels(names)));
    let selected_session_label = Signal::derive(move || {
        session_names.with(|names| active_session_name(names, selected_session_index.get()))
    });
    let new_session_action = preview_action(status, "Sessions");
    let root_items = match RadialMenuItems::try_new(vec![
        RadialMenuItem::action(
            "new-session",
            "Sessions",
            icondata::LuSquarePlus,
            new_session_action,
        ),
        RadialMenuItem::action(
            "paste",
            "Paste",
            icondata::LuClipboardPaste,
            preview_action(status, "Paste"),
        ),
        RadialMenuItem::action(
            "settings",
            "Settings",
            icondata::LuSettings2,
            preview_action(status, "Settings"),
        ),
    ]) {
        Ok(items) => items,
        Err(error) => {
            return view! {
                <ComponentPreview>
                    <span class="text-sm text-danger">{error.to_string()}</span>
                </ComponentPreview>
            }
            .into_any();
        }
    };
    let graph = match RadialMenuGraph::try_new(
        "root",
        vec![RadialMenuWheel::new(
            "root",
            "Actions",
            icondata::LuCommand,
            root_items,
        )],
    ) {
        Ok(graph) => graph,
        Err(error) => {
            return view! {
                <ComponentPreview>
                    <span class="text-sm text-danger">{error.to_string()}</span>
                </ComponentPreview>
            }
            .into_any();
        }
    };
    let graph = StoredValue::new(graph);
    let radial_menu_state = use_radial_menu(Signal::derive(move || Some(graph.get_value())));
    view! {
        <ComponentPreview>
            <div data-component-preview-fill class="relative h-112 overflow-hidden bg-bg2">
                <TabRail
                    aria_label="MUX-0152 project tabs"
                    start_el=move || {
                        view! {
                            <TabRailAction
                                tone=TabRailActionTone::Accent
                                aria_label="Return to sessions"
                                on_click=Callback::new(move |()| {})
                            >
                                <LucideIcon icon=icondata::LuArrowLeft size=18 />
                            </TabRailAction>
                        }
                    }
                >
                    <TabRailItem
                        active=Signal::derive(|| true)
                        available=Signal::derive(|| true)
                        data_name="mux"
                    >
                        {move || {
                            if session_names.with(|names| names.len() > 1) {
                                view! {
                                    <TabRailMultiOption
                                        options=session_options
                                        selected_index=selected_session_index.into()
                                        selected_label=selected_session_label
                                        aria_label=Signal::derive(|| {
                                            "Choose a mux session".to_owned()
                                        })
                                        on_select=Callback::new(move |index| {
                                            if let Some(name) = session_names
                                                .with_untracked(|names| names.get(index).cloned())
                                            {
                                                selected_session_index.set(index);
                                                status.set(format!("Viewing {name}."));
                                            }
                                        })
                                    >
                                        <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                                    </TabRailMultiOption>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <TabRailItemTrigger
                                        active=Signal::derive(|| true)
                                        available=Signal::derive(|| true)
                                        aria_label=Signal::derive(|| "Open mux project".to_owned())
                                        on_click=Callback::new(move |()| {})
                                    >
                                        <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                                        <TabRailLabel>"mux"</TabRailLabel>
                                    </TabRailItemTrigger>
                                }
                                    .into_any()
                            }
                        }}
                        <TabRailDismissButton
                            aria_label="Close mux tab"
                            on_click=Callback::new(move |()| {
                                status
                                    .set(
                                        "Closed in Mimux; project tmux sessions remain running."
                                            .to_owned(),
                                    );
                            })
                        >
                            <LucideIcon icon=icondata::LuX size=15 />
                        </TabRailDismissButton>
                    </TabRailItem>
                    <TabRailItem
                        active=Signal::derive(|| false)
                        available=Signal::derive(|| true)
                        data_name="loom"
                    >
                        <TabRailItemTrigger
                            active=Signal::derive(|| false)
                            available=Signal::derive(|| true)
                            aria_label=Signal::derive(|| "Open loom project".to_owned())
                            on_click=Callback::new(move |()| {
                                status.set("Horizontal navigation changes projects.".to_owned());
                            })
                        >
                            <LucideIcon icon=icondata::LuBoxes size=16 />
                            <TabRailLabel>"loom"</TabRailLabel>
                        </TabRailItemTrigger>
                    </TabRailItem>
                </TabRail>
                <div class="flex h-full flex-col px-4 pb-20 pt-5 font-mono">
                    <span class="text-caption text-faint">
                        {move || {
                            let selected_index = selected_session_index.get();
                            session_names
                                .with(|names| {
                                    format!(
                                        "PROJECT mux / SESSION {}",
                                        active_session_name(names, selected_index),
                                    )
                                })
                        }}
                    </span>
                    <div class="mt-4 flex flex-1 flex-col gap-2 text-xs text-dim">
                        <span class="text-text">"mimux@phone:~/projects/mimux$"</span>
                        <span>"Swipe up/down to move within this project."</span>
                        <span>"Horizontal swipes keep moving between project tabs."</span>
                    </div>
                    <span class="pr-14 text-caption text-accent" aria-live="polite">
                        {move || status.get()}
                    </span>
                </div>
                <div class="absolute bottom-3 right-3">
                    <RadialMenu
                        state=radial_menu_state
                        actions_id="mux-0152-preview-actions"
                        labels=RadialMenuLabels {
                            actions: "MUX-0152 actions".to_owned(),
                            open: "Open actions".to_owned(),
                            close: "Close actions".to_owned(),
                            back: "Back".to_owned(),
                            trigger: "Actions".to_owned(),
                        }
                    />
                </div>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Interactive radial menus and grouped session tabs.
#[story(id = "radial-menu", name = "Radial Menu")]
const RADIAL_MENU: () = &[grouped_session_tabs, orbit];
