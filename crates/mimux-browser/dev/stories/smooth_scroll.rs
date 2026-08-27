use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{preview::ComponentPreview, xterm_preview::XtermSmoothScrollExperiment};

#[variant]
fn duration_comparison() -> AnyView {
    view! {
        <ComponentPreview>
            <XtermSmoothScrollExperiment />
        </ComponentPreview>
    }
    .into_any()
}

#[story(id = "xterm-smooth-scroll", name = "xterm Smooth Scroll")]
const XTERM_SMOOTH_SCROLL: () = &[duration_comparison];
