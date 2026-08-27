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

/// Anchors floating interaction content without coupling it to a feature view.
#[component]
pub fn FloatingControl(children: Children, placement: FloatingControlPlacement) -> impl IntoView {
    let middle_start = matches!(
        placement,
        FloatingControlPlacement::MiddleStart | FloatingControlPlacement::MiddleStartNearEdge
    );
    let middle_start_standard = placement == FloatingControlPlacement::MiddleStart;
    let middle_start_near_edge = placement == FloatingControlPlacement::MiddleStartNearEdge;
    let middle_end = placement == FloatingControlPlacement::MiddleEnd;
    let bottom_end = placement == FloatingControlPlacement::BottomEndAboveBar;

    view! {
        <div
            class="fixed z-(--z-floating-control)"
            class:left-safe-area-left-compact-gutter=middle_start
            class:right-safe-area-right-compact-gutter=middle_end
            class=("top-2/5", middle_start || middle_end)
            class:mt-2=middle_start || middle_end
            class:translate-x-8=middle_start_standard
            class:translate-x-5=middle_start_near_edge
            class:-translate-x-8=middle_end
            class=("-translate-y-1/2", middle_start || middle_end)
            class:right-safe-area-right-gutter=bottom_end
            class:bottom-terminal-floating-control-bottom=bottom_end
        >
            {children()}
        </div>
    }
}

/// Groups compact floating actions on a raised application surface.
#[component]
pub fn FloatingToolbar(children: Children) -> impl IntoView {
    view! {
        <div class="flex items-center gap-1 rounded-xl border border-line bg-bg p-0.5 shadow-popover">
            {children()}
        </div>
    }
}
