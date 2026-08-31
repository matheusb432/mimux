//! Browser lifecycle and input handling for one mounted terminal renderer.

mod terminal_backspace_repeat;
mod terminal_touch_interaction;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use leptos_use::{UseEventListenerOptions, use_event_listener_with_options};
use mimux_i18n::use_i18n;
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;
use send_wrapper::SendWrapper;
use terminal_backspace_repeat::use_terminal_backspace_repeat;
use terminal_touch_interaction::use_terminal_touch_interaction;

use super::{
    terminal_model::{
        terminal_tabs::{step_open_terminal_project, step_project_session, visible_tabs},
        terminal_touch_gesture::{
            TerminalTouchNavigation,
            TerminalTouchNavigation::{Project, ProjectSession},
        },
    },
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
    app::application_navigation::use_app_navigation,
    entities::{
        profiles::api::query::use_get_active_profile,
        projects::{api::query::use_list_projects, enabled_projects},
        terminal_settings::{
            terminal_settings_storage::TerminalSettingsContext, terminal_theme_palette::colors_for,
        },
    },
    shared::{error::log_error, toast::toast_context::ToastContext},
    views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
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
    session_name: SessionName,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    on_missing: Callback<SessionName>,
) -> impl IntoView {
    let terminal_host = NodeRef::<leptos::html::Div>::new();
    let terminal_session_name = session_name.to_string();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    use_terminal_backspace_repeat(generation);
    use_terminal_touch_interaction(terminal_host, generation, use_terminal_touch_navigation());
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
            class="order-2 flex-1 min-h-0 overflow-hidden touch-none"
            on:focusin=move |_| terminal_sessions_ctx.set_input_focused_for(generation, true)
            on:focusout=move |_| terminal_sessions_ctx.set_input_focused_for(generation, false)
        ></div>
    }
}

fn use_terminal_touch_navigation() -> Callback<TerminalTouchNavigation, bool> {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let app_navigation = use_app_navigation();
    let active_profile_resource = use_get_active_profile();
    let projects_resource = use_list_projects();
    let available_terminal_sessions = expect_context::<AvailableTerminalSessionsContext>();
    let profile_tabs = expect_context::<super::profile_terminal_tabs::ProfileTerminalTabsContext>();
    Callback::new(move |navigation: TerminalTouchNavigation| {
        let Some(active) = terminal_sessions_ctx.active_terminal.get_untracked() else {
            return false;
        };
        let active_profile = active_profile_resource
            .get_untracked()
            .and_then(Result::ok)
            .flatten();
        let profile_projects = active_profile.as_ref().map(mimux_models::Profile::projects);
        let projects = enabled_projects(
            projects_resource
                .get_untracked()
                .and_then(Result::ok)
                .unwrap_or_default(),
        );
        let available_session_names = available_terminal_sessions
            .session_names_untracked()
            .and_then(Result::ok)
            .unwrap_or_default();
        let profile_tabs_snapshot = profile_tabs.tabs_untracked();
        let project_selections = profile_tabs.project_selections_untracked();
        let next = terminal_sessions_ctx
            .sessions
            .with_untracked(|sessions| match navigation {
                Project(direction) => {
                    let tabs = visible_tabs(
                        profile_projects,
                        profile_tabs_snapshot.as_ref(),
                        Some(&project_selections),
                        &projects,
                        &available_session_names,
                        &sessions.names(),
                    );
                    step_open_terminal_project(&tabs, &active, direction)
                }
                ProjectSession(direction) => step_project_session(
                    profile_tabs_snapshot.as_ref(),
                    &projects,
                    &available_session_names,
                    &active,
                    direction,
                ),
            });
        let Some(name) = next else {
            return false;
        };
        app_navigation.terminal.terminal(name);
        true
    })
}

async fn mount_terminal_renderer(
    lifecycle: TerminalRendererMountLifecycle,
    host_element: web_sys::HtmlDivElement,
    configuration: TerminalRendererConfig,
    session_name: SessionName,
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
    session_name: SessionName,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    on_missing: Callback<SessionName>,
) {
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let toasts = expect_context::<ToastContext>();
    let i18n = use_i18n();
    let mount_error_message =
        td_string!(i18n.get_locale_untracked(), terminal.renderer_failed).to_owned();

    Effect::new(move |_| {
        let Some(host_element) = terminal_host.get() else {
            return;
        };

        // Settings are captured for this mount; persistent renderers retain them until remount.
        let settings = terminal_settings.settings.get_untracked();
        let theme = TerminalRendererTheme::from_palette(&colors_for(settings.terminal_theme()));
        let configuration = TerminalRendererConfig::new(theme, settings.font_size());
        let session_name = session_name.clone();
        let ended_handler = Rc::new(move || on_ended.run(())) as Rc<dyn Fn()>;
        let missing_handler =
            Rc::new(move |session_name| on_missing.run(session_name)) as Rc<dyn Fn(SessionName)>;
        let registration = TerminalRuntimeRegistration::new(
            terminal_sessions_ctx,
            terminal_session_state,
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
            mount_error_message.clone(),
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
