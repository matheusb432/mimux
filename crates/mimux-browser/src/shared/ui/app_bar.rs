use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{
    guided_tour::GuidedTour,
    header_icon_button::HeaderIconButton,
    lucide_icon::LucideIcon,
    page_title::{PageTitle, PageTitleHelp},
};

/// What every screen's app bar shows after its trailing actions, such as the application's
/// connection status; app bars that set `without_status`, as dialogs' do, leave it out.
#[derive(Clone)]
pub(crate) struct AppBarStatus(pub(crate) ViewFn);

/// Describes the state rendered by an app bar owned by a persistent route layout.
#[derive(Clone)]
pub(crate) struct RoutedAppBarConfig {
    title: Signal<String>,
    back_label: Signal<String>,
    on_back: Callback<()>,
    action: ViewFn,
    guide: Option<GuidedTour>,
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
            guide: None,
        }
    }

    #[must_use]
    pub(crate) fn with_action(mut self, action: ViewFn) -> Self {
        self.action = action;
        self
    }

    #[must_use]
    pub(crate) fn with_guide(mut self, guide: GuidedTour) -> Self {
        self.guide = Some(guide);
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

    pub(crate) fn guide(self) -> Option<GuidedTour> {
        self.config
            .with(|config| config.as_ref().and_then(|config| config.guide))
    }

    pub(crate) fn action(self) -> Option<AnyView> {
        self.config
            .with(|config| config.as_ref().map(|config| config.action.run()))
    }
}

/// Renders a title bar with optional back and trailing actions, then the provided
/// [`AppBarStatus`] unless `without_status`.
///
/// `guide` renders beside a visible title only. `node_ref` supports gestures.
#[component]
pub fn AppBar(
    #[prop(into)] title: Signal<String>,
    #[prop(optional)] title_visually_hidden: bool,
    #[prop(optional)] title_icon: Option<ViewFn>,
    #[prop(optional)] title_help: Option<PageTitleHelp>,
    #[prop(optional, into)] guide: MaybeProp<GuidedTour>,
    #[prop(optional)] on_back: Option<Callback<()>>,
    #[prop(optional, into)] back_label: Option<Signal<String>>,
    #[prop(optional, into)] back_disabled: Signal<bool>,
    #[prop(optional)] node_ref: NodeRef<html::Div>,
    #[prop(optional)] without_status: bool,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let i18n = use_i18n();
    let status = (!without_status)
        .then(use_context::<AppBarStatus>)
        .flatten();
    let back_label = back_label
        .unwrap_or_else(|| Signal::derive(move || t_string!(i18n, common.back).to_owned()));
    view! {
        <div node_ref=node_ref data-testid=test_ids::APP_BAR.value() class="ui-app-bar">
            {on_back
                .map(|cb| {
                    view! {
                        <span class="ui-app-bar-navigation">
                            <HeaderIconButton
                                test_id=test_ids::APP_BAR_NAVIGATION.value()
                                aria_label=back_label
                                disabled=back_disabled
                                on_click=Callback::new(move |()| {
                                    crate::shared::view_transition::as_back(|| cb.run(()));
                                })
                            >
                                <LucideIcon icon=icondata::LuArrowLeft size=22 />
                            </HeaderIconButton>
                        </span>
                    }
                })}
            <div class=if title_visually_hidden {
                "ui-app-bar-title-hidden"
            } else {
                "ui-app-bar-title"
            }>
                {if title_visually_hidden {
                    view! {
                        <span
                            class="ui-app-bar-accessible-title"
                            data-testid=test_ids::APP_BAR_TITLE.value()
                        >
                            {move || title.get()}
                        </span>
                    }
                        .into_any()
                } else {
                    view! {
                        <div class="ui-app-bar-heading">
                            <PageTitle
                                title
                                icon=title_icon
                                help=title_help
                                guide
                                test_id=test_ids::APP_BAR_TITLE.value()
                            />
                        </div>
                    }
                        .into_any()
                }}
            </div>
            {children.map(|c| c())}
            {status.map(|status| status.0.run())}
        </div>
    }
}
