use leptos::prelude::*;

/// Selects a safe-area-aware viewport anchor for a [`FloatingControl`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FloatingControlPlacement {
    /// Anchors a control midway down the inline start edge.
    MiddleStart,
    /// Anchors a control midway down and close to the inline start edge.
    MiddleStartNearEdge,
    /// Anchors a control midway down the inline end edge.
    MiddleEnd,
    /// Anchors a control above a compact action bar at the block end edge.
    BottomEndAboveBar,
}

impl FloatingControlPlacement {
    #[inline]
    const fn as_class(self) -> &'static str {
        match self {
            Self::MiddleStart => {
                "left-safe-area-left-compact-gutter top-2/5 mt-2 translate-x-8 -translate-y-1/2"
            }
            Self::MiddleStartNearEdge => {
                "left-safe-area-left-compact-gutter top-2/5 mt-2 translate-x-5 -translate-y-1/2"
            }
            Self::MiddleEnd => {
                "right-safe-area-right-compact-gutter top-2/5 mt-2 -translate-x-8 -translate-y-1/2"
            }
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
