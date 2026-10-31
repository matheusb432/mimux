use leptos::prelude::*;
use leptos_use_timeout_fn::{UseTimeoutFnReturn, use_timeout_fn};

const LOADING_PING_DELAY_MILLISECONDS: f64 = 150.0;

/// Shows pending feedback after 150 ms, retaining optional idle content until then.
#[component]
pub(crate) fn LoadingPing(
    #[prop(default = true.into(), into)] active: Signal<bool>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional)] class: &'static str,
    #[prop(optional)] inherit_color: bool,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let elapsed = RwSignal::new(false);
    let UseTimeoutFnReturn { start, stop, .. } =
        use_timeout_fn(move |()| elapsed.set(true), LOADING_PING_DELAY_MILLISECONDS);
    Effect::new(move |_| {
        let active = active.get();
        stop();
        elapsed.set(false);
        if active {
            start(());
        }
    });
    let visible = move || active.get() && elapsed.get();
    let label = StoredValue::new(label);
    let test_id = StoredValue::new(test_id);

    view! {
        {children
            .map(|children| {
                view! { <span class:ui-loading-ping-idle-hidden=visible>{children()}</span> }
            })}
        <Show when=visible>
            <span
                class=class
                data-testid=test_id.get_value()
                role=label.with_value(|label| label.is_some().then_some("status"))
            >
                <span
                    class="ui-loading-ping"
                    class:ui-loading-ping-accent=!inherit_color
                    aria-hidden="true"
                >
                    <span class="ui-loading-ping-pulse"></span>
                    <span class="ui-loading-ping-dot"></span>
                </span>
                {label
                    .get_value()
                    .map(|label| view! { <span class="ui-accessible-label">{label}</span> })}
            </span>
        </Show>
    }
}
