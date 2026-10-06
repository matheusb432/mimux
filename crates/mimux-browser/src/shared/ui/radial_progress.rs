use leptos::prelude::*;

/// Shows determinate progress as a ring that fills clockwise from the top.
#[component]
pub(crate) fn RadialProgress(
    #[prop(into)] percent: Signal<u8>,
    #[prop(into)] label: String,
) -> impl IntoView {
    let percent = Signal::derive(move || percent.get().min(100));
    view! {
        <div
            class="ui-radial-progress"
            role="progressbar"
            aria-label=label
            aria-valuemin="0"
            aria-valuemax="100"
            aria-valuenow=move || percent.get().to_string()
        >
            <svg class="ui-radial-progress-ring" viewBox="0 0 36 36" aria-hidden="true">
                <circle class="ui-radial-progress-track" cx="18" cy="18" r="16" />
                <circle
                    class="ui-radial-progress-fill"
                    cx="18"
                    cy="18"
                    r="16"
                    pathLength="100"
                    stroke-dasharray="100"
                    stroke-dashoffset=move || (100 - percent.get()).to_string()
                />
            </svg>
            <span class="ui-radial-progress-value">{move || format!("{}%", percent.get())}</span>
        </div>
    }
}
