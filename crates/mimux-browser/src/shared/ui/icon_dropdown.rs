use leptos::prelude::*;

use super::{
    disclosure::{Disclosure, use_disclosure_with_initial, use_presence},
    icon_button::{IconButton, IconButtonShape},
    lucide_icon::LucideIcon,
};

/// Selects the available width of an icon dropdown panel.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconDropdownPresentation {
    /// Uses the containing header's width for selection controls.
    #[default]
    FullWidth,
    /// Keeps action menus compact on wider screens.
    Menu,
}

impl IconDropdownPresentation {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::FullWidth => "",
            Self::Menu => "ui-icon-dropdown-menu-compact",
        }
    }
}

/// Renders an icon-only app-bar trigger around one group of selection controls.
#[component]
pub fn IconDropdown(
    children: ChildrenFn,
    icon: icondata::Icon,
    #[prop(optional)] trigger_icon: Option<ViewFn>,
    #[prop(optional)] trigger_shape: IconButtonShape,
    #[prop(optional, into)] trigger_color: Signal<Option<mimux_models::rgb_color::RgbColor>>,
    #[prop(optional)] presentation: IconDropdownPresentation,
    #[prop(into)] aria_label: Signal<String>,
    #[prop(optional)] open_initial: bool,
    #[prop(optional)] disclosure: Option<Disclosure>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] pending: Signal<bool>,
    #[prop(optional)] dismiss_on_change: bool,
    #[prop(optional, into)] trigger_test_id: MaybeProp<String>,
) -> impl IntoView {
    let disclosure = disclosure.unwrap_or_else(|| use_disclosure_with_initial(open_initial));
    let focus_trigger_when_available = RwSignal::new(false);
    let unavailable = move || disabled.get() || pending.get();
    let menu_open = move || disclosure.is_open() && !unavailable();
    let menu_present = use_presence(menu_open);

    Effect::new(move |_| {
        if unavailable() {
            disclosure.close();
        } else if focus_trigger_when_available.get() {
            focus_trigger_when_available.set(false);
            disclosure.close_and_focus_trigger();
        }
    });

    view! {
        <div
            node_ref=disclosure.container_ref()
            class="ui-icon-dropdown"
            on:change=move |_| {
                if dismiss_on_change {
                    disclosure.close();
                    focus_trigger_when_available.set(true);
                }
            }
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <IconButton
                shape=trigger_shape
                color=trigger_color
                node_ref=disclosure.trigger_ref()
                test_id=trigger_test_id
                aria_label_signal=aria_label
                aria_expanded=Signal::derive(move || disclosure.is_open())
                aria_busy=pending
                disabled=Signal::derive(unavailable)
                on_click=Callback::new(move |()| disclosure.toggle())
            >
                <span aria-hidden="true">
                    {trigger_icon
                        .map_or_else(
                            || view! { <LucideIcon icon size=20 /> }.into_any(),
                            |trigger| trigger.run().into_any(),
                        )}
                </span>
            </IconButton>
            <Show when=move || menu_present.get()>
                <div
                    inert=move || !menu_open()
                    class=format!("ui-icon-dropdown-menu {}", presentation.as_class())
                >
                    {children()}
                </div>
            </Show>
        </div>
    }
}
