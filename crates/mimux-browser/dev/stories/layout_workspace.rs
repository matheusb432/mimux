mod action_editor;
mod action_library;
mod state;

use holt_book::{story, variant};
use leptos::{html, prelude::*};
use leptos_use_timeout_fn::use_timeout_fn;

use self::{
    action_editor::ActionEditor,
    action_library::ActionLibrary,
    state::{ActionId, Arrangement, Layout, Section, Setup, Workspace},
};
use crate::{
    preview::ComponentPreview,
    shared::ui::{
        button::{Button, ButtonSize, ButtonVariant},
        chevron::Chevron,
        dialog::{DialogModal, DialogRoot, use_dialog_control},
        header_icon_button::HeaderIconButton,
        icon_button::{IconButton, IconButtonVariant},
        icon_tile::{IconTile, IconTileSize},
        lucide_icon::LucideIcon,
        page_title::{PageTitle, PageTitleHelp},
        star_indicator::StarIndicator,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Ready,
    Empty,
    SaveError,
}

#[component]
fn LayoutWorkspacePreview(scenario: Scenario) -> impl IntoView {
    let workspace = Workspace::new(scenario == Scenario::Empty);
    if scenario == Scenario::SaveError {
        workspace
            .arrangement(Setup::Personal, Section::Keybar, false)
            .update(|draft| draft.move_up(ActionId::Tests));
        workspace
            .save_error
            .set(Some((Layout::Personal, Section::Keybar)));
    }
    view! {
        <ComponentPreview wide=true>
            <DialogRoot>
                <LayoutWorkspace workspace />
            </DialogRoot>
        </ComponentPreview>
    }
}

#[component]
fn LayoutWorkspace(workspace: Workspace) -> impl IntoView {
    let pending = RwSignal::new(false);
    let editing = RwSignal::new(None::<ActionId>);
    let finish_save = use_timeout_fn(
        move |(layout, section, setup)| {
            workspace.save(layout, section, setup);
            pending.set(false);
        },
        450.0,
    );
    let save = Callback::new(move |()| {
        pending.set(true);
        (finish_save.start)((
            workspace.selected.get_untracked(),
            workspace.section.get_untracked(),
            workspace.setup(
                workspace.selected.get_untracked(),
                workspace.section.get_untracked(),
            ),
        ));
    });
    view! {
        <section class="layout-story" aria-label="Layout workspace preview">
            <header class="ui-app-bar">
                <HeaderIconButton
                    aria_label="Back to terminal settings"
                    on_click=Callback::new(move |()| {
                        workspace.status.set("Layout is part of Terminal settings.".to_owned());
                    })
                >
                    <LucideIcon icon=icondata::LuArrowLeft size=22 />
                </HeaderIconButton>
                <PageTitle
                    title="Layout"
                    help=Some(PageTitleHelp {
                        label: "About Layout".into(),
                        text: "Choose a layout to edit its keybar and command menu. Making it the default is a separate action. Shared actions update everywhere they are used."
                            .into(),
                    })
                />
                <IconButton
                    aria_label="Use as default layout"
                    aria_pressed=Signal::derive(move || {
                        workspace.default.get() == workspace.selected.get()
                    })
                    disabled=pending
                    on_click=Callback::new(move |()| {
                        workspace.default.set(workspace.selected.get_untracked());
                        workspace
                            .status
                            .set(
                                format!(
                                    "{} is now the default layout.",
                                    workspace.selected.get_untracked().title(),
                                ),
                            );
                    })
                >
                    <StarIndicator
                        selected=Signal::derive(move || {
                            workspace.default.get() == workspace.selected.get()
                        })
                        size=22
                    />
                </IconButton>
                <IconButton
                    aria_label_signal=Signal::derive(move || {
                        if workspace.section.get() == Section::Keybar {
                            "Save keybar".to_owned()
                        } else {
                            "Save menu".to_owned()
                        }
                    })
                    variant=IconButtonVariant::Primary
                    disabled=Signal::derive(move || !workspace.dirty(workspace.section.get()))
                    aria_busy=pending
                    on_click=save
                >
                    <LucideIcon icon=icondata::LuSave size=22 />
                </IconButton>
            </header>
            <fieldset class="layout-workspace-main" disabled=move || pending.get()>
                <LayoutChooser workspace />
                <div class="layout-workspace-workspace">
                    <WorkspaceTabs workspace />
                    {move || {
                        let section = workspace.section.get();
                        view! {
                            <div class="layout-workspace-panel-heading">
                                <h2>
                                    {if section == Section::Keybar {
                                        "Keybar"
                                    } else {
                                        "Command menu"
                                    }}
                                </h2>
                                <SetupChooser workspace section />
                            </div>
                        }
                    }}
                    {Setup::ALL
                        .into_iter()
                        .flat_map(|layout| Section::ALL.map(|section| (layout, section)))
                        .map(move |(layout, section)| {
                            view! { <SectionPanel workspace editing layout section /> }
                        })
                        .collect_view()}
                </div>
            </fieldset>
            <WorkspaceSave workspace pending />
            <super::page_headers::PreviewNavigation />
        </section>
        {move || {
            editing
                .get()
                .map(|id| {
                    view! {
                        <ActionEditor
                            saved=workspace.action(id)
                            status=workspace.status
                            usages=Signal::derive(move || workspace.usages(id))
                        />
                    }
                })
        }}
    }
}

#[component]
fn LayoutChooser(workspace: Workspace) -> impl IntoView {
    view! {
        <aside class="layout-workspace-sidebar">
            <div class="layout-workspace-choices" role="group" aria-label="Choose a layout to edit">
                {Layout::ALL
                    .into_iter()
                    .map(move |layout| {
                        view! {
                            <button
                                type="button"
                                class="layout-workspace-choice"
                                aria-label=format!("Edit {} layout", layout.title())
                                aria-pressed=move || {
                                    (workspace.selected.get() == layout).to_string()
                                }
                                on:click=move |_| {
                                    workspace.selected.set(layout);
                                    workspace.status.set(String::new());
                                }
                            >
                                <LucideIcon icon=layout.icon() size=18 />
                                <strong>{layout.title()}</strong>
                                <span title=move || {
                                    (workspace.default.get() == layout).then_some("Default layout")
                                }>
                                    <StarIndicator
                                        selected=Signal::derive(move || {
                                            workspace.default.get() == layout
                                        })
                                        size=12
                                    />
                                </span>
                            </button>
                        }
                    })
                    .collect_view()}
            </div>

        </aside>
    }
}

#[component]
fn SetupChooser(workspace: Workspace, section: Section) -> impl IntoView {
    view! {
        <DialogRoot>
            <SetupChooserContent workspace section />
        </DialogRoot>
    }
}

#[component]
fn SetupChooserContent(workspace: Workspace, section: Section) -> impl IntoView {
    let dialog = use_dialog_control();
    let noun = if section == Section::Keybar {
        "keybar"
    } else {
        "command menu"
    };
    let trigger = format!("layout-story-change-{section:?}");
    let trigger_click = trigger.clone();
    view! {
        <button
            type="button"
            class="layout-workspace-setup-change"
            data-testid=trigger
            aria-label=format!("Change {noun}")
            on:click=move |_| dialog.open_from_trigger(trigger_click.clone())
        >
            <span>{move || workspace.setup(workspace.selected.get(), section).name()}</span>
            <span class="layout-workspace-change-label">"Change"</span>
            <LucideIcon icon=icondata::LuChevronDown size=16 />
        </button>
        <DialogModal
            title=format!("Choose {noun}")
            description="Choose the shared setup this layout uses. Its actions stay available to edit here."
            close_label=format!("Close {noun} chooser")
        >
            <div class="layout-workspace-setup-options">
                {Setup::ALL
                    .into_iter()
                    .map(move |setup| {
                        view! {
                            <button
                                type="button"
                                aria-pressed=move || {
                                    (workspace.setup(workspace.selected.get(), section) == setup)
                                        .to_string()
                                }
                                on:click=move |_| {
                                    workspace
                                        .assignment(workspace.selected.get_untracked(), section)
                                        .set(setup);
                                    workspace
                                        .status
                                        .set(
                                            format!(
                                                "{} now uses {}.",
                                                workspace.selected.get_untracked().title(),
                                                setup.name(),
                                            ),
                                        );
                                    dialog.close();
                                }
                            >
                                <span>{setup.name()}</span>
                                <Show when=move || {
                                    workspace.setup(workspace.selected.get(), section) == setup
                                }>
                                    <LucideIcon icon=icondata::LuCheck size=18 />
                                </Show>
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        </DialogModal>
    }
}

#[component]
fn WorkspaceTabs(workspace: Workspace) -> impl IntoView {
    let keybar = NodeRef::<html::Button>::new();
    let menu = NodeRef::<html::Button>::new();
    view! {
        <div class="layout-workspace-tabs" role="tablist" aria-label="Layout sections">
            {Section::ALL
                .into_iter()
                .map(move |section| {
                    let node_ref = if section == Section::Keybar { keybar } else { menu };
                    view! {
                        <button
                            node_ref=node_ref
                            type="button"
                            role="tab"
                            aria-selected=move || (workspace.section.get() == section).to_string()
                            tabindex=move || if workspace.section.get() == section { 0 } else { -1 }
                            on:click=move |_| workspace.section.set(section)
                            on:keydown=move |event| {
                                let next = match event.key().as_str() {
                                    "ArrowLeft" | "ArrowRight" => {
                                        if section == Section::Keybar {
                                            Section::Menu
                                        } else {
                                            Section::Keybar
                                        }
                                    }
                                    "Home" => Section::Keybar,
                                    "End" => Section::Menu,
                                    _ => return,
                                };
                                event.prevent_default();
                                workspace.section.set(next);
                                let target = if next == Section::Keybar { keybar } else { menu };
                                if let Some(target) = target.get() {
                                    let _ = target.focus();
                                }
                            }
                        >
                            {section.title()}
                            <span
                                class="layout-workspace-tab-dirty"
                                data-clean=move || (!workspace.dirty(section)).to_string()
                            >
                                "Unsaved"
                            </span>
                        </button>
                    }
                })
                .collect_view()}
        </div>
    }
}

const fn setup_name(setup: Setup) -> &'static str {
    setup.name()
}

#[component]
fn SectionPanel(
    workspace: Workspace,
    editing: RwSignal<Option<ActionId>>,
    layout: Setup,
    section: Section,
) -> impl IntoView {
    let active = move || {
        workspace.setup(workspace.selected.get(), section) == layout
            && workspace.section.get() == section
    };
    view! {
        <section
            class="layout-story-panel"
            role="tabpanel"
            aria-label=setup_name(layout)
            hidden=move || !active()
            inert=move || !active()
        >
            {if section == Section::Keybar {
                view! { <ActionList workspace editing layout section submenu=false /> }.into_any()
            } else {
                view! {
                    <div class="layout-workspace-breadcrumb">
                        <button type="button" on:click=move |_| workspace.submenu.set(false)>
                            "Main menu"
                        </button>
                        <Show when=move || workspace.submenu.get()>
                            <Chevron />
                            <span>"Development"</span>
                        </Show>
                    </div>
                    <div hidden=move || workspace.submenu.get()>
                        <ActionList workspace editing layout section submenu=false />
                    </div>
                    <div hidden=move || !workspace.submenu.get()>
                        <ActionList workspace editing layout section submenu=true />
                    </div>
                }
                    .into_any()
            }}
        </section>
    }
}

#[component]
fn ActionList(
    workspace: Workspace,
    editing: RwSignal<Option<ActionId>>,
    layout: Setup,
    section: Section,
    submenu: bool,
) -> impl IntoView {
    let arrangement = workspace.arrangement(layout, section, submenu);
    let actions = ActionId::ALL.map(|id| (id, workspace.action(id)));
    view! {
        <div class="layout-workspace-list-toolbar">
            <ActionLibrary
                actions
                status=workspace.status
                arrangement
                trigger_id=format!("layout-story-add-{layout:?}-{section:?}-{submenu}")
            />
            <Button
                size=ButtonSize::Compact
                variant=ButtonVariant::Ghost
                aria_pressed=Signal::derive(move || workspace.reorder.get())
                disabled=Signal::derive(move || {
                    arrangement.with(|draft| draft.actions().is_empty())
                })
                on_click=Callback::new(move |()| {
                    workspace.reorder.update(|reorder| *reorder = !*reorder);
                })
            >
                <LucideIcon icon=icondata::LuArrowUpDown size=16 />
                {move || if workspace.reorder.get() { "Done" } else { "Arrange" }}
            </Button>
        </div>
        <div class="layout-story-action-list" aria-label=format!("{} actions", setup_name(layout))>
            <For
                each=move || arrangement.get().actions()
                key=|id| *id
                children=move |id| {
                    view! { <ActionRow workspace arrangement editing id layout section submenu /> }
                }
            />
            <Show when=move || arrangement.with(|draft| draft.actions().is_empty())>
                <div class="layout-story-empty">
                    <LucideIcon icon=icondata::LuKeyboard size=28 />
                    <h3>"Make room for your next action"</h3>
                    <p>"Add an action from your shared library, then save this arrangement."</p>
                </div>
            </Show>
            {(!submenu && section == Section::Menu)
                .then(|| {
                    view! {
                        <button
                            class="layout-story-submenu"
                            type="button"
                            on:click=move |_| workspace.submenu.set(true)
                        >
                            <IconTile size=IconTileSize::Compact>
                                <LucideIcon icon=icondata::LuFolder size=18 />
                            </IconTile>
                            <span>
                                <strong>"Development"</strong>
                                <small>"Submenu"</small>
                            </span>
                            <Chevron />
                        </button>
                    }
                })}
        </div>
        <p class="layout-story-list-hint">"Tap an action to edit it. Its definition is shared."</p>
    }
}

#[component]
fn ActionRow(
    workspace: Workspace,
    arrangement: RwSignal<Arrangement>,
    editing: RwSignal<Option<ActionId>>,
    id: ActionId,
    layout: Setup,
    section: Section,
    submenu: bool,
) -> impl IntoView {
    let configuration = workspace.action(id);
    let dialog = use_dialog_control();
    let trigger = StoredValue::new(format!(
        "{}-{layout:?}-{section:?}-{submenu}",
        id.trigger_id()
    ));
    view! {
        <div class="layout-story-action-row">
            <button
                type="button"
                class="layout-story-action-open"
                data-testid=trigger.get_value()
                aria-label=move || format!("Edit {}", configuration.get().label)
                on:click=move |_| {
                    editing.set(Some(id));
                    dialog.open_from_trigger(trigger.get_value());
                }
            >
                <IconTile size=IconTileSize::Compact>
                    {move || {
                        view! {
                            <LucideIcon
                                icon=configuration.get().icon.icon()
                                color=Some(configuration.get().color)
                                size=18
                            />
                        }
                    }}
                </IconTile>
                <span class="layout-story-action-text">
                    <strong>{move || configuration.get().label}</strong>
                    <code>{move || configuration.get().command}</code>
                </span>
                <Show when=move || !workspace.reorder.get()>
                    <Chevron />
                </Show>
            </button>
            <Show when=move || workspace.reorder.get()>
                <div class="layout-story-row-controls">
                    <button
                        type="button"
                        aria-label=move || format!("Move {} up", configuration.get().label)
                        disabled=move || {
                            arrangement.with(|draft| draft.actions().first().copied() == Some(id))
                        }
                        on:click=move |_| arrangement.update(|draft| draft.move_up(id))
                    >
                        <LucideIcon icon=icondata::LuArrowUp size=18 />
                    </button>
                    <button
                        type="button"
                        aria-label=move || format!("Move {} down", configuration.get().label)
                        disabled=move || {
                            arrangement.with(|draft| draft.actions().last().copied() == Some(id))
                        }
                        on:click=move |_| arrangement.update(|draft| draft.move_down(id))
                    >
                        <LucideIcon icon=icondata::LuArrowDown size=18 />
                    </button>
                    <button
                        type="button"
                        aria-label=move || {
                            format!("Remove {} from this arrangement", configuration.get().label)
                        }
                        on:click=move |_| arrangement.update(|draft| draft.remove(id))
                    >
                        <LucideIcon icon=icondata::LuMinus size=18 />
                    </button>
                </div>
            </Show>
        </div>
    }
}

#[component]
fn WorkspaceSave(workspace: Workspace, pending: RwSignal<bool>) -> impl IntoView {
    view! {
        <footer class="layout-story-save">
            <div class="layout-story-save-context">
                <Show when=move || {
                    workspace.save_error.get()
                        == Some((workspace.selected.get(), workspace.section.get()))
                }>
                    <p class="layout-story-error" role="alert">
                        "Couldn't save. Your changes are still here."
                    </p>
                </Show>
                <p class="layout-story-save-state" aria-busy=move || pending.get().to_string()>
                    {move || {
                        match (workspace.dirty(workspace.section.get()), workspace.section.get()) {
                            (true, Section::Keybar) => "Unsaved keybar",
                            (true, Section::Menu) => "Unsaved menu",
                            (false, Section::Keybar) => "Keybar saved",
                            (false, Section::Menu) => "Menu saved",
                        }
                    }}
                </p>
                <p class="layout-story-hint" role="status">
                    {move || workspace.status.get()}
                </p>
            </div>

        </footer>
    }
}

#[variant]
fn workspace() -> AnyView {
    view! { <LayoutWorkspacePreview scenario=Scenario::Ready /> }.into_any()
}

#[variant]
fn empty_keybar() -> AnyView {
    view! { <LayoutWorkspacePreview scenario=Scenario::Empty /> }.into_any()
}

#[variant]
fn save_error() -> AnyView {
    view! { <LayoutWorkspacePreview scenario=Scenario::SaveError /> }.into_any()
}

/// Edit a layout's keybar, menu, and shared actions in context. Changes live only in this preview.
#[story(id = "layout-workspace", name = "Layout Workspace")]
const LAYOUT_WORKSPACE: () = &[workspace, empty_keybar, save_error];
