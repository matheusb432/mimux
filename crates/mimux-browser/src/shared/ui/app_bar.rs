use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{header_icon_button::HeaderIconButton, lucide_icon::LucideIcon};

/// Describes the state rendered by an app bar owned by a persistent route layout.
#[derive(Clone)]
pub(crate) struct RoutedAppBarConfig {
    title: Signal<String>,
    back_label: Signal<String>,
    on_back: Callback<()>,
    action: ViewFn,
}

impl RoutedAppBarConfig {
    pub(crate) fn new(
        title: impl Into<Signal<String>>,
        back_label: impl Into<Signal<String>>,
        on_back: Callback<()>,
    ) -> Self {
        Self {
            title: title.into(),
            back_label: back_label.into(),
            on_back,
            action: ViewFn::default(),
        }
    }

    #[must_use]
    pub(crate) fn with_action(mut self, action: ViewFn) -> Self {
        self.action = action;
        self
    }
}

/// Updates a persistent route app bar without owning or recreating its DOM.
#[derive(Clone, Copy)]
pub(crate) struct RoutedAppBarController {
    config: RwSignal<Option<RoutedAppBarConfig>>,
}

impl RoutedAppBarController {
    pub(crate) fn provide() -> Self {
        let controller = Self {
            config: RwSignal::new(None),
        };
        provide_context(controller);
        controller
    }

    pub(crate) fn expect() -> Self {
        expect_context::<Self>()
    }

    pub(crate) fn configure(self, config: RoutedAppBarConfig) {
        self.config.set(Some(config));
    }

    pub(crate) fn title(self) -> Signal<String> {
        Signal::derive(move || {
            self.config.with(|config| {
                config
                    .as_ref()
                    .map_or_else(String::new, |config| config.title.get())
            })
        })
    }

    pub(crate) fn back_label(self) -> Signal<String> {
        Signal::derive(move || {
            self.config.with(|config| {
                config
                    .as_ref()
                    .map_or_else(String::new, |config| config.back_label.get())
            })
        })
    }

    pub(crate) fn on_back(self) -> Callback<()> {
        Callback::new(move |()| {
            let on_back = self
                .config
                .with_untracked(|config| config.as_ref().map(|config| config.on_back));
            if let Some(on_back) = on_back {
                on_back.run(());
            }
        })
    }

    pub(crate) fn action(self) -> Option<AnyView> {
        self.config
            .with(|config| config.as_ref().map(|config| config.action.run()))
    }
}

/// Renders a title bar with optional back and trailing actions.
///
/// `node_ref` supports gestures.
#[component]
pub fn AppBar(
    #[prop(into)] title: Signal<String>,
    #[prop(optional)] title_visually_hidden: bool,
    #[prop(optional)] on_back: Option<Callback<()>>,
    #[prop(optional, into)] back_label: Option<Signal<String>>,
    #[prop(optional)] node_ref: NodeRef<html::Div>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let i18n = use_i18n();
    let back_label = back_label
        .unwrap_or_else(|| Signal::derive(move || t_string!(i18n, common.back).to_owned()));
    view! {
        <div
            node_ref=node_ref
            data-testid=test_ids::APP_BAR.value()
            class="relative flex items-center gap-3 border-b border-line px-3 pb-2 pt-safe-area-top-gutter touch-pan-y select-none"
        >
            {on_back
                .map(|cb| {
                    view! {
                        <span class="-ml-2 flex-none">
                            <HeaderIconButton
                                test_id=test_ids::APP_BAR_NAVIGATION.value()
                                aria_label=back_label
                                on_click=cb
                            >
                                <LucideIcon icon=icondata::LuArrowLeft size=22 />
                            </HeaderIconButton>
                        </span>
                    }
                })}
            <span
                data-testid=test_ids::APP_BAR_TITLE.value()
                class:sr-only=title_visually_hidden
                class:flex-1=!title_visually_hidden
                class:min-w-0=!title_visually_hidden
                class:overflow-hidden=!title_visually_hidden
                class:text-ellipsis=!title_visually_hidden
                class:whitespace-nowrap=!title_visually_hidden
                class:text-base=!title_visually_hidden
                class:font-bold=!title_visually_hidden
                class:tracking-tight=!title_visually_hidden
            >
                {move || title.get()}
            </span>
            {children.map(|c| c())}
        </div>
    }
}
