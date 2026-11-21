mod setup_chooser;
mod setup_creator;
mod tool_layouts;

use leptos::{html, prelude::*};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, terminal_setup_error_message, use_i18n};
use mimux_models::{
    CmdPaletteMenuId,
    terminal_controls::{TerminalControls, TerminalControlsId},
    terminal_keybar::TerminalKeybarId,
    terminal_layout::{TerminalLayout, TerminalLayoutId},
};
use mimux_ui_contracts::test_ids;

use super::{
    api,
    command_palette_menu_tour::COMMAND_PALETTE_MENU_TOUR,
    controls_tour::CONTROLS_TOUR,
    editor_controls::{self, EditorControls},
    terminal_keybar_tour::TERMINAL_KEYBAR_TOUR,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonSize, ButtonVariant},
            dialog::{DialogModal, DialogRoot, use_dialog_control},
            guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep},
            icon_button::{IconButton, IconButtonVariant},
            link_row::LinkRow,
            lucide_icon::LucideIcon,
            screen::Screen,
            star_indicator::StarIndicator,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::terminal::terminal_actions::terminal_action_icon,
};

const LAYOUTS_TOUR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("layout-workspace-layouts");
pub(super) const TABS_TOUR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("layout-workspace-tabs");
pub(super) const SETUP_TOUR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("layout-workspace-setup");

pub(super) fn layouts_tour_step(locale: Locale) -> GuidedTourStep {
    GuidedTourStep::new(
        Some(LAYOUTS_TOUR_ANCHOR),
        td_string!(locale, terminal_layouts.layouts),
        td_string!(locale, terminal_layouts.workspace_help),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Keybar,
    Menu,
    Controls,
}

impl Section {
    const fn tour(self) -> GuidedTour {
        match self {
            Self::Keybar => TERMINAL_KEYBAR_TOUR,
            Self::Menu => COMMAND_PALETTE_MENU_TOUR,
            Self::Controls => CONTROLS_TOUR,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Setup {
    Keybar(TerminalKeybarId),
    Menu(CmdPaletteMenuId),
    Controls(TerminalControlsId),
}

fn layout_setup(layout: &TerminalLayout, section: Section) -> Setup {
    match section {
        Section::Keybar => Setup::Keybar(layout.configuration().keybar_id()),
        Section::Menu => Setup::Menu(layout.configuration().menu_id()),
        Section::Controls => Setup::Controls(layout.configuration().controls_id()),
    }
}

#[derive(Clone, Copy)]
struct Workspace {
    selected: RwSignal<Option<TerminalLayoutId>>,
    section: RwSignal<Section>,
    layout: Signal<Option<TerminalLayout>>,
    editors: RwSignal<Vec<(Setup, EditorControls)>>,
}

impl Workspace {
    fn setup(self, section: Section) -> Option<Setup> {
        self.layout
            .with(|layout| layout.as_ref().map(|layout| layout_setup(layout, section)))
    }
    fn controls(self, section: Section) -> Option<EditorControls> {
        let target = self.setup(section)?;
        self.editors.with(|editors| {
            editors
                .iter()
                .find(|(setup, _)| *setup == target)
                .map(|(_, controls)| *controls)
        })
    }
    fn dirty(self, section: Section) -> bool {
        self.controls(section)
            .is_some_and(|controls| controls.dirty.get())
    }
}

#[component]
pub(super) fn LayoutWorkspace(
    #[prop(optional)] initial_layout: Option<TerminalLayoutId>,
    #[prop(optional)] on_back: Option<Callback<()>>,
    #[prop(optional)] on_dirty: Option<Callback<bool>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let catalog = api::use_terminal_layouts();
    let selected = RwSignal::new(initial_layout);
    let layout = Signal::derive(move || {
        let catalog = catalog.get()?.ok()?;
        let id = selected.get().unwrap_or(catalog.default_layout_id());
        catalog
            .layouts()
            .iter()
            .find(|layout| layout.id() == id)
            .or_else(|| {
                catalog
                    .layouts()
                    .iter()
                    .find(|layout| layout.id() == catalog.default_layout_id())
            })
            .cloned()
    });
    let workspace = Workspace {
        selected,
        layout,
        section: RwSignal::new(Section::Keybar),
        editors: RwSignal::new(Vec::new()),
    };
    let visited = RwSignal::new(Vec::<Setup>::new());
    Effect::new(move |_| {
        if let Some(on_dirty) = on_dirty {
            on_dirty.run(
                workspace
                    .editors
                    .with(|editors| editors.iter().any(|(_, editor)| editor.dirty.get())),
            );
        }
    });
    Effect::new(move |_| {
        if let Some(setup) = workspace.setup(workspace.section.get())
            && !visited.with_untracked(|visited| visited.contains(&setup))
        {
            visited.update(|visited| visited.push(setup));
        }
    });
    view! {
        <Screen>
            <WorkspaceHeader workspace on_back />
            <div class="layout-workspace-container">
                <div class="layout-workspace-main" data-contextual=on_back.is_some()>
                    <Show when=move || on_back.is_none()>
                        <aside
                            class="layout-workspace-sidebar"
                            data-tour=LAYOUTS_TOUR_ANCHOR.value()
                        >
                            <div
                                class="layout-workspace-choices"
                                role="group"
                                aria-label=t_string!(i18n, terminal_layouts.choose_layout)
                            >
                                <For
                                    each=move || {
                                        catalog
                                            .get()
                                            .and_then(Result::ok)
                                            .map_or_default(|catalog| catalog.layouts().to_vec())
                                    }
                                    key=TerminalLayout::id
                                    let:option
                                >
                                    <LayoutChoice option workspace />
                                </For>
                            </div>
                            <DefaultLayoutButton workspace />
                            <DialogRoot>
                                <tool_layouts::ToolLayouts />
                            </DialogRoot>
                            <DialogRoot>
                                <WorkspaceManagement />
                            </DialogRoot>
                        </aside>
                    </Show>
                    <div class="layout-workspace-workspace">
                        <WorkspaceTabs workspace />
                        <Show when=move || layout.with(Option::is_some)>
                            <setup_chooser::SetupChooser workspace />
                        </Show>
                        <For each=move || visited.get() key=|setup| *setup let:setup>
                            <EditorPanel workspace setup />
                        </For>
                        <Show when=move || layout.with(Option::is_none)>
                            <WorkspaceLoadState />
                        </Show>
                    </div>
                </div>
            </div>
        </Screen>
    }
}

#[component]
fn DefaultLayoutButton(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let catalog = api::use_terminal_layouts();
    let selected = Signal::derive(move || {
        catalog.get().and_then(Result::ok).is_some_and(|catalog| {
            workspace.layout.with(|layout| {
                layout
                    .as_ref()
                    .is_some_and(|layout| layout.id() == catalog.default_layout_id())
            })
        })
    });
    let save = Action::new_local(move |id: &TerminalLayoutId| {
        let client = client.clone();
        let id = *id;
        async move {
            if let Err(error) = api::set_default_layout(&client, id).await {
                toasts.error(report_request_error(
                    "saving default terminal layout failed",
                    i18n.get_locale_untracked(),
                    &error,
                    terminal_setup_error_message,
                ));
            }
        }
    });
    view! {
        <IconButton
            aria_label=t_string!(i18n, terminal_layouts.make_default)
            aria_pressed=selected
            disabled=Signal::derive(move || {
                workspace.layout.with(Option::is_none) || selected.get() || save.pending().get()
            })
            on_click=Callback::new(move |()| {
                if !selected.get_untracked() && let Some(layout) = workspace.layout.get_untracked()
                {
                    save.dispatch_local(layout.id());
                }
            })
        >
            <span class="layout-workspace-choice-icon">
                <StarIndicator selected size=22 />
            </span>
        </IconButton>
    }
}

#[component]
fn LayoutChoice(option: TerminalLayout, workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let catalog = api::use_terminal_layouts();
    let id = option.id();
    let option = Signal::derive(move || {
        catalog.get().and_then(Result::ok).and_then(|catalog| {
            catalog
                .layouts()
                .iter()
                .find(|layout| layout.id() == id)
                .cloned()
        })
    });
    let default = Signal::derive(move || {
        catalog
            .get()
            .and_then(Result::ok)
            .is_some_and(|catalog| catalog.default_layout_id() == id)
    });
    view! {
        <button
            type="button"
            class="layout-workspace-choice"
            aria-label=move || {
                td_string!(
                    i18n.get_locale(), terminal_layouts.edit_layout, title = option.get().map_or_default(|layout| layout.configuration().title().to_string())
                )
            }
            aria-description=move || {
                default.get().then(|| t_string!(i18n, terminal_layouts.default_field).to_owned())
            }
            aria-pressed=move || {
                workspace
                    .layout
                    .with(|layout| layout.as_ref().is_some_and(|layout| layout.id() == id))
                    .to_string()
            }
            on:click=move |_| workspace.selected.set(Some(id))
        >
            {move || {
                option
                    .get()
                    .map(|layout| {
                        view! {
                            <LucideIcon
                                icon=terminal_action_icon(layout.configuration().icon().as_ref())
                                color=Some(layout.configuration().color())
                                size=18
                            />
                        }
                    })
            }}
            <strong>
                {move || option.get().map(|layout| layout.configuration().title().to_string())}
            </strong>
            <StarIndicator selected=default size=12 />
        </button>
    }
}

#[component]
fn WorkspaceTabs(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let sections = [Section::Keybar, Section::Menu, Section::Controls];
    let nodes = [
        NodeRef::<html::Button>::new(),
        NodeRef::<html::Button>::new(),
        NodeRef::<html::Button>::new(),
    ];
    view! {
        <div
            class="layout-workspace-tabs"
            data-tour=TABS_TOUR_ANCHOR.value()
            role="tablist"
            aria-label=t_string!(i18n,terminal_layouts.editor_tabs)
        >
            {sections
                .into_iter()
                .enumerate()
                .map(move |(index, section)| {
                    view! {
                        <button
                            node_ref=nodes[index]
                            type="button"
                            role="tab"
                            aria-selected=move || (workspace.section.get() == section).to_string()
                            tabindex=move || if workspace.section.get() == section { 0 } else { -1 }
                            on:click=move |_| workspace.section.set(section)
                            on:keydown=move |event| {
                                let next = match event.key().as_str() {
                                    "ArrowLeft" => (index + 2) % 3,
                                    "ArrowRight" => (index + 1) % 3,
                                    "Home" => 0,
                                    "End" => 2,
                                    _ => return,
                                };
                                event.prevent_default();
                                workspace.section.set(sections[next]);
                                if let Some(button) = nodes[next].get() {
                                    let _ = button.focus();
                                }
                            }
                        >
                            {match section {
                                Section::Keybar => t_string!(i18n,keybar.title),
                                Section::Menu => t_string!(i18n,terminal_layouts.menu_tab),
                                Section::Controls => t_string!(i18n,floating_controls.title),
                            }}
                            <span
                                class="layout-workspace-tab-dirty"
                                data-clean=move || (!workspace.dirty(section)).to_string()
                            >
                                {t_string!(i18n,keybar.unsaved)}
                            </span>
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

#[component]
fn EditorPanel(workspace: Workspace, setup: Setup) -> impl IntoView {
    let i18n = use_i18n();
    let (initial, error) = load_editor_setup(setup);
    let active = move || workspace.setup(workspace.section.get()) == Some(setup);
    let on_ready = Callback::new(move |controls| {
        workspace.editors.update(|editors| {
            editors.retain(|(target, _)| *target != setup);
            editors.push((setup, controls));
        });
        on_cleanup(move || {
            workspace
                .editors
                .try_update(|editors| editors.retain(|(target, _)| *target != setup));
        });
    });
    view! {
        <section
            class="layout-workspace-editor-panel"
            role="tabpanel"
            hidden=move || !active()
            inert=move || !active()
        >
            {move || {
                initial
                    .get()
                    .map(|initial| match initial {
                        InitialSetup::Controls(controls) => {
                            view! {
                                <super::controls::TerminalControlsEditor
                                    initial=controls
                                    on_ready
                                />
                            }
                                .into_any()
                        }
                        InitialSetup::Keybar(keybar) => {
                            view! {
                                <super::terminal_keybar_view::TerminalKeybarEditor
                                    terminal_keybar_id=keybar.id()
                                    setup_title=keybar.title().clone()
                                    on_ready
                                />
                            }
                                .into_any()
                        }
                        InitialSetup::Menu(menu) => {
                            view! {
                                <super::command_palette_menu_view::CommandPaletteGraphEditor
                                    cmd_palette_menu_id=menu.menu_id()
                                    setup_title=menu.label().clone()
                                    on_ready
                                />
                            }
                                .into_any()
                        }
                    })
            }}
            <Show when=move || {
                initial.with(Option::is_none)
            }>
                {move || match error.get() {
                    Some(message) => {
                        view! {
                            <StatusState message variant=StatusStateVariant::Error />
                            <Button
                                size=ButtonSize::Compact
                                on_click=Callback::new(move |()| api::invalidate_terminal_setups())
                            >
                                {t_string!(i18n, common.retry)}
                            </Button>
                        }
                            .into_any()
                    }
                    None => {
                        view! {
                            <StatusState
                                message=t_string!(i18n, terminal_layouts.loading)
                                variant=StatusStateVariant::Loading
                            />
                        }
                            .into_any()
                    }
                }}
            </Show>
        </section>
    }
}

#[derive(Clone)]
enum InitialSetup {
    Keybar(mimux_models::terminal_keybar::TerminalKeybar),
    Menu(mimux_models::CmdPaletteMenuPlacementOption),
    Controls(TerminalControls),
}

fn load_editor_setup(setup: Setup) -> (RwSignal<Option<InitialSetup>>, Signal<Option<String>>) {
    let i18n = use_i18n();
    let keybars = api::use_terminal_keybars();
    let menus = api::use_root_menus();
    let controls = super::controls::api::use_controls();
    let initial = RwSignal::new(None);
    let result = Signal::derive(move || match setup {
        Setup::Controls(id) => controls.get().map(|result| {
            result.map(|controls| {
                controls
                    .into_iter()
                    .find(|controls| controls.id() == id)
                    .map(InitialSetup::Controls)
            })
        }),
        Setup::Keybar(id) => keybars.get().map(|result| {
            result.map(|keybars| {
                keybars
                    .into_iter()
                    .find(|keybar| keybar.id() == id)
                    .map(InitialSetup::Keybar)
            })
        }),
        Setup::Menu(id) => menus.get().map(|result| {
            result.map(|menus| {
                menus
                    .into_iter()
                    .find(|menu| menu.menu_id() == id)
                    .map(InitialSetup::Menu)
            })
        }),
    });
    // Initialize the editor once; metadata refreshes must not discard an open arrangement draft.
    Effect::new(move |_| {
        if initial.with_untracked(Option::is_none)
            && let Some(Ok(Some(setup))) = result.get()
        {
            initial.set(Some(setup));
        }
    });
    let error = Signal::derive(move || match result.get() {
        Some(Err(error)) => Some(report_request_error(
            "loading terminal setup metadata failed",
            i18n.get_locale(),
            &error,
            terminal_setup_error_message,
        )),
        Some(Ok(None)) => Some(t_string!(i18n, terminal_layouts.not_found).to_owned()),
        _ => None,
    });
    (initial, error)
}

#[component]
fn WorkspaceManagement() -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let navigation = use_app_navigation();
    view! {
        <IconButton
            aria_label=t_string!(i18n, terminal_layouts.manage)
            test_id="layout-workspace-manage"
            on_click=Callback::new(move |()| {
                dialog.open_from_trigger("layout-workspace-manage".to_owned());
            })
        >
            <LucideIcon icon=icondata::LuEllipsis size=20 />
        </IconButton>
        <DialogModal
            title=t_string!(i18n, terminal_layouts.manage)
            description=""
            close_label=t_string!(i18n, common.close)
        >
            <LinkRow
                label=t_string!(i18n, terminal_layouts.layouts)
                hint=t_string!(i18n, terminal_layouts.layouts_hint)
                test_id="terminal-layouts-row"
                on_click=Callback::new(move |()| navigation.settings.terminal_layouts())
            />
            <LinkRow
                label=t_string!(i18n, terminal_layouts.keybars)
                hint=t_string!(i18n, terminal_layouts.keybars_hint)
                test_id="terminal-keybars-row"
                on_click=Callback::new(move |()| navigation.settings.terminal_keybars())
            />
            <LinkRow
                label=t_string!(i18n, terminal_layouts.menus)
                hint=t_string!(i18n, terminal_layouts.menus_hint)
                test_id="terminal-menus-row"
                on_click=Callback::new(move |()| navigation.settings.command_palette_menus())
            />
            <LinkRow
                label=t_string!(i18n, terminal_settings.shared_actions)
                hint=t_string!(i18n, terminal_settings.shared_actions_hint)
                test_id=test_ids::TERMINAL_SHARED_ACTIONS_ROW.value()
                on_click=Callback::new(move |()| navigation.settings.terminal_actions())
            />
        </DialogModal>
    }
}

#[component]
pub(super) fn ArrangeButton(
    active: RwSignal<bool>,
    disabled: Signal<bool>,
    on_toggle: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Button
            size=ButtonSize::Compact
            variant=ButtonVariant::Ghost
            aria_pressed=active
            disabled
            on_click=Callback::new(move |()| {
                active.update(bool::toggle);
                on_toggle.run(());
            })
        >
            <LucideIcon icon=icondata::LuArrowUpDown size=16 />
            {move || {
                if active.get() {
                    t_string!(i18n, terminal_layouts.done)
                } else {
                    t_string!(i18n, terminal_layouts.arrange)
                }
            }}
        </Button>
    }
}

#[component]
fn WorkspaceHeader(
    workspace: Workspace,
    #[prop(optional_no_strip)] on_back: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let controls = Signal::derive(move || workspace.controls(workspace.section.get()));
    let pending = Signal::derive(move || {
        controls
            .get()
            .is_some_and(|controls| controls.pending.get())
    });
    view! {
        <AppBar
            title=Signal::derive(move || {
                if on_back.is_some() {
                    workspace
                        .layout
                        .get()
                        .map_or_else(
                            || t_string!(i18n, terminal_layouts.settings_title).to_owned(),
                            |layout| layout.configuration().title().to_string(),
                        )
                } else {
                    t_string!(i18n, terminal_layouts.settings_title).to_owned()
                }
            })
            guide=Memo::new(move |_| Some(workspace.section.get().tour()))
            back_label=if on_back.is_some() {
                t_string!(i18n, common.back)
            } else {
                t_string!(i18n, shared_actions.back_to_terminal)
            }
            on_back=on_back.unwrap_or_else(|| Callback::new(move |()| navigation.settings.back()))
        >
            <div class="layout-workspace-header-actions">
                <Show when=move || on_back.is_some()>
                    <DialogRoot>
                        <WorkspaceManagement />
                    </DialogRoot>
                </Show>
                <IconButton
                    variant=IconButtonVariant::Primary
                    attr:data-tour=editor_controls::SAVE_TOUR_ANCHOR.value()
                    aria_label_signal=Signal::derive(move || match workspace.section.get() {
                        Section::Keybar => t_string!(i18n, keybar.save_keybar).to_owned(),
                        Section::Menu => t_string!(i18n, command_palette.save_palette).to_owned(),
                        Section::Controls => t_string!(i18n,floating_controls.save).to_owned(),
                    })
                    test_id=Signal::derive(move || match workspace.section.get() {
                        Section::Keybar => test_ids::PROFILE_KEYBAR_SAVE.value().to_owned(),
                        Section::Menu => test_ids::COMMAND_PALETTE_SAVE.value().to_owned(),
                        Section::Controls => "floating-controls-save".to_owned(),
                    })
                    disabled=Signal::derive(move || {
                        controls.get().is_none_or(|controls| controls.disabled.get())
                    })
                    aria_busy=pending
                    on_click=Callback::new(move |()| {
                        if let Some(controls) = controls.get_untracked() {
                            controls.save.run(());
                        }
                    })
                >
                    <LucideIcon icon=icondata::LuSave size=22 />
                </IconButton>
            </div>
        </AppBar>
    }
}

#[component]
fn WorkspaceLoadState() -> impl IntoView {
    let i18n = use_i18n();
    let catalog = api::use_terminal_layouts();
    view! {
        {move || match catalog.get() {
            Some(Err(error)) => {
                view! {
                    <StatusState
                        variant=StatusStateVariant::Error
                        message=report_request_error(
                            "loading terminal layouts failed",
                            i18n.get_locale(),
                            &error,
                            terminal_setup_error_message,
                        )
                    />
                    <Button
                        size=ButtonSize::Compact
                        on_click=Callback::new(move |()| api::invalidate_terminal_setups())
                    >
                        {t_string!(i18n, common.retry)}
                    </Button>
                }
                    .into_any()
            }
            _ => {
                view! {
                    <StatusState
                        message=t_string!(i18n, terminal_layouts.loading)
                        variant=StatusStateVariant::Loading
                    />
                }
                    .into_any()
            }
        }}
    }
}
