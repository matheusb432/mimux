use leptos::{html, prelude::*};

/// Selects the overflow and gutter policy of a [`ScreenBody`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ScreenBodyPresentation {
    /// Uses the general-purpose scrollable screen gutter.
    #[default]
    Standard,
    /// Uses the vertical rhythm shared by settings screens.
    Settings,
    /// Uses the gutter shared by file-list screens.
    Files,
    /// Uses the gutter shared by terminal and project pickers.
    Picker,
}

impl ScreenBodyPresentation {
    #[inline]
    const fn padding_class(self) -> &'static str {
        match self {
            Self::Standard | Self::Settings => "pt-1.5",
            Self::Files | Self::Picker => "",
        }
    }
}

/// Renders screen content with a semantic overflow and gutter policy.
#[component]
pub fn ScreenBody(
    children: Children,
    #[prop(optional)] presentation: ScreenBodyPresentation,
    #[prop(optional)] node_ref: NodeRef<html::Div>,
    #[prop(optional)] on_scroll: Option<Callback<leptos::ev::Event>>,
) -> impl IntoView {
    view! {
        <div
            node_ref=node_ref
            on:scroll=move |event| {
                if let Some(on_scroll) = on_scroll {
                    on_scroll.run(event);
                }
            }
            class=format!("ui-screen-body [&>*]:shrink-0 {}", presentation.padding_class())
        >
            {children()}
        </div>
    }
}
