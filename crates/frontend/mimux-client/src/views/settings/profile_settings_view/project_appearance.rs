use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, set_profile_project_appearance_error_message, use_i18n};
use mimux_models::{ProfileName, ProjectAppearance, ProjectColor, ProjectIcon, ProjectId};
use mimux_ui_contracts::test_ids;

use super::profile_helpers::{
    PROJECT_ICON_PAGE_SIZE, ProjectIconFilter, project_icon_matches, project_icon_page,
};
use crate::{
    entities::profiles::{
        api::set_profile_project_appearance::{
            SetProfileProjectAppearance, SetProfileProjectAppearanceRequestError,
            use_set_profile_project_appearance,
        },
        project_appearance::{
            PROJECT_COLOR_OPTIONS, ProjectAppearanceMark, ProjectColorName, ProjectColorSample,
            project_icon_label,
        },
        project_icon_catalog::PROJECT_ICON_OPTIONS,
    },
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            button::{Button, ButtonVariant},
            dialog::{
                DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot,
                DialogSheet, DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            eyebrow::Overline,
            lucide_icon::LucideIcon,
            notice_panel::{NoticePanel, NoticePanelPresentation},
            paginated_grid::{PaginatedGrid, use_pagination},
            selectable_tile::{SelectableTile, SelectableTilePresentation},
            text_input::{TextInput, TextInputSurface, TextInputType},
            toggle_group::{
                ToggleGroup, ToggleGroupPresentation, ToggleOption, ToggleOptionPresentation,
            },
        },
    },
};

#[component]
pub(super) fn ProjectAppearanceDialog(
    profile_name: ProfileName,
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
    inherited_color: ProjectColor,
) -> impl IntoView {
    view! {
        <DialogRoot>
            <ProjectAppearanceDialogContent
                profile_name=profile_name.clone()
                project_id=project_id.clone()
                appearance
                inherited_color
            />
        </DialogRoot>
    }
}

#[component]
fn ProjectAppearanceDialogContent(
    profile_name: ProfileName,
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
    inherited_color: ProjectColor,
) -> impl IntoView {
    let draft = use_project_appearance_draft(appearance);
    let i18n = use_i18n();
    let project_label = project_id.to_string();

    view! {
        <DialogTrigger
            presentation=DialogTriggerPresentation::IconTile
            aria_label=td_string!(
                i18n.get_locale(),
                project_appearance.edit,
                project_id = project_label.as_str()
            )
        >
            <LucideIcon icon=icondata::LuPalette size=18 />
        </DialogTrigger>
        <DialogSheet
            title=t_string!(i18n, project_appearance.title)
            description=t_string!(i18n, project_appearance.description)
            presentation=DialogSheetPresentation::Floating
        >
            <ProjectAppearanceEditor
                profile_name=profile_name.clone()
                project_id=project_id.clone()
                draft
                inherited_color
            />
        </DialogSheet>
    }
}

fn use_project_appearance_draft(
    appearance: Signal<Option<ProjectAppearance>>,
) -> RwSignal<ProjectAppearance> {
    let dialog = use_dialog_control();
    let draft = RwSignal::new(appearance.get_untracked().unwrap_or_default());
    Effect::new(move |_| {
        if let Some(appearance) = appearance.get() {
            draft.set(appearance);
        }
    });
    Effect::new(move |_| {
        if dialog.is_open() {
            draft.set(appearance.get_untracked().unwrap_or_default());
        }
    });

    draft
}

#[component]
fn ProjectAppearanceEditor(
    profile_name: ProfileName,
    project_id: ProjectId,
    draft: RwSignal<ProjectAppearance>,
    inherited_color: ProjectColor,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let icon_query = RwSignal::new(String::new());
    let icon_filter = RwSignal::new(ProjectIconFilter::default());
    let filtered_icons = Signal::derive(move || {
        let query = icon_query.get().trim().to_ascii_lowercase();
        let filter = icon_filter.get();
        // TODO: optimize to use BTreeMap? 2k+ items array here
        PROJECT_ICON_OPTIONS
            .iter()
            .filter(|option| project_icon_matches(option, &query, filter))
            .copied()
            .collect::<Vec<_>>()
    });
    let filtered_icon_count = Signal::derive(move || filtered_icons.with(Vec::len));
    let pagination_data = use_pagination(
        filtered_icon_count,
        PROJECT_ICON_PAGE_SIZE,
        project_icon_page(draft.get_untracked().icon()),
    );
    Effect::new(
        move |previous_filter: Option<(String, ProjectIconFilter)>| {
            let current_filter = (icon_query.get(), icon_filter.get());
            if previous_filter.is_some_and(|previous_filter| previous_filter != current_filter) {
                pagination_data.first();
            }
            current_filter
        },
    );
    let saved_project_id = project_id.to_string();
    let set_profile_project_appearance = use_set_profile_project_appearance(
        move |result: Result<(), SetProfileProjectAppearanceRequestError>| match result {
            Ok(()) => {
                toasts.success(td_string!(
                    i18n.get_locale_untracked(),
                    project_appearance.updated,
                    project_id = saved_project_id.as_str()
                ));
                dialog.close();
            }
            Err(error) => {
                log_request_error("updating profile project appearance failed", &error);
                toasts.error(set_profile_project_appearance_request_error_message(
                    i18n.get_locale_untracked(),
                    &error,
                ));
            }
        },
    );
    let save_profile_name = profile_name;
    let save_project_id = project_id.clone();

    view! {
        <>
            <div class="absolute right-4 top-4 flex min-w-0 items-center gap-2 rounded-xl border border-line bg-surface px-2.5 py-2">
                {move || {
                    let appearance = draft.get();
                    let icon_label = project_icon_label(appearance.icon())
                        .map_or_else(
                            || { t_string!(i18n, project_appearance.custom_icon).to_owned() },
                            str::to_owned,
                        );
                    view! {
                        <ProjectAppearanceMark appearance=appearance size=20 />
                        <span class="sr-only">{icon_label}</span>
                    }
                }}
                <span class="max-w-24 truncate text-xs font-semibold">
                    {project_id.to_string()}
                </span>
            </div>

            <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
                <div class="flex items-center justify-between gap-3">
                    <div>
                        <p>
                            <Overline>{move || t_string!(i18n, project_appearance.icon)}</Overline>
                        </p>
                        <p class="mt-1 text-xs text-dim">
                            {td_string!(
                                i18n.get_locale(),
                                project_appearance.icon_count,
                                count = PROJECT_ICON_OPTIONS.len()
                            )}
                        </p>
                    </div>
                    {move || {
                        let appearance = draft.get();
                        let icon_label = project_icon_label(appearance.icon())
                            .map_or_else(
                                || { t_string!(i18n, project_appearance.custom_icon).to_owned() },
                                str::to_owned,
                            );
                        view! { <Badge tone=BadgeTone::Muted>{icon_label}</Badge> }
                    }}
                </div>
                <label class="mt-3 block">
                    <span class="sr-only">
                        {move || t_string!(i18n, project_appearance.search)}
                    </span>
                    <TextInput
                        value=icon_query
                        input_type=TextInputType::Search
                        surface=TextInputSurface::Raised
                        placeholder=t_string!(i18n, project_appearance.search_placeholder)
                        aria_label=t_string!(i18n, project_appearance.search)
                        leading=Box::new(|| {
                            view! { <LucideIcon icon=icondata::LuSearch size=18 /> }.into_any()
                        })
                    />
                </label>
                <ToggleGroup
                    presentation=ToggleGroupPresentation::Scrollable
                    aria_label=t_string!(i18n, project_appearance.categories)
                >
                    {ProjectIconFilter::ALL
                        .into_iter()
                        .map(|filter| {
                            view! {
                                <ToggleOption
                                    presentation=ToggleOptionPresentation::Chip
                                    selected=Signal::derive(move || icon_filter.get() == filter)
                                    on_click=Callback::new(move |()| {
                                        icon_filter.set(filter);
                                    })
                                >
                                    {project_icon_filter_label(i18n.get_locale(), filter)}
                                </ToggleOption>
                            }
                        })
                        .collect_view()}
                </ToggleGroup>

                <div class="mt-2 flex items-center justify-between text-xs text-faint">
                    <span>{move || t_string!(i18n, project_appearance.choose_one)}</span>
                    {move || {
                        td_string!(
                            i18n.get_locale(),
                            project_appearance.matches,
                            count = filtered_icons.get().len()
                        )
                    }}
                </div>
                <PaginatedGrid
                    pagination_data=pagination_data
                    aria_label=t_string!(i18n, project_appearance.choices)
                    reserve_pagination_space=true
                >
                    {move || {
                        let icons = filtered_icons.get();
                        let visible_icons = icons[pagination_data.visible_range()]
                            .iter()
                            .copied()
                            .map(|option| {

                                view! {
                                    <SelectableTile
                                        aria_label=option.label
                                        selected=Signal::derive(move || {
                                            draft.get().icon().as_str() == option.id
                                        })
                                        title=option.label
                                        test_id=test_ids::PROJECT_ICON_OPTION.value()
                                        on_click=Callback::new(move |()| {
                                            let Ok(icon) = ProjectIcon::try_new(option.id) else {
                                                toasts
                                                    .error(
                                                        t_string!(
                                                            i18n,
                                                    project_appearance.invalid_icon
                                                        ),
                                                    );
                                                return;
                                            };
                                            draft
                                                .update(|appearance| {
                                                    *appearance = appearance.clone().with_icon(icon);
                                                });
                                        })
                                    >
                                        <LucideIcon icon=option.data size=20 />
                                        <span class="sr-only">{option.label}</span>
                                    </SelectableTile>
                                }
                            })
                            .collect_view();
                        let placeholder_count = PROJECT_ICON_PAGE_SIZE
                            .get()
                            .saturating_sub(icons[pagination_data.visible_range()].len());

                        view! {
                            <NoticePanel
                                presentation=NoticePanelPresentation::Overlay
                                hidden=Signal::derive(move || {
                                    filtered_icons.with(|icons| !icons.is_empty())
                                })
                            >
                                <LucideIcon icon=icondata::LuSearchX size=22 />
                                <p class="mt-2 text-xs font-semibold text-text">
                                    {move || t_string!(i18n, project_appearance.no_icons)}
                                </p>
                                <p class="mt-1 text-xs text-faint">
                                    {move || t_string!(i18n, project_appearance.no_icons_detail)}
                                </p>
                            </NoticePanel>
                            {visible_icons}
                            {(0..placeholder_count)
                                .map(|_| {
                                    view! {
                                        <div
                                            class="invisible aspect-square min-h-11"
                                            aria-hidden="true"
                                        ></div>
                                    }
                                })
                                .collect_view()}
                        }
                    }}
                </PaginatedGrid>

                <p class="mb-2 mt-4">
                    <Overline>{move || t_string!(i18n, project_appearance.color)}</Overline>
                </p>
                <p class="text-xs leading-relaxed text-faint">
                    {move || t_string!(i18n, project_appearance.color_description)}
                </p>
                <div role="group" aria-label=t_string!(i18n, project_appearance.color_group)>
                    <div class="mt-2 grid">
                        <SelectableTile
                            presentation=SelectableTilePresentation::Color
                            aria_label=t_string!(i18n, project_appearance.use_project_color)
                            title=t_string!(i18n, project_appearance.inherit_color_title)
                            selected=Signal::derive(move || {
                                draft.get().color_override().is_none()
                            })
                            on_click=Callback::new(move |()| {
                                draft
                                    .update(|appearance| {
                                        *appearance = ProjectAppearance::with_inherited_color(
                                            appearance.icon().clone(),
                                            inherited_color,
                                        );
                                    });
                            })
                        >
                            <span class="flex items-center gap-2">
                                <ProjectColorSample
                                    color=inherited_color
                                    label=t_string!(i18n, project_appearance.project_color)
                                />
                            </span>
                        </SelectableTile>
                    </div>
                    <div class="mt-2 grid grid-cols-5 gap-2">
                        {PROJECT_COLOR_OPTIONS
                            .into_iter()
                            .map(|option| {
                                let color = option.color;
                                let label = project_color_name(i18n.get_locale(), option.name);
                                view! {
                                    <SelectableTile
                                        presentation=SelectableTilePresentation::Color
                                        aria_label=label.clone()
                                        selected=Signal::derive(move || {
                                            draft.get().color_override() == Some(color)
                                        })
                                        on_click=Callback::new(move |()| {
                                            draft
                                                .update(|appearance| {
                                                    *appearance = ProjectAppearance::with_color_override(
                                                        appearance.icon().clone(),
                                                        color,
                                                    );
                                                });
                                        })
                                    >
                                        <ProjectColorSample color label=label />
                                    </SelectableTile>
                                }
                            })
                            .collect_view()}
                    </div>
                </div>
            </div>

            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>{move || t_string!(i18n, common.cancel)}</DialogCloseButton>
                <Button
                    variant=ButtonVariant::Primary
                    loading=set_profile_project_appearance.pending()
                    on_click=Callback::new(move |()| {
                        set_profile_project_appearance
                            .dispatch_local(SetProfileProjectAppearance {
                                profile_name: save_profile_name.clone(),
                                project_id: save_project_id.clone(),
                                appearance: draft.get_untracked(),
                            });
                    })
                >
                    {move || t_string!(i18n, common.save)}
                </Button>
            </DialogActions>
        </>
    }
}

fn project_icon_filter_label(locale: Locale, filter: ProjectIconFilter) -> String {
    let label = match filter {
        ProjectIconFilter::All => td_string!(locale, project_appearance.category_all),
        ProjectIconFilter::Gaming => td_string!(locale, project_appearance.category_gaming),
        ProjectIconFilter::Food => td_string!(locale, project_appearance.category_food),
        ProjectIconFilter::Animals => td_string!(locale, project_appearance.category_animals),
        ProjectIconFilter::Build => td_string!(locale, project_appearance.category_build),
    };
    label.to_owned()
}

fn project_color_name(locale: Locale, name: ProjectColorName) -> String {
    let label = match name {
        ProjectColorName::MimuxOrange => {
            td_string!(locale, project_appearance.color_mimux_orange)
        }
        ProjectColorName::Pink => td_string!(locale, project_appearance.color_pink),
        ProjectColorName::Red => td_string!(locale, project_appearance.color_red),
        ProjectColorName::Amber => td_string!(locale, project_appearance.color_amber),
        ProjectColorName::Lime => td_string!(locale, project_appearance.color_lime),
        ProjectColorName::Green => td_string!(locale, project_appearance.color_green),
        ProjectColorName::Teal => td_string!(locale, project_appearance.color_teal),
        ProjectColorName::Cyan => td_string!(locale, project_appearance.color_cyan),
        ProjectColorName::Blue => td_string!(locale, project_appearance.color_blue),
        ProjectColorName::Violet => td_string!(locale, project_appearance.color_violet),
    };
    label.to_owned()
}

fn set_profile_project_appearance_request_error_message(
    locale: Locale,
    error: &SetProfileProjectAppearanceRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => {
            set_profile_project_appearance_error_message(locale, error)
        }
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    let message = match error {
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request)
        }
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout),
        ClientApiError::Transport => td_string!(locale, errors.client.transport),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response)
        }
    };
    message.to_owned()
}
