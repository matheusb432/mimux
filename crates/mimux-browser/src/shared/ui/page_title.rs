use leptos::prelude::*;

use super::{
    disclosure::{use_disclosure_with_initial, use_presence},
    guided_tour::{GuidedTour, GuidedTourButton},
    lucide_icon::LucideIcon,
};

#[derive(Clone, Copy)]
pub struct PageTitleHelp {
    pub label: Signal<String>,
    pub text: Signal<String>,
}

#[component]
pub fn PageTitle(
    #[prop(into)] title: Signal<String>,
    #[prop(optional_no_strip)] icon: Option<ViewFn>,
    #[prop(optional_no_strip)] help: Option<PageTitleHelp>,
    #[prop(optional, into)] guide: MaybeProp<GuidedTour>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <div class="ui-page-title">
            {icon
                .map(|icon| {
                    view! {
                        <span class="ui-page-title-icon" aria-hidden="true">
                            {move || icon.run()}
                        </span>
                    }
                })} <div class="ui-page-title-label">
                <h1 class="ui-page-title-text" data-testid=test_id>
                    {move || title.get()}
                </h1>
                {help.map(|help| view! { <TitleHelp help /> })}
                {move || guide.get().map(|tour| view! { <GuidedTourButton tour /> })}
            </div>
        </div>
    }
}

#[component]
fn TitleHelp(help: PageTitleHelp) -> impl IntoView {
    let disclosure = use_disclosure_with_initial(false);
    let menu_open = move || disclosure.is_open();
    let menu_present = use_presence(menu_open);
    view! {
        <div
            node_ref=disclosure.container_ref()
            class="ui-page-title-help"
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <button
                node_ref=disclosure.trigger_ref()
                type="button"
                class="ui-page-title-help-trigger"
                aria-label=move || help.label.get()
                aria-expanded=move || disclosure.is_open().to_string()
                on:click=move |_| disclosure.toggle()
            >
                <LucideIcon icon=icondata::LuCircleHelp size=16 />
            </button>
            <Show when=move || menu_present.get()>
                <div inert=move || !menu_open() class="ui-page-title-help-content">
                    <p>{move || help.text.get()}</p>
                </div>
            </Show>
        </div>
    }
}
