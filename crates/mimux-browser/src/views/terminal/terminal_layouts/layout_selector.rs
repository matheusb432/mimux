use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::terminal_layout::{ProjectTerminalLayout, TerminalLayoutId};

use super::{
    api::use_terminal_layouts, layout_view::LayoutEditor, layout_workspace::LayoutWorkspace,
};
use crate::shared::ui::{
    app_bar::{AppBar, RoutedAppBarController},
    button::{Button, ButtonSize, ButtonVariant},
    dialog::{DialogBackdrop, DialogPresentation, DialogRoot},
    field_label::FieldLabel,
    select::{Select, SelectOption},
};

#[component]
pub(crate) fn ProjectTerminalLayoutField(value: RwSignal<ProjectTerminalLayout>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <TerminalLayoutField
            value
            label=t_string!(i18n, terminal_layouts.project_field).to_owned()
            inherit_profile=true
        />
    }
}

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the layout field owns selection and its contextual editor dialog together"
)]
pub(crate) fn TerminalLayoutField(
    value: RwSignal<ProjectTerminalLayout>,
    label: String,
    #[prop(optional)] inherit_profile: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let layouts = use_terminal_layouts();
    let profile = crate::views::profiles::api::query::use_get_active_profile();
    let inherited = Signal::derive(move || {
        let catalog = layouts.get()?.ok()?;
        Some(if inherit_profile {
            profile
                .get()
                .and_then(Result::ok)
                .flatten()
                .and_then(|profile| profile.terminal_layout())
                .unwrap_or(catalog.default_layout_id())
        } else {
            catalog.default_layout_id()
        })
    });
    let options = Signal::derive(move || {
        let Some(Ok(catalog)) = layouts.get() else {
            return Vec::new();
        };
        let default_title = catalog
            .layouts()
            .iter()
            .find(|layout| Some(layout.id()) == inherited.get())
            .map(|layout| layout.configuration().title().to_string())
            .unwrap_or_default();
        let mut options = vec![SelectOption::new(
            "",
            td_string!(
                i18n.get_locale(),
                terminal_layouts.inherit,
                title = default_title.as_str()
            ),
            false,
        )];
        options.extend(catalog.layouts().iter().map(|layout| {
            SelectOption::new(
                layout.id().to_string(),
                layout.configuration().title().to_string(),
                false,
            )
        }));
        options
    });
    let open = RwSignal::new(false);
    let editing = RwSignal::new(None::<TerminalLayoutId>);
    let editor_dirty = RwSignal::new(false);
    let guard = crate::shared::unsaved_changes::UnsavedChanges::expect();
    let request_close = Callback::new(move |()| {
        guard.confirm_if(
            editor_dirty.get_untracked(),
            Callback::new(move |()| {
                open.set(false);
                editor_dirty.set(false);
            }),
        );
    });
    let on_dirty = Callback::new(move |dirty| editor_dirty.set(dirty));
    let field_id = if inherit_profile {
        "project-terminal-layout"
    } else {
        "profile-terminal-layout"
    };
    view! {
        <FieldLabel for_id=field_id label=label.clone() />
        <Select
            id=field_id
            test_id=field_id
            options
            selected_value=Signal::derive(move || {
                value.get().selection().map(|id| id.to_string()).unwrap_or_default()
            })
            aria_label=label.clone()
            on_change=Callback::new(move |raw: String| {
                if raw.is_empty() {
                    value.set(ProjectTerminalLayout::default());
                } else if let Some(id) = raw
                    .parse::<i64>()
                    .ok()
                    .and_then(|id| TerminalLayoutId::try_new(id).ok())
                {
                    value.set(ProjectTerminalLayout::selected(id));
                }
            })
        />
        <div class="terminal-layout-selector-actions">
            <Button
                size=ButtonSize::Compact
                variant=ButtonVariant::Ghost
                disabled=Signal::derive(move || inherited.get().is_none())
                on_click=Callback::new(move |()| {
                    editing
                        .set(
                            value.get_untracked().selection().or_else(|| inherited.get_untracked()),
                        );
                    editor_dirty.set(false);
                    open.set(true);
                })
            >
                {t_string!(i18n, workspace.edit_layout)}
            </Button>
            <Button
                size=ButtonSize::Compact
                variant=ButtonVariant::Ghost
                on_click=Callback::new(move |()| {
                    editing.set(None);
                    editor_dirty.set(false);
                    open.set(true);
                })
            >
                {t_string!(i18n, workspace.new_layout)}
            </Button>
        </div>
        <DialogRoot open>
            <DialogBackdrop
                aria_label=label.clone()
                presentation=DialogPresentation::Expanded
                on_dismiss=Some(request_close)
            >
                <div class="workspace-layout-dialog">
                    <Show when=move || {
                        open.get()
                    }>
                        {move || match editing.get() {
                            Some(id) => {
                                view! {
                                    <LayoutWorkspace
                                        initial_layout=id
                                        on_back=request_close
                                        on_dirty
                                    />
                                }
                                    .into_any()
                            }
                            None => {
                                view! {
                                    <CreateLayout
                                        on_back=request_close
                                        on_dirty
                                        on_saved=Callback::new(move |id| {
                                            value.set(ProjectTerminalLayout::selected(id));
                                            editor_dirty.set(false);
                                            editing.set(Some(id));
                                        })
                                    />
                                }
                                    .into_any()
                            }
                        }}
                    </Show>
                </div>
            </DialogBackdrop>
        </DialogRoot>
    }
}

#[component]
fn CreateLayout(
    on_back: Callback<()>,
    on_saved: Callback<TerminalLayoutId>,
    on_dirty: Callback<bool>,
) -> impl IntoView {
    let app_bar = RoutedAppBarController::provide();
    // Reconfiguring the editor must not remount its guide and close a running tour.
    let guide = Memo::new(move |_| app_bar.guide());
    view! {
        <AppBar title=app_bar.title() guide on_back=app_bar.on_back()>
            {move || app_bar.action()}
        </AppBar>
        <LayoutEditor on_back on_saved on_dirty />
    }
}
