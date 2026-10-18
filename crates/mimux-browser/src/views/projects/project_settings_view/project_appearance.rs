use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    ProjectAppearance, ProjectIcon, ProjectMuxSessionName, ProjectName, SessionName,
    project::terminal_tab_title::ProjectTerminalTabTitle, rgb_color::RgbColor,
};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::{
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            color_picker::ColorPicker,
            eyebrow::Eyebrow,
            icon_picker::{IconPicker, IconPickerOption},
            select::{Select, SelectOption},
            tab_rail::{TabRail, TabRailItem, TabRailPresentation},
        },
    },
    views::projects::{
        project_appearance::{ProjectAppearanceMark, project_icon_label},
        project_icon_catalog::PROJECT_ICON_OPTIONS,
        project_terminal_tab_title::ProjectTerminalTabTitleContent,
    },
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
    project_name: ProjectName,
    session_name: ProjectMuxSessionName,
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

        <ProjectTerminalTabTitleEditor state project_name session_name />

        <div class="project-appearance-controls">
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
                                )
                                .with_terminal_tab_title(appearance.terminal_tab_title());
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
    let icon = Memo::new(move |_| draft.with(|appearance| appearance.icon().clone()));

    view! {
        <div class="project-appearance-heading">
            <div class="project-appearance-heading-copy">
                <div class="project-appearance-title">
                    <Eyebrow>{t_string!(i18n, project_appearance.title)}</Eyebrow>
                    <Show when=move || state.is_dirty()>
                        <Badge tone=BadgeTone::Accent>
                            {t_string!(i18n, project_detail.unsaved)}
                        </Badge>
                    </Show>
                </div>
                <p class="project-appearance-hint">
                    {t_string!(i18n, project_appearance.description)}
                </p>
            </div>
            <div class="project-appearance-summary">
                <ProjectAppearanceMark appearance=draft size=20 />
                <span class="project-appearance-summary-label">
                    {move || {
                        project_icon_label(&icon.get())
                            .map_or_else(
                                || t_string!(i18n, icon_picker.custom).to_owned(),
                                str::to_owned,
                            )
                    }}
                </span>
                <span class="project-appearance-summary-name">{project_label}</span>
            </div>
        </div>
    }
}

#[component]
fn ProjectTerminalTabTitleEditor(
    state: ProjectAppearanceEditorState,
    project_name: ProjectName,
    session_name: ProjectMuxSessionName,
) -> impl IntoView {
    let i18n = use_i18n();
    let draft = state.draft;
    let options = Signal::derive(move || {
        [
            (
                ProjectTerminalTabTitle::IconSessionName,
                t_string!(i18n, project_appearance.tab_icon_session_name),
            ),
            (
                ProjectTerminalTabTitle::IconProjectName,
                t_string!(i18n, project_appearance.tab_icon_project_name),
            ),
            (
                ProjectTerminalTabTitle::SessionName,
                t_string!(i18n, project_appearance.tab_session_name),
            ),
            (
                ProjectTerminalTabTitle::ProjectName,
                t_string!(i18n, project_appearance.tab_project_name),
            ),
            (
                ProjectTerminalTabTitle::Icon,
                t_string!(i18n, project_appearance.tab_icon),
            ),
        ]
        .into_iter()
        .map(|(title, label)| SelectOption::new(title.as_str(), label, false))
        .collect()
    });
    view! {
        <div class="project-terminal-title-field">
            <label for="project-terminal-tab-title" class="project-terminal-title-label">
                {t_string!(i18n, project_appearance.terminal_tab_title)}
            </label>
            <Select
                id="project-terminal-tab-title"
                options
                selected_value=Signal::derive(move || {
                    draft.get().terminal_tab_title().as_str().to_owned()
                })
                aria_label=Signal::derive(move || {
                    t_string!(i18n, project_appearance.terminal_tab_title).to_owned()
                })
                on_change=Callback::new(move |value: String| {
                    if let Ok(title) = ProjectTerminalTabTitle::try_from(value.as_str()) {
                        draft
                            .update(|appearance| {
                                *appearance = appearance.clone().with_terminal_tab_title(title);
                            });
                    }
                })
            />
            <p class="project-terminal-title-hint">
                {t_string!(i18n, project_appearance.tab_preview)}
            </p>
            <TabRail
                presentation=TabRailPresentation::Embedded
                aria_label=t_string!(i18n, project_appearance.tab_preview).to_owned()
            >
                <TabRailItem active=true available=true>
                    <span class="ui-tab-rail-item-trigger">
                        <ProjectTerminalTabTitleContent
                            appearance=draft
                            project_name
                            session_name=mimux_models::HostSession::local(
                                SessionName::from(session_name),
                            )
                        />
                    </span>
                </TabRailItem>
            </TabRail>
        </div>
    }
}
