use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{ProjectAppearance, ProjectIcon, rgb_color::RgbColor};
use mimux_ui_contracts::test_ids;

use crate::{
    entities::project_icon_catalog::PROJECT_ICON_OPTIONS,
    shared::{
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            color_picker::ColorPicker,
            eyebrow::Eyebrow,
            icon_picker::{IconPicker, IconPickerOption},
        },
    },
    views::project_appearance::{ProjectAppearanceMark, project_icon_label},
};

/// Owns the saved and editable appearance values across editor-tab changes.
#[derive(Clone, Copy)]
pub(super) struct ProjectAppearanceEditorState {
    saved: RwSignal<ProjectAppearance>,
    draft: RwSignal<ProjectAppearance>,
}

impl ProjectAppearanceEditorState {
    pub(super) fn new(appearance: ProjectAppearance) -> Self {
        Self {
            saved: RwSignal::new(appearance.clone()),
            draft: RwSignal::new(appearance),
        }
    }

    pub(super) fn is_dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }

    pub(super) fn snapshot(self) -> ProjectAppearance {
        self.draft.get_untracked()
    }

    pub(super) fn mark_saved(self) {
        self.saved.set(self.draft.get_untracked());
    }
}

#[component]
pub(super) fn ProjectAppearanceEditor(
    project_label: String,
    state: ProjectAppearanceEditorState,
) -> impl IntoView {
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let draft = state.draft;
    let custom_color_input_id = format!("project-custom-color-{project_label}");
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

    view! {
        <ProjectAppearanceHeader project_label state draft />

        <div class="mt-4">
            <IconPicker
                options=icon_options
                selected_id=selected_icon_id
                selected_color=Signal::derive(move || Some(draft.get().color().into()))
                on_change=select_icon
                search_test_id=test_ids::PROJECT_ICON_SEARCH.value()
                option_test_id=Callback::new(|icon_id: String| {
                    test_ids::project_icon_option(&icon_id)
                })
            />
            <ColorPicker
                value=Signal::derive(move || draft.get().color_override().map(Into::into))
                fallback=Signal::derive(move || Some(draft.get().color().into()))
                input_id=custom_color_input_id
                aria_label=t_string!(i18n, project_appearance.color_group).to_owned()
                custom_color_label=t_string!(i18n, project_appearance.custom_color_input).to_owned()
                input_test_id=test_ids::PROJECT_CUSTOM_COLOR_INPUT.value().to_owned()
                on_change=Callback::new(move |color: RgbColor| {
                    draft
                        .update(|appearance| {
                            *appearance = ProjectAppearance::with_color_override(
                                appearance.icon().clone(),
                                color.into(),
                            );
                        });
                })
            />
        </div>
    }
}

#[component]
fn ProjectAppearanceHeader(
    project_label: String,
    state: ProjectAppearanceEditorState,
    draft: RwSignal<ProjectAppearance>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
                <div class="flex items-center gap-2">
                    <Eyebrow>{t_string!(i18n, project_appearance.title)}</Eyebrow>
                    <Show when=move || state.is_dirty()>
                        <Badge tone=BadgeTone::Accent>
                            {t_string!(i18n, project_detail.unsaved)}
                        </Badge>
                    </Show>
                </div>
                <p class="mt-1 text-xs leading-relaxed text-dim">
                    {t_string!(i18n, project_appearance.description)}
                </p>
            </div>
            <div class="flex min-w-0 flex-none items-center gap-2 rounded-xl border border-line bg-surface px-2.5 py-2">
                {move || {
                    let appearance = draft.get();
                    let icon_label = project_icon_label(appearance.icon())
                        .map_or_else(
                            || t_string!(i18n, icon_picker.custom).to_owned(),
                            str::to_owned,
                        );
                    view! {
                        <ProjectAppearanceMark appearance=appearance size=20 />
                        <span class="sr-only">{icon_label}</span>
                    }
                }} <span class="max-w-24 truncate text-xs font-semibold">{project_label}</span>
            </div>
        </div>
    }
}
