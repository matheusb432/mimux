mod form;
use leptos::prelude::*;
use leptos_i18n::t_string;
use leptos_router::hooks::use_params_map;
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_setup_error_message, use_i18n};
use mimux_models::{
    SetField,
    terminal_layout::{
        TerminalLayout, TerminalLayoutChanges, TerminalLayoutConfiguration, TerminalLayoutId,
    },
};

use self::form::{LayoutAppearanceFields, LayoutFormState, LayoutMetadataFields};
use super::{api, layout_editor_tour, setup_delete::SetupDelete};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            badge::{Badge, BadgeTone},
            button::ButtonType,
            eyebrow::Eyebrow,
            icon_button::{IconButton, IconButtonVariant},
            lucide_icon::LucideIcon,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
            tab_rail::{
                TabRail, TabRailItem, TabRailItemTrigger, TabRailLabel, TabRailPresentation,
            },
        },
        unsaved_changes::use_unsaved_changes,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorTab {
    Details,
    Appearance,
}
#[derive(Clone)]
struct SaveLayout {
    changes: TerminalLayoutChanges,
    configuration: TerminalLayoutConfiguration,
}

#[component]
pub(crate) fn TerminalLayoutCreateView() -> impl IntoView {
    view! { <LayoutEditor /> }
}
#[component]
pub(crate) fn TerminalLayoutView() -> impl IntoView {
    let params = use_params_map();
    let id = params.with(|params| {
        params
            .get("layout_id")
            .and_then(|raw| raw.parse::<i64>().ok())
            .and_then(|id| TerminalLayoutId::try_new(id).ok())
    });
    let layouts = api::use_terminal_layouts();
    let i18n = use_i18n();
    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, terminal_layouts.loading)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            <For
                each=move || {
                    layouts
                        .get()
                        .and_then(Result::ok)
                        .map(|catalog| {
                            catalog
                                .layouts()
                                .iter()
                                .filter(|layout| Some(layout.id()) == id)
                                .cloned()
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                }
                key=TerminalLayout::id
                let:layout
            >
                <LayoutEditor layout />
            </For>
            <Show when=move || matches!(layouts.get(), Some(Err(_)))>
                <StatusState
                    message=t_string!(i18n, terminal_layouts.load_failed)
                    variant=StatusStateVariant::Error
                />
            </Show>
            <Show when=move || {
                layouts
                    .get()
                    .and_then(Result::ok)
                    .is_some_and(|catalog| {
                        !catalog.layouts().iter().any(|layout| Some(layout.id()) == id)
                    })
            }>
                <StatusState
                    message=t_string!(i18n, terminal_layouts.not_found)
                    variant=StatusStateVariant::Error
                />
            </Show>
        </Transition>
    }
}

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the layout editor keeps its form, save action, and routed header in one reactive boundary"
)]
pub(super) fn LayoutEditor(
    #[prop(optional)] layout: Option<TerminalLayout>,
    #[prop(optional)] on_saved: Option<Callback<TerminalLayoutId>>,
    #[prop(optional)] on_back: Option<Callback<()>>,
    #[prop(optional)] on_dirty: Option<Callback<bool>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let client = expect_context::<MimuxClient>();
    let id = layout.as_ref().map(TerminalLayout::id);
    let saved = on_saved.unwrap_or_else(|| {
        Callback::new(move |saved_id| {
            if id.is_none() {
                navigation.settings.terminal_layout(saved_id);
            }
        })
    });
    let state = LayoutFormState::new(layout.map(|layout| layout.configuration().clone()));
    let tab = RwSignal::new(EditorTab::Details);
    use_unsaved_changes(move || state.metadata_dirty() || state.appearance_dirty());
    Effect::new(move |_| {
        if let Some(on_dirty) = on_dirty {
            on_dirty.run(state.metadata_dirty() || state.appearance_dirty());
        }
    });
    let save = Action::new_local(move |input: &SaveLayout| {
        let input = input.clone();
        let client = client.clone();
        async move {
            let result = match id {
                Some(id) => api::update_layout(&client, id, &input.changes)
                    .await
                    .map(|()| id),
                None => api::create_layout(&client, &input.configuration).await,
            };
            match result {
                Ok(saved_id) => {
                    state.saved.set(Some(input.configuration));
                    toasts.success(t_string!(i18n, terminal_layouts.saved));
                    saved.run(saved_id);
                }
                Err(error) => toasts.error(report_request_error(
                    "saving terminal layout failed",
                    i18n.get_locale_untracked(),
                    &error,
                    terminal_setup_error_message,
                )),
            }
        }
    });
    let submit = Callback::new(move |()| {
        let Some(configuration) = state.configuration(tab.get_untracked()) else {
            toasts.warning(t_string!(i18n, terminal_layouts.invalid));
            return;
        };
        let changes = match tab.get_untracked() {
            EditorTab::Details => TerminalLayoutChanges {
                title: SetField::Set(configuration.title().clone()),
                menu_id: SetField::Set(configuration.menu_id()),
                keybar_id: SetField::Set(configuration.keybar_id()),
                controls_id: SetField::Set(configuration.controls_id()),
                ..Default::default()
            },
            EditorTab::Appearance => TerminalLayoutChanges {
                icon: SetField::Set(configuration.icon().clone()),
                color: SetField::Set(configuration.color()),
                ..Default::default()
            },
        };
        save.dispatch_local(SaveLayout {
            changes,
            configuration,
        });
    });
    let title = Signal::derive(move || {
        state.saved.with(|saved| {
            saved.as_ref().map_or_else(
                || t_string!(i18n, terminal_layouts.new_layout).to_owned(),
                |saved| saved.title().to_string(),
            )
        })
    });
    let disabled = Signal::derive(move || {
        save.pending().get()
            || match tab.get() {
                EditorTab::Details => !state.metadata_dirty(),
                EditorTab::Appearance => !state.appearance_dirty(),
            }
    });
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            title,
            t_string!(i18n, terminal_layouts.layouts),
            on_back
                .unwrap_or_else(|| Callback::new(move |()| navigation.settings.terminal_layouts())),
        )
        .with_guide(layout_editor_tour::LAYOUT_EDITOR_TOUR)
        .with_action(ViewFn::from(move || {
            view! {
                <IconButton
                    variant=IconButtonVariant::Primary
                    attr:data-tour=layout_editor_tour::SAVE_ANCHOR.value()
                    button_type=ButtonType::Submit
                    form_id="terminal-layout-form"
                    aria_label=t_string!(i18n, project_detail.save)
                    test_id="terminal-layout-save"
                    disabled
                    aria_busy=save.pending()
                >
                    <LucideIcon icon=icondata::LuSave size=18 />
                </IconButton>
            }
        })),
    );
    view! {
        {id
            .map(|_| {
                view! {
                    <TabRail
                        presentation=TabRailPresentation::Embedded
                        tour_anchor=layout_editor_tour::TABS_ANCHOR
                        aria_label=t_string!(i18n, terminal_layouts.editor_tabs).to_owned()
                    >
                        <LayoutTab
                            tab=EditorTab::Details
                            selected=tab
                            label=t_string!(i18n, project_detail.details_tab).to_owned()
                        />
                        <LayoutTab
                            tab=EditorTab::Appearance
                            selected=tab
                            label=t_string!(i18n, project_detail.appearance_tab).to_owned()
                        />
                    </TabRail>
                }
            })}
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <form
                id="terminal-layout-form"
                on:submit=move |event| {
                    event.prevent_default();
                    submit.run(());
                }
            >
                <div
                    class="terminal-layout-tab-panel"
                    data-hidden=move || (tab.get() != EditorTab::Details).to_string()
                >
                    <div class="terminal-layout-heading">
                        <Eyebrow>{t_string!(i18n, terminal_layouts.details)}</Eyebrow>
                        <Show when=move || state.metadata_dirty()>
                            <Badge tone=BadgeTone::Accent>
                                {t_string!(i18n, project_detail.unsaved)}
                            </Badge>
                        </Show>
                    </div>
                    <LayoutMetadataFields
                        attr:data-tour=layout_editor_tour::FIELDS_ANCHOR.value()
                        state
                        pending=Signal::derive(move || {
                            save.pending().get() || tab.get() != EditorTab::Details
                        })
                    />
                </div>
                <div
                    class="terminal-layout-tab-panel"
                    data-hidden=move || (tab.get() != EditorTab::Appearance).to_string()
                >
                    <LayoutAppearanceFields state />
                </div>
            </form>
            {id
                .map(|id| {
                    view! {
                        <div
                            class="terminal-layout-tab-panel"
                            data-hidden=move || (tab.get() != EditorTab::Details).to_string()
                            data-tour=layout_editor_tour::DELETE_ANCHOR.value()
                        >
                            <SetupDelete target=super::setup_delete::SetupDeleteTarget::Layout(
                                id,
                            ) />
                        </div>
                    }
                })}
        </ScreenBody>
    }
}
#[component]
fn LayoutTab(tab: EditorTab, selected: RwSignal<EditorTab>, label: String) -> impl IntoView {
    let active = Signal::derive(move || selected.get() == tab);
    let available = Signal::derive(|| true);
    let aria_label = Signal::stored(label.clone());
    view! {
        <TabRailItem active available>
            <TabRailItemTrigger
                active
                available
                aria_label
                on_click=Callback::new(move |()| selected.set(tab))
            >
                <TabRailLabel>{label}</TabRailLabel>
            </TabRailItemTrigger>
        </TabRailItem>
    }
}
