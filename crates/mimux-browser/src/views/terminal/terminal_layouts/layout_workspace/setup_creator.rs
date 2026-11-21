use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_setup_error_message, use_i18n};

use super::{
    super::setup_create_view::{CreatedSetup, SetupKind, create_setup},
    Section, Setup,
};
use crate::{
    shared::{
        grpc::report_request_error,
        ui::{
            button::{Button, ButtonType, ButtonVariant},
            field_label::FieldLabel,
            text_input::TextInput,
        },
    },
    views::terminal::terminal_actions::api::query::use_list_terminal_actions,
};

#[component]
pub(super) fn SetupCreator(section: Signal<Section>, on_created: Callback<Setup>) -> impl IntoView {
    let i18n = use_i18n();
    let open = RwSignal::new(false);
    let title = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let client = expect_context::<MimuxClient>();
    let actions = use_list_terminal_actions();
    let create = Action::new_local(move |name: &String| {
        let name = name.clone();
        let client = client.clone();
        let kind = if section.get_untracked() == Section::Menu {
            SetupKind::Menu
        } else {
            SetupKind::Keybar
        };
        let actions = actions
            .get_untracked()
            .and_then(Result::ok)
            .map_or_default(mimux_models::TerminalActionCatalog::into_supported);
        async move {
            match create_setup(&client, kind, name, actions).await {
                Ok(created) => {
                    title.set(String::new());
                    error.set(None);
                    open.set(false);
                    on_created.run(match created {
                        CreatedSetup::Menu(id) => Setup::Menu(id),
                        CreatedSetup::Keybar(id) => Setup::Keybar(id),
                    });
                }
                Err(cause) => error.set(Some(report_request_error(
                    "creating shared setup",
                    i18n.get_locale_untracked(),
                    &cause,
                    terminal_setup_error_message,
                ))),
            }
        }
    });
    view! {
        <Button
            variant=ButtonVariant::Ghost
            on_click=Callback::new(move |()| open.update(bool::toggle))
        >
            {move || {
                if section.get() == Section::Menu {
                    t_string!(i18n, terminal_layouts.new_menu)
                } else {
                    t_string!(i18n, terminal_layouts.new_keybar)
                }
            }}
        </Button>
        <Show when=move || open.get()>
            <form
                class="layout-workspace-setup-create-fields"
                on:submit=move |event| {
                    event.prevent_default();
                    if !create.pending().get_untracked() {
                        create.dispatch_local(title.get_untracked());
                    }
                }
            >
                <FieldLabel
                    for_id="workspace-new-setup-title"
                    label=t_string!(i18n, terminal_layouts.title_field)
                />
                <TextInput
                    id="workspace-new-setup-title"
                    placeholder=t_string!(i18n, terminal_layouts.title_field)
                    aria_label=t_string!(i18n, terminal_layouts.title_field)
                    value=title
                    on_input=Callback::new(move |value| title.set(value))
                    required=true
                    max_length=64
                    disabled=create.pending()
                />
                <Button
                    button_type=ButtonType::Submit
                    disabled=Signal::derive(move || {
                        create.pending().get() || !matches!(actions.get(), Some(Ok(_)))
                    })
                >
                    {t_string!(i18n, terminal_layouts.create)}
                </Button>
                {move || {
                    error
                        .get()
                        .map(|message| {
                            view! {
                                <p role="alert" class="layout-workspace-setup-create-error">
                                    {message}
                                </p>
                            }
                        })
                }}
            </form>
        </Show>
    }
}
