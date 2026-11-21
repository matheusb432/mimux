pub(crate) mod api;
mod appearance;
mod canvas;
mod library;
pub(super) mod management;
mod state;
mod viewport;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_controls_error_message, use_i18n};
use mimux_models::{
    SetField,
    terminal_controls::{
        TERMINAL_CONTROLS_MAX, TerminalControlTarget, TerminalControls, TerminalControlsChanges,
        TerminalControlsTitle,
    },
};

use self::{canvas::ControlCanvas, state::Workspace};
use super::editor_controls::{EditorControls, NewerEntriesNote, SetupSaveButton};
use crate::{
    shared::{
        grpc::report_request_error,
        ui::{
            button::{Button, ButtonVariant},
            dialog::{DialogActions, DialogModal, DialogModalHeader, DialogModalSize, DialogRoot},
            field_label::FieldLabel,
            lucide_icon::LucideIcon,
            page_title::PageTitleHelp,
            tab_rail::{TabRail, TabRailPresentation},
            text_input::TextInput,
        },
        unsaved_changes::{UnsavedChanges, use_unsaved_changes},
    },
    views::terminal::ui::shared_action_dialog::SharedActionDialog,
};

#[component]
pub(super) fn TerminalControlsEditor(
    initial: TerminalControls,
    on_ready: Callback<EditorControls>,
) -> impl IntoView {
    let i18n = use_i18n();
    let workspace = Workspace::new(initial);
    let editor_open = RwSignal::new(false);
    let controls = use_editor_controls(workspace);
    let title_id = format!(
        "controls-arrangement-title-{}",
        workspace.saved.get_untracked().id()
    );
    on_ready.run(controls);
    use_unsaved_changes(move || workspace.dirty());
    view! {
        <div class="controls-workspace-body">
            <fieldset disabled=move || workspace.pending.get() class="controls-name-field">
                <FieldLabel for_id=title_id.clone() label=t_string!(i18n,floating_controls.name) />
                <TextInput
                    id=title_id
                    value=workspace.title
                    aria_label=t_string!(i18n,floating_controls.name)
                    placeholder=t_string!(i18n, floating_controls.name)
                    max_length=64
                    required=true
                    on_input=Callback::new(move |value| workspace.title.set(value))
                />
            </fieldset>
            <p class="controls-shared-hint">
                <LucideIcon icon=icondata::LuLink size=16 />
                {t_string!(i18n,floating_controls.shared)}
            </p>
            <VariantSummaries workspace />
            <Button
                attr:data-tour=super::controls_tour::ARRANGE_ANCHOR.value()
                on_click=Callback::new(move |()| editor_open.set(true))
            >
                <LucideIcon icon=icondata::LuMove size=18 />
                {t_string!(i18n,floating_controls.arrange)}
            </Button>
            <ReloadControls workspace />
            <SaveStatus workspace />
        </div>
        <SharedActionDialog
            request=workspace.action_request()
            on_created=Callback::new(move |id| {
                workspace.add(TerminalControlTarget::Action(id));
            })
            on_saved=Callback::new(move |label| workspace.status.set(label))
        />
        <appearance::ControlAppearanceDialog workspace />
        <DialogRoot open=editor_open>
            <DialogModal
                title=Signal::derive(move || {
                    let title = workspace.title.get();
                    td_string!(
                        i18n.get_locale(),floating_controls.editor_title,title=title.as_str()
                    )
                })
                description=""
                size=DialogModalSize::Expanded
                header=DialogModalHeader::Page
                title_help=PageTitleHelp {
                    label: t_string!(i18n,floating_controls.arrange).into(),
                    text: Signal::derive(move || {
                        if workspace.preview.get() {
                            t_string!(i18n,floating_controls.try_hint).to_owned()
                        } else {
                            t_string!(i18n,floating_controls.edit_hint).to_owned()
                        }
                    }),
                }
                close_label=t_string!(i18n,common.back)
                close_disabled=workspace.pending
                on_dismiss=Callback::new(move |()| {
                    UnsavedChanges::expect()
                        .confirm_if(
                            workspace.dirty(),
                            Callback::new(move |()| {
                                workspace.load(workspace.saved.get_untracked());
                                editor_open.set(false);
                            }),
                        );
                })
            >
                <NewerEntriesNote unknown_entries=workspace.unknown_entries />
                <fieldset class="controls-editor" disabled=move || workspace.pending.get()>
                    <ModeSwitch workspace />
                    <ControlCanvas workspace />
                </fieldset>
                <DialogActions slot:actions>
                    <SaveStatus workspace />
                    <SetupSaveButton
                        controls
                        label=Signal::derive(move || {
                            t_string!(i18n,floating_controls.save).to_owned()
                        })
                        test_id="floating-controls-save"
                    />
                </DialogActions>
            </DialogModal>
        </DialogRoot>
    }
}
fn use_editor_controls(workspace: Workspace) -> EditorControls {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let save = Action::new_local(move |input: &(TerminalControls, TerminalControlsChanges)| {
        let (saved, changes) = input.clone();
        let client = client.clone();
        async move {
            persist_controls(workspace, &client, &saved, &changes).await;
            workspace.pending.set(false);
        }
    });
    EditorControls {
        save: Callback::new(move |()| {
            if workspace.pending.get_untracked()
                || !workspace.dirty()
                || !workspace.unknown_entries.get_untracked().allows_saving()
            {
                return;
            }
            let Ok(title) = TerminalControlsTitle::try_new(workspace.title.get_untracked()) else {
                workspace.fail(t_string!(i18n, floating_controls.invalid_name).to_owned());
                return;
            };
            workspace.pending.set(true);
            workspace.error.set(false);
            save.dispatch_local((
                workspace.saved.get_untracked(),
                TerminalControlsChanges {
                    title: SetField::Set(title),
                    variants: SetField::Set(workspace.draft.get_untracked()),
                },
            ));
        }),
        dirty: Signal::derive(move || workspace.dirty()),
        pending: workspace.pending.into(),
        disabled: Signal::derive(move || {
            workspace.pending.get()
                || !workspace.dirty()
                || !workspace.unknown_entries.get().allows_saving()
        }),
    }
}
#[component]
fn ReloadControls(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let reload = Action::new_local(move |(): &()| async move {
        match api::reload_controls().await {
            Ok(catalog) => {
                if let Some(controls) = catalog
                    .into_iter()
                    .find(|controls| controls.id() == workspace.saved.get_untracked().id())
                {
                    workspace.load(controls);
                    workspace.status.set(String::new());
                } else {
                    workspace.fail(t_string!(i18n, terminal_layouts.not_found).to_owned());
                }
            }
            Err(error) => workspace.status.set(report_request_error(
                "reloading terminal controls failed",
                i18n.get_locale_untracked(),
                &error,
                terminal_controls_error_message,
            )),
        }
        workspace.pending.set(false);
    });
    view! {
        <Show when=move || workspace.error.get()>
            <Button
                disabled=workspace.pending
                variant=ButtonVariant::Secondary
                on_click=Callback::new(move |()| {
                    UnsavedChanges::expect()
                        .confirm_if(
                            workspace.dirty(),
                            Callback::new(move |()| {
                                workspace.pending.set(true);
                                reload.dispatch_local(());
                            }),
                        );
                })
            >
                {t_string!(i18n,floating_controls.reload)}
            </Button>
        </Show>
    }
}
#[component]
fn SaveStatus(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="controls-save-status" aria-live="polite">
            <strong>
                {move || {
                    if workspace.pending.get() {
                        t_string!(i18n,floating_controls.saving).to_owned()
                    } else if workspace.dirty() {
                        t_string!(i18n,floating_controls.unsaved).to_owned()
                    } else {
                        String::new()
                    }
                }}
            </strong>
            <span class:controls-error=move || {
                workspace.error.get()
            }>{move || workspace.status.get()}</span>
        </div>
    }
}
#[component]
fn ModeSwitch(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <TabRail
            presentation=TabRailPresentation::Embedded
            aria_label=t_string!(i18n,floating_controls.title)
        >
            {[false, true]
                .into_iter()
                .map(move |shown| {
                    view! {
                        <button
                            type="button"
                            class="ui-tab-rail-control controls-mode"
                            aria-label=workspace.mode_label(shown)
                            aria-pressed=move || (workspace.shown.get() == shown).to_string()
                            disabled=move || workspace.pending.get()
                            on:click=move |_| {
                                workspace.shown.set(shown);
                                workspace.selected.set(None);
                                workspace.status.set(String::new());
                            }
                        >
                            <LucideIcon icon=icondata::LuKeyboard size=18 />
                            {workspace.mode_label(shown)}
                        </button>
                    }
                })
                .collect_view()}
        </TabRail>
    }
}

#[component]
fn VariantSummaries(workspace: Workspace) -> impl IntoView {
    view! {
        <div class="controls-summaries" data-tour=super::controls_tour::VARIANTS_ANCHOR.value()>
            {[false, true]
                .into_iter()
                .map(move |shown| {
                    view! {
                        <section class="controls-summary">
                            <header>
                                <h3>{workspace.mode_label(shown)}</h3>
                            </header>
                            <div class="controls-summary-icons">
                                {move || {
                                    workspace
                                        .draft
                                        .with(|draft| draft.variant(shown).placements().to_vec())
                                        .into_iter()
                                        .map(|placement| {
                                            let item = workspace.presentation(placement.target());
                                            view! {
                                                <span title=item.label>
                                                    <LucideIcon icon=item.icon color=item.color size=22 />
                                                </span>
                                            }
                                        })
                                        .collect_view()
                                }}
                            </div>
                            <p>
                                {move || {
                                    format!(
                                        "{} / {TERMINAL_CONTROLS_MAX}",
                                        workspace
                                            .draft
                                            .with(|draft| draft.variant(shown).placements().len()),
                                    )
                                }}
                            </p>
                        </section>
                    }
                })
                .collect_view()}
        </div>
    }
}

async fn persist_controls(
    workspace: Workspace,
    client: &MimuxClient,
    saved: &TerminalControls,
    changes: &TerminalControlsChanges,
) {
    let i18n = use_i18n();
    if let Err(error) = api::update_controls(client, saved, changes).await {
        workspace.fail(report_request_error(
            "saving terminal controls failed",
            i18n.get_locale_untracked(),
            &error,
            terminal_controls_error_message,
        ));
        return;
    }
    let Ok(catalog) = api::reload_controls().await else {
        workspace.fail(t_string!(i18n, floating_controls.saved_reload_failed).to_owned());
        return;
    };
    if let Some(controls) = catalog
        .into_iter()
        .find(|controls| controls.id() == saved.id())
    {
        workspace.load(controls);
        workspace
            .status
            .set(t_string!(i18n, floating_controls.saved).to_owned());
    } else {
        workspace.fail(t_string!(i18n, terminal_layouts.not_found).to_owned());
    }
}
