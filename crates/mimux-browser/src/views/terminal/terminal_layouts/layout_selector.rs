use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::terminal_layout::{ProjectTerminalLayout, TerminalLayoutId};

use super::api::use_terminal_layouts;
use crate::shared::ui::{
    field_label::FieldLabel,
    select::{Select, SelectOption},
};

#[component]
pub(crate) fn ProjectTerminalLayoutField(value: RwSignal<ProjectTerminalLayout>) -> impl IntoView {
    let i18n = use_i18n();
    let layouts = use_terminal_layouts();
    let options = Signal::derive(move || {
        let Some(Ok(catalog)) = layouts.get() else {
            return Vec::new();
        };
        let default_title = catalog
            .layouts()
            .iter()
            .find(|layout| layout.id() == catalog.default_layout_id())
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
    view! {
        <FieldLabel
            for_id="project-terminal-layout"
            label=t_string!(i18n, terminal_layouts.project_field)
            hint=t_string!(i18n, terminal_layouts.project_hint)
        />
        <Select
            id="project-terminal-layout"
            test_id="project-terminal-layout"
            options
            selected_value=Signal::derive(move || {
                value.get().selection().map(|id| id.to_string()).unwrap_or_default()
            })
            aria_label=t_string!(i18n, terminal_layouts.project_field)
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
    }
}
