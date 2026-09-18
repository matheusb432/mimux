use leptos::prelude::*;

/// Selects a safe-area-aware viewport anchor for a [`FloatingControl`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FloatingControlPlacement {
    /// Anchors a control above a compact action bar at the block end edge.
    BottomEndAboveBar,
}

impl FloatingControlPlacement {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::BottomEndAboveBar => {
                "right-safe-area-right-gutter bottom-terminal-floating-control-bottom"
            }
        }
    }
}

/// Anchors floating interaction content without coupling it to a feature view.
#[component]
pub fn FloatingControl(children: Children, placement: FloatingControlPlacement) -> impl IntoView {
    let class = format!("fixed z-(--z-floating-control) {}", placement.as_class());

    view! { <div class=class>{children()}</div> }
}

/// Groups compact floating actions on a raised application surface.
#[component]
pub fn FloatingToolbar(children: Children) -> impl IntoView {
    view! { <div class="ui-floating-toolbar">{children()}</div> }
}
