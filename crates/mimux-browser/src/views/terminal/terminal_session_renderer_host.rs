//! Browser lifecycle and input handling for one mounted terminal renderer.

mod terminal_touch_interaction;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use leptos_use_event_listener::{UseEventListenerOptions, use_event_listener_with_options};
use mimux_i18n::use_i18n;
use mimux_models::HostSession;
use mimux_ui_contracts::test_ids;
use send_wrapper::SendWrapper;
use terminal_touch_interaction::use_terminal_touch_interaction;

use super::{
    terminal_model::terminal_tabs::TerminalTabDirection,
    terminal_navigation::TerminalNavigation,
    terminal_runtime::{
        terminal_renderer::terminal_renderer_contract::{
            TerminalRendererConfig, TerminalRendererTheme,
        },
        terminal_session_runtime::{
            TerminalRuntimeRegistration, await_terminal_font, mount_terminal_session,
        },
    },
    terminal_session_state::TerminalSessionState,
    terminal_state::{SessionGeneration, TerminalSessionsContext},
};
use crate::{
    shared::{error::log_error, toast::toast_context::ToastContext},
    views::terminal::terminal_settings::{
        terminal_settings_storage::TerminalSettingsContext, terminal_theme_palette::colors_for,
    },
};

type TerminalRendererTeardown = Box<dyn FnOnce()>;

#[derive(Clone)]
struct TerminalRendererMountLifecycle {
    alive: Rc<Cell<bool>>,
    teardown: Rc<RefCell<Option<TerminalRendererTeardown>>>,
}

impl TerminalRendererMountLifecycle {
    fn new() -> Self {
        Self {
            alive: Rc::new(Cell::new(true)),
            teardown: Rc::new(RefCell::new(None)),
        }
    }

    fn is_alive(&self) -> bool {
        self.alive.get()
    }

    fn install(&self, teardown: TerminalRendererTeardown) {
        if !self.is_alive() {
            teardown();
            return;
        }
        let previous = self.teardown.borrow_mut().replace(teardown);
        assert!(
            previous.is_none(),
            "terminal renderer teardown installed twice"
        );
    }

    fn dispose(&self) {
        if !self.alive.replace(false) {
            return;
        }
        if let Some(teardown) = self.teardown.borrow_mut().take() {
            teardown();
        }
    }
}

/// Mounts one xterm renderer and owns its browser events and teardown.
#[component]
pub(in crate::views::terminal) fn TerminalSessionRendererHost(
    session_name: HostSession,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    on_missing: Callback<HostSession>,
) -> impl IntoView {
    let terminal_host = NodeRef::<leptos::html::Div>::new();
    let terminal_session_name = session_name.to_string();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    use_terminal_touch_interaction(terminal_host, generation, use_terminal_session_navigation());
    synchronize_terminal_session_mount(
        terminal_host,
        session_name,
        generation,
        on_ended,
        on_missing,
    );

    let block_mouse_input = |event: web_sys::MouseEvent| {
        event.prevent_default();
        event.stop_propagation();
    };
    let capture = UseEventListenerOptions::default().capture(true);
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::mousedown,
        block_mouse_input,
        capture,
    );
    let _ = use_event_listener_with_options(
        terminal_host,
        leptos::ev::contextmenu,
        block_mouse_input,
        capture,
    );
    view! {
        <div
            node_ref=terminal_host
            data-testid=test_ids::TERMINAL_HOST.value()
            data-terminal-session=terminal_session_name
            data-terminal-active=move || {
                terminal_sessions_ctx.is_generation_active(generation).to_string()
            }
            class="terminal-renderer-host"
            on:focusin=move |_| terminal_sessions_ctx.set_input_focused_for(generation, true)
            on:focusout=move |_| terminal_sessions_ctx.set_input_focused_for(generation, false)
        ></div>
    }
}

fn use_terminal_session_navigation() -> Callback<TerminalTabDirection, Option<HostSession>> {
    let navigation = expect_context::<TerminalNavigation>();
    Callback::new(move |direction| untrack(|| navigation.target(direction)))
}

async fn mount_terminal_renderer(
    lifecycle: TerminalRendererMountLifecycle,
    host_element: web_sys::HtmlDivElement,
    configuration: TerminalRendererConfig,
    session_name: HostSession,
    registration: TerminalRuntimeRegistration,
    toasts: ToastContext,
    mount_error_message: String,
) {
    await_terminal_font(&configuration).await;
    if !lifecycle.is_alive() {
        return;
    }
    let teardown =
        match mount_terminal_session(&host_element, &configuration, &session_name, registration) {
            Ok(teardown) => teardown,
            Err(error) => {
                log_error("terminal renderer mount failed", error);
                toasts.error(mount_error_message);
                return;
            }
        };
    lifecycle.install(teardown);
}

fn synchronize_terminal_session_mount(
    terminal_host: NodeRef<leptos::html::Div>,
    session_name: HostSession,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    on_missing: Callback<HostSession>,
) {
    let client = expect_context::<mimux_client::MimuxClient>();
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let bandwidth_preference = expect_context::<
        crate::views::settings::terminal_bandwidth_preference::TerminalBandwidthPreference,
    >();
    let toasts = expect_context::<ToastContext>();
    let i18n = use_i18n();
    let mount_error_message =
        td_string!(i18n.get_locale_untracked(), terminal.renderer_failed).to_owned();
    // Settings are captured for this mount; persistent renderers retain them until remount.
    let (font_size, terminal_theme) = terminal_settings
        .settings
        .with_untracked(|settings| (settings.font_size(), settings.terminal_theme()));

    Effect::new(move |_| {
        let Some(host_element) = terminal_host.get() else {
            return;
        };

        let theme = TerminalRendererTheme::from_palette(&colors_for(terminal_theme));
        let configuration = TerminalRendererConfig::new(theme, font_size);
        let session_name = session_name.clone();
        let ended_handler = Rc::new(move || on_ended.run(())) as Rc<dyn Fn()>;
        let missing_handler =
            Rc::new(move |session_name| on_missing.run(session_name)) as Rc<dyn Fn(HostSession)>;
        let registration = TerminalRuntimeRegistration::new(
            client.clone(),
            terminal_sessions_ctx,
            terminal_session_state,
            bandwidth_preference.mode,
            generation,
            ended_handler,
            missing_handler,
        );
        let lifecycle = TerminalRendererMountLifecycle::new();
        let mount_error_message = mount_error_message.clone();

        on_cleanup({
            // SendWrapper satisfies cleanup bounds for values confined to the WASM thread.
            let lifecycle = SendWrapper::new(lifecycle.clone());
            move || lifecycle.dispose()
        });

        spawn_local(mount_terminal_renderer(
            lifecycle,
            host_element,
            configuration,
            session_name,
            registration,
            toasts,
            mount_error_message,
        ));
    });
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::TerminalRendererMountLifecycle;

    #[test]
    fn dispose_executes_teardown_once() {
        let lifecycle = TerminalRendererMountLifecycle::new();
        let teardown_count = Rc::new(Cell::new(0));
        let teardown_count_for_callback = Rc::clone(&teardown_count);
        lifecycle.install(Box::new(move || {
            teardown_count_for_callback.set(teardown_count_for_callback.get() + 1);
        }));

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);
    }

    #[test]
    fn install_after_dispose_executes_teardown_once() {
        let lifecycle = TerminalRendererMountLifecycle::new();
        lifecycle.dispose();

        let teardown_count = Rc::new(Cell::new(0));
        let teardown_count_for_callback = Rc::clone(&teardown_count);
        lifecycle.install(Box::new(move || {
            teardown_count_for_callback.set(teardown_count_for_callback.get() + 1);
        }));
        assert_eq!(teardown_count.get(), 1);

        lifecycle.dispose();
        assert_eq!(teardown_count.get(), 1);
    }
}
