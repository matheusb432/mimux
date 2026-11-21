//! The Tools section: the layout each tool shows in every project while it is in front of a tab.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_setup_error_message, use_i18n};
use mimux_models::{terminal_activity::TerminalTool, terminal_layout::TerminalLayoutId};

use super::super::api;
use crate::shared::{
    grpc::report_request_error,
    toast::toast_context::ToastContext,
    ui::{
        dialog::{DialogModal, use_dialog_control},
        field_label::FieldLabel,
        icon_button::IconButton,
        lucide_icon::LucideIcon,
        note::Note,
        select::{Select, SelectOption},
    },
};

const TOOL_LAYOUTS_TRIGGER: &str = "layout-workspace-tools";

#[component]
pub(super) fn ToolLayouts() -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    view! {
        <IconButton
            aria_label=t_string!(i18n, terminal_layouts.tools)
            test_id=TOOL_LAYOUTS_TRIGGER
            on_click=Callback::new(move |()| {
                dialog.open_from_trigger(TOOL_LAYOUTS_TRIGGER.to_owned());
            })
        >
            <LucideIcon icon=icondata::LuWrench size=20 />
        </IconButton>
        <DialogModal
            title=t_string!(i18n, terminal_layouts.tools)
            description=t_string!(i18n, terminal_layouts.tools_hint)
            close_label=t_string!(i18n, common.close)
        >
            <div class="layout-workspace-tools">
                {TerminalTool::ALL
                    .into_iter()
                    .map(|tool| view! { <ToolLayoutField tool /> })
                    .collect_view()}
            </div>
            <Note>{t_string!(i18n, terminal_layouts.tools_keys_hint)}</Note>
        </DialogModal>
    }
}

#[component]
fn ToolLayoutField(tool: TerminalTool) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let catalog = api::use_terminal_layouts();
    let save = Action::new_local(move |layout: &Option<TerminalLayoutId>| {
        let client = client.clone();
        let layout = *layout;
        async move {
            if let Err(error) = api::set_tool_layout(&client, tool, layout).await {
                toasts.error(report_request_error(
                    "saving a tool's terminal layout failed",
                    i18n.get_locale_untracked(),
                    &error,
                    terminal_setup_error_message,
                ));
            }
        }
    });
    let options = Signal::derive(move || {
        let Some(Ok(catalog)) = catalog.get() else {
            return Vec::new();
        };
        let mut options = vec![SelectOption::new(
            "",
            t_string!(i18n, terminal_layouts.tool_layout_none),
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
    let selected_value = Signal::derive(move || {
        catalog
            .get()
            .and_then(Result::ok)
            .and_then(|catalog| catalog.tool_layout_id(tool))
            .map_or_default(|id| id.to_string())
    });
    let field_id = format!("{}-terminal-layout", tool.as_str());
    let label = Signal::derive(move || {
        td_string!(
            i18n.get_locale(),
            terminal_layouts.tool_field,
            tool = tool.as_str()
        )
        .to_owned()
    });
    view! {
        <div class="layout-workspace-tool">
            <FieldLabel for_id=field_id.clone() label=label />
            <Select
                id=field_id.clone()
                test_id=field_id
                options
                selected_value
                aria_label=label
                disabled=Signal::derive(move || {
                    save.pending().get() || catalog.get().is_none_or(|catalog| catalog.is_err())
                })
                on_change=Callback::new(move |raw: String| {
                    let layout = raw
                        .parse::<i64>()
                        .ok()
                        .and_then(|id| TerminalLayoutId::try_new(id).ok());
                    if layout.is_some() || raw.is_empty() {
                        save.dispatch_local(layout);
                    }
                })
            />
        </div>
    }
}
