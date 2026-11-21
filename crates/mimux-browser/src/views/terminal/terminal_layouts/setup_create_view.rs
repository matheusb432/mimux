use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_setup_error_message, use_i18n};
use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, TerminalAction,
    TerminalActionDefinition, TerminalActionIcon, TerminalActionLabel, TerminalBuiltInAction,
    TerminalKeybarConfiguration, terminal_keybar::TerminalKeybarTitle,
};

use super::api;
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            button::ButtonType,
            field_label::FieldLabel,
            icon_button::{IconButton, IconButtonVariant},
            lucide_icon::LucideIcon,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            text_input::TextInput,
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::terminal::terminal_actions::api::query::use_list_terminal_actions,
};

#[derive(Clone, Copy)]
pub(super) enum SetupKind {
    Menu,
    Keybar,
}
#[component]
pub(crate) fn TerminalKeybarCreateView() -> impl IntoView {
    view! { <SetupCreate kind=SetupKind::Keybar /> }
}
#[component]
pub(crate) fn CommandPaletteMenuCreateView() -> impl IntoView {
    view! { <SetupCreate kind=SetupKind::Menu /> }
}
#[component]
fn SetupCreate(kind: SetupKind) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let title = RwSignal::new(String::new());
    let saved = RwSignal::new(false);
    let actions = use_list_terminal_actions();
    use_unsaved_changes(move || !saved.get() && !title.get().is_empty());
    let create = Action::new_local(move |name: &String| {
        let name = name.clone();
        let client = client.clone();
        let actions = actions
            .get_untracked()
            .and_then(Result::ok)
            .map(mimux_models::TerminalActionCatalog::into_supported);
        async move {
            let result = create_setup(&client, kind, name, actions.unwrap_or_default()).await;
            match result {
                Ok(target) => {
                    saved.set(true);
                    match target {
                        CreatedSetup::Menu(id) => navigation.settings.command_palette_menu(id),
                        CreatedSetup::Keybar(id) => navigation.settings.terminal_keybar(id),
                    }
                }
                Err(error) => toasts.error(report_request_error(
                    "creating terminal setup failed",
                    i18n.get_locale_untracked(),
                    &error,
                    terminal_setup_error_message,
                )),
            }
        }
    });
    let (heading, back) = match kind {
        SetupKind::Menu => (
            t_string!(i18n, terminal_layouts.new_menu),
            Callback::new(move |()| navigation.settings.command_palette_menus()),
        ),
        SetupKind::Keybar => (
            t_string!(i18n, terminal_layouts.new_keybar),
            Callback::new(move |()| navigation.settings.terminal_keybars()),
        ),
    };
    let disabled =
        Signal::derive(move || create.pending().get() || !matches!(actions.get(), Some(Ok(_))));
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(heading, t_string!(i18n, common.back), back).with_action(
            ViewFn::from(move || {
                view! {
                    <IconButton
                        variant=IconButtonVariant::Primary
                        button_type=ButtonType::Submit
                        form_id="terminal-setup-create-form"
                        aria_label=t_string!(i18n, terminal_layouts.create)
                        test_id="terminal-setup-save"
                        disabled
                        aria_busy=create.pending()
                    >
                        <LucideIcon icon=icondata::LuSave size=18 />
                    </IconButton>
                }
            }),
        ),
    );
    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <form
                id="terminal-setup-create-form"
                on:submit=move |event| {
                    event.prevent_default();
                    create.dispatch_local(title.get_untracked());
                }
            >
                <div class="ui-form-panel">
                    <fieldset class="terminal-setup-field" disabled=move || create.pending().get()>
                        <FieldLabel
                            for_id="terminal-setup-title"
                            label=t_string!(i18n, terminal_layouts.title_field)
                        />
                        <TextInput
                            id="terminal-setup-title"
                            test_id="terminal-setup-title"
                            value=title
                            on_input=Callback::new(move |value| title.set(value))
                            placeholder=t_string!(i18n, terminal_layouts.title_field)
                            aria_label=t_string!(i18n, terminal_layouts.title_field)
                            required=true
                            max_length=64
                        />
                    </fieldset>
                </div>
            </form>
        </ScreenBody>
    }
}
pub(super) enum CreatedSetup {
    Menu(CmdPaletteMenuId),
    Keybar(mimux_models::terminal_keybar::TerminalKeybarId),
}
pub(super) async fn create_setup(
    client: &MimuxClient,
    kind: SetupKind,
    title: String,
    catalog: Vec<TerminalAction>,
) -> Result<CreatedSetup, RequestError> {
    let defaults = match kind {
        SetupKind::Menu => TerminalBuiltInAction::COMMAND_PALETTE_DEFAULTS.as_slice(),
        SetupKind::Keybar => TerminalBuiltInAction::KEYBAR_DEFAULTS.as_slice(),
    };
    let actions = defaults
        .iter()
        .map(|builtin| {
            catalog
                .iter()
                .find(|action| action.definition() == &TerminalActionDefinition::BuiltIn(*builtin))
                .map(TerminalAction::id)
                .ok_or(RequestError::InvalidResponse)
        })
        .collect::<Result<Vec<_>, _>>()?;
    match kind {
        SetupKind::Keybar => {
            let title =
                TerminalKeybarTitle::try_new(title).map_err(|_| RequestError::InvalidResponse)?;
            let configuration = TerminalKeybarConfiguration::try_new(actions)
                .map_err(|_| RequestError::InvalidResponse)?;
            api::create_keybar(client, &title, &configuration)
                .await
                .map(CreatedSetup::Keybar)
        }
        SetupKind::Menu => {
            let title =
                TerminalActionLabel::try_new(title).map_err(|_| RequestError::InvalidResponse)?;
            let id = CmdPaletteMenuId::try_new(1).map_err(|_| RequestError::InvalidResponse)?;
            let menu = CmdPaletteMenu::try_new(
                id,
                title,
                TerminalActionIcon::try_new("circle-dot".to_owned())
                    .map_err(|_| RequestError::InvalidResponse)?,
                actions
                    .into_iter()
                    .map(CmdPaletteMenuTarget::Action)
                    .collect(),
            )
            .map_err(|_| RequestError::InvalidResponse)?;
            let graph = CmdPaletteMenuGraph::try_new(id, vec![menu])
                .map_err(|_| RequestError::InvalidResponse)?;
            api::create_menu(client, &graph)
                .await
                .map(CreatedSetup::Menu)
        }
    }
}
