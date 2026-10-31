mod canvas;
mod catalog;
mod library;
mod state;

use holt_book::{story, variant};
use leptos::prelude::*;
use leptos_use_timeout_fn::use_timeout_fn;

use self::{
    canvas::ControlCanvas,
    state::{KeyboardMode, Setup, Workspace},
};
use crate::{
    preview::ComponentPreview,
    shared::ui::{
        button::{Button, ButtonSize, ButtonVariant},
        dialog::{DialogActions, DialogModal, DialogModalSize, DialogRoot},
        icon_button::{IconButton, IconButtonVariant},
        lucide_icon::LucideIcon,
        page_title::PageTitle,
        select::{Select, SelectOption},
        tab_rail::{TabRail, TabRailPresentation},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Workspace,
    KeyboardShown,
    Empty,
    Crowded,
    SaveError,
}

#[component]
fn FloatingControlsPreview(scenario: Scenario) -> impl IntoView {
    let workspace = Workspace::new(scenario == Scenario::Empty, scenario == Scenario::Crowded);
    let editor_open = RwSignal::new(scenario != Scenario::Workspace);
    if scenario == Scenario::KeyboardShown {
        workspace.mode.set(KeyboardMode::Shown);
    }
    if scenario == Scenario::SaveError {
        workspace.edit(|variant| {
            variant.add(catalog::Control::QuickRead);
        });
        workspace.save_error.set(true);
    }
    let finish_save = use_timeout_fn(
        move |()| {
            workspace.pending.set(false);
            workspace.save();
        },
        650.0,
    );
    let save = Callback::new(move |()| {
        if workspace.dirty() && !workspace.pending.get_untracked() {
            workspace.pending.set(true);
            workspace.save_error.set(false);
            (finish_save.start)(());
        }
    });
    view! {
        <ComponentPreview wide=true>
            <div class="fc-workspace">
                <header class="ui-app-bar">
                    <PageTitle title="Layout" />
                    <SaveButton workspace save />
                </header>
                <WorkspaceBody workspace editor_open />
                <SaveStatus workspace />
                <super::page_headers::PreviewNavigation />
            </div>
            <DialogRoot open=editor_open trigger_test_id="floating-controls-arrange">
                <DialogModal
                    title="Arrange controls"
                    description=""
                    size=DialogModalSize::Expanded
                    close_label="Back to Controls"
                    close_disabled=workspace.pending
                >
                    <fieldset class="fc-editor" disabled=move || workspace.pending.get()>
                        <div class="fc-editor-heading">
                            <strong>{move || workspace.setup.get().title()}</strong>
                            <span>"Drag to place. Arrow keys move a selected control."</span>
                        </div>
                        <ModeSwitch workspace />
                        <ControlCanvas workspace />
                    </fieldset>
                    <DialogActions slot:actions>
                        <SaveStatus workspace />
                        <SaveButton workspace save />
                    </DialogActions>
                </DialogModal>
            </DialogRoot>
            <p class="fc-story-note">
                "Interactive mockup. Changes stay in this story and reset on refresh."
            </p>
        </ComponentPreview>
    }
}

#[component]
fn SaveButton(workspace: Workspace, save: Callback<()>) -> impl IntoView {
    view! {
        <IconButton
            aria_label="Save both keyboard variants"
            variant=IconButtonVariant::Primary
            disabled=Signal::derive(move || !workspace.dirty())
            aria_busy=workspace.pending
            on_click=save
        >
            <LucideIcon icon=icondata::LuSave size=22 />
        </IconButton>
    }
}

#[component]
fn SaveStatus(workspace: Workspace) -> impl IntoView {
    view! {
        <div class="fc-save-status" aria-live="polite">
            <strong>
                {move || {
                    if workspace.pending.get() {
                        "Saving both variants..."
                    } else if workspace.dirty() {
                        "Unsaved arrangement"
                    } else {
                        "Arrangement saved"
                    }
                }}
            </strong>
            <Show when=move || workspace.save_error.get()>
                <span class="fc-error" role="alert">
                    "Couldn't save. Your changes are still here. Try again."
                </span>
            </Show>
            <Show when=move || !workspace.save_error.get()>
                <span>{move || workspace.status.get()}</span>
            </Show>
        </div>
    }
}

#[component]
fn WorkspaceBody(workspace: Workspace, editor_open: RwSignal<bool>) -> impl IntoView {
    let selected_layout = RwSignal::new(0_usize);
    let assignments = [
        RwSignal::new(Setup::Everyday),
        RwSignal::new(Setup::Everyday),
    ];
    view! {
        <div class="fc-workspace-body">
            <div class="fc-layouts" role="group" aria-label="Terminal layout">
                {["Personal", "Work"]
                    .into_iter()
                    .enumerate()
                    .map(move |(index, label)| {
                        view! {
                            <button
                                type="button"
                                class="fc-layout-choice"
                                aria-pressed=move || (selected_layout.get() == index).to_string()
                                disabled=move || workspace.pending.get()
                                on:click=move |_| {
                                    selected_layout.set(index);
                                    workspace.setup.set(assignments[index].get_untracked());
                                    workspace.selected.set(None);
                                }
                            >
                                <LucideIcon
                                    icon=if index == 0 {
                                        icondata::LuHouse
                                    } else {
                                        icondata::LuBriefcase
                                    }
                                    size=20
                                />
                                {label}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <div class="fc-sections" aria-label="Layout sections">
                <span>"Keybar"</span>
                <span>"Menu"</span>
                <strong aria-current="page">"Controls"</strong>
            </div>
            <div class="fc-arrangement-heading">
                <div>
                    <h2>"Floating controls"</h2>
                    <p>"Your shortcuts, where you need them."</p>
                </div>
                <label class="fc-setup-selector">
                    <span>"Arrangement"</span>
                    <Select
                        options=Signal::derive(|| {
                            Setup::ALL
                                .into_iter()
                                .map(|setup| SelectOption::new(setup.title(), setup.title(), false))
                                .collect()
                        })
                        selected_value=Signal::derive(move || {
                            workspace.setup.get().title().to_owned()
                        })
                        aria_label="Controls arrangement"
                        disabled=workspace.pending
                        on_change=Callback::new(move |title: String| {
                            if let Some(setup) = Setup::ALL
                                .into_iter()
                                .find(|setup| setup.title() == title)
                            {
                                assignments[selected_layout.get_untracked()].set(setup);
                                workspace.setup.set(setup);
                                workspace.selected.set(None);
                            }
                        })
                    />
                </label>
            </div>
            <p class="fc-shared-hint">
                <LucideIcon icon=icondata::LuLink size=16 />
                {move || {
                    if assignments[0].get() == assignments[1].get() {
                        "Shared by Personal and Work. Changes apply to both layouts."
                    } else {
                        "This arrangement is assigned to one layout."
                    }
                }}
            </p>
            <div class="fc-summaries">
                {KeyboardMode::ALL
                    .into_iter()
                    .map(move |mode| {
                        view! {
                            <section class="fc-summary">
                                <header>
                                    <LucideIcon icon=icondata::LuKeyboard size=20 />
                                    <h3>{mode.label()}</h3>
                                </header>
                                <div class="fc-summary-icons">
                                    {move || {
                                        workspace
                                            .draft()
                                            .get()
                                            .variants[mode.index()]
                                            .controls
                                            .clone()
                                            .into_iter()
                                            .map(|placement| {
                                                view! {
                                                    <span title=placement.control.label()>
                                                        <LucideIcon icon=placement.control.icon() size=22 />
                                                    </span>
                                                }
                                            })
                                            .collect_view()
                                    }}
                                </div>
                                <p>
                                    {move || {
                                        format!(
                                            "{} / 12 controls",
                                            workspace
                                                .draft()
                                                .get()
                                                .variants[mode.index()]
                                                .controls
                                                .len(),
                                        )
                                    }}
                                </p>
                            </section>
                        }
                    })
                    .collect_view()}
            </div>
            <Button
                test_id="floating-controls-arrange"
                on_click=Callback::new(move |()| editor_open.set(true))
            >
                <LucideIcon icon=icondata::LuMove size=18 />
                "Arrange controls"
            </Button>
            <p class="fc-hint">
                "Choose different controls for each keyboard state. Save applies both variants."
            </p>
            <Button
                variant=ButtonVariant::Ghost
                size=ButtonSize::Compact
                disabled=Signal::derive(move || !workspace.dirty() || workspace.pending.get())
                on_click=Callback::new(move |()| workspace.discard())
            >
                <LucideIcon icon=icondata::LuUndo2 size=16 />
                "Discard unsaved changes"
            </Button>
        </div>
    }
}

#[component]
fn ModeSwitch(workspace: Workspace) -> impl IntoView {
    view! {
        <TabRail presentation=TabRailPresentation::Embedded aria_label="Keyboard state to edit">
            {KeyboardMode::ALL
                .into_iter()
                .map(move |mode| {
                    view! {
                        <button
                            type="button"
                            class="ui-tab-rail-control fc-mode"
                            aria-pressed=move || (workspace.mode.get() == mode).to_string()
                            disabled=move || workspace.pending.get()
                            on:click=move |_| {
                                workspace.mode.set(mode);
                                workspace.selected.set(None);
                                workspace.status.set(String::new());
                            }
                        >
                            <LucideIcon
                                icon=if mode == KeyboardMode::Hidden {
                                    icondata::LuKeyboard
                                } else {
                                    icondata::LuKeyboardMusic
                                }
                                size=18
                            />
                            {mode.label()}
                            <span>
                                {move || {
                                    workspace.draft().get().variants[mode.index()].controls.len()
                                }}
                            </span>
                        </button>
                    }
                })
                .collect_view()}
        </TabRail>
    }
}

#[variant]
fn workspace() -> AnyView {
    view! { <FloatingControlsPreview scenario=Scenario::Workspace /> }.into_any()
}

#[variant]
fn keyboard_shown() -> AnyView {
    view! { <FloatingControlsPreview scenario=Scenario::KeyboardShown /> }.into_any()
}

#[variant]
fn empty() -> AnyView {
    view! { <FloatingControlsPreview scenario=Scenario::Empty /> }.into_any()
}

#[variant]
fn crowded() -> AnyView {
    view! { <FloatingControlsPreview scenario=Scenario::Crowded /> }.into_any()
}

#[variant]
fn save_error() -> AnyView {
    view! { <FloatingControlsPreview scenario=Scenario::SaveError /> }.into_any()
}

/// Arrange terminal controls independently for each keyboard state, using temporary story data.
#[story(id = "floating-controls", name = "Floating Controls")]
const FLOATING_CONTROLS: () = &[workspace, keyboard_shown, empty, crowded, save_error];
