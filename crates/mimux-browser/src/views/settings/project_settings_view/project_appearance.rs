use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, set_project_appearance_error_message, use_i18n};
use mimux_models::{ProjectAppearance, ProjectColor, ProjectIcon, ProjectId};
use mimux_ui_contracts::test_ids;

use crate::{
    entities::{
        profiles::project_appearance::{
            PROJECT_COLOR_OPTIONS, ProjectAppearanceMark, ProjectColorName, ProjectColorSample,
            project_icon_label,
        },
        project_icon_catalog::PROJECT_ICON_OPTIONS,
        projects::api::{SetProjectAppearance, use_set_project_appearance},
    },
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonVariant},
            color_input::ColorInput,
            dialog::{
                DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot,
                DialogSheet, DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            eyebrow::Overline,
            icon_picker::{IconPicker, IconPickerOption},
            lucide_icon::LucideIcon,
            selectable_tile::{SelectableTile, SelectableTilePresentation},
        },
    },
};

#[component]
pub(super) fn ProjectAppearanceDialog(
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
) -> impl IntoView {
    view! {
        <DialogRoot>
            <ProjectAppearanceDialogContent project_id=project_id.clone() appearance />
        </DialogRoot>
    }
}

#[component]
fn ProjectAppearanceDialogContent(
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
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
            <ProjectAppearanceEditor project_id=project_id.clone() draft />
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
    project_id: ProjectId,
    draft: RwSignal<ProjectAppearance>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let custom_color_input_id = format!("project-custom-color-{}", project_id.as_ref());
    let custom_color_label_id = custom_color_input_id.clone();
    let icon_options = PROJECT_ICON_OPTIONS
        .iter()
        .map(|option| IconPickerOption::new(option.id, option.label, option.data))
        .collect::<Vec<_>>();
    let selected_icon_id = Signal::derive(move || draft.get().icon().as_str().to_owned());
    let select_icon = Callback::new(move |icon_id: String| {
        let Ok(icon) = ProjectIcon::try_new(icon_id) else {
            toasts.error(t_string!(i18n, project_appearance.invalid_icon));
            return;
        };
        draft.update(|appearance| *appearance = appearance.clone().with_icon(icon));
    });
    let saved_project_id = project_id.to_string();
    let set_project_appearance = use_set_project_appearance(move |result| match result {
        Ok(()) => {
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                project_appearance.updated,
                project_id = saved_project_id.as_str()
            ));
            dialog.close();
        }
        Err(error) => {
            toasts.error(report_request_error(
                "updating project appearance failed",
                i18n.get_locale_untracked(),
                &error,
                set_project_appearance_error_message,
            ));
        }
    });
    let save_project_id = project_id.clone();

    view! {
        <>
            <div class="absolute right-4 top-4 flex min-w-0 items-center gap-2 rounded-xl border border-line bg-surface px-2.5 py-2">
                {move || {
                    let appearance = draft.get();
                    let icon_label = project_icon_label(appearance.icon())
                        .map_or_else(
                            || { t_string!(i18n, icon_picker.custom).to_owned() },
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
                <IconPicker
                    options=icon_options
                    selected_id=selected_icon_id
                    on_change=select_icon
                    search_test_id=test_ids::PROJECT_ICON_SEARCH.value()
                    option_test_id=Callback::new(|icon_id: String| {
                        test_ids::project_icon_option(&icon_id)
                    })
                />

                <p class="mb-2 mt-4">
                    <Overline>{move || t_string!(i18n, project_appearance.color)}</Overline>
                </p>
                <p class="text-xs leading-relaxed text-faint">
                    {move || t_string!(i18n, project_appearance.color_description)}
                </p>
                <div role="group" aria-label=t_string!(i18n, project_appearance.color_group)>
                    <label
                        for=custom_color_label_id
                        class="mt-2 block rounded-xl border bg-surface p-2"
                        class:border-accent=move || custom_color_selected(&draft.get())
                        class:border-line=move || !custom_color_selected(&draft.get())
                        class=("bg-accent/10", move || custom_color_selected(&draft.get()))
                    >
                        <span class="mb-2 flex items-center justify-between gap-3 px-1">
                            <span class="text-xs font-semibold text-dim">
                                {move || t_string!(i18n, project_appearance.custom_color)}
                            </span>
                            <span class="font-mono text-xs text-faint">
                                {move || draft.get().color().to_string()}
                            </span>
                        </span>
                        <ColorInput
                            id=custom_color_input_id
                            value=Signal::derive(move || draft.get().color().to_string())
                            aria_label=t_string!(i18n, project_appearance.custom_color_input)
                            test_id=test_ids::PROJECT_CUSTOM_COLOR_INPUT.value()
                            on_input=Callback::new(move |value| {
                                let Ok(color) = ProjectColor::try_new(value) else {
                                    toasts.error(t_string!(i18n, project_appearance.invalid_color));
                                    return;
                                };
                                draft
                                    .update(|appearance| {
                                        *appearance = ProjectAppearance::with_color_override(
                                            appearance.icon().clone(),
                                            color,
                                        );
                                    });
                            })
                        />
                    </label>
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
                    loading=set_project_appearance.pending()
                    on_click=Callback::new(move |()| {
                        set_project_appearance
                            .dispatch_local(SetProjectAppearance {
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

fn custom_color_selected(appearance: &ProjectAppearance) -> bool {
    appearance.color_override().is_none()
        || !PROJECT_COLOR_OPTIONS
            .iter()
            .any(|option| Some(option.color) == appearance.color_override())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_color_covers_inherited_and_non_preset_colors() {
        let icon = ProjectIcon::default();
        let inherited = ProjectAppearance::with_inherited_color(
            icon.clone(),
            ProjectColor::try_new("#123abc").unwrap(),
        );
        let custom = ProjectAppearance::with_color_override(
            icon.clone(),
            ProjectColor::try_new("#123abc").unwrap(),
        );
        let preset =
            ProjectAppearance::with_color_override(icon, ProjectColor::try_new("#39a89f").unwrap());

        assert!(custom_color_selected(&inherited));
        assert!(custom_color_selected(&custom));
        assert!(!custom_color_selected(&preset));
    }
}
