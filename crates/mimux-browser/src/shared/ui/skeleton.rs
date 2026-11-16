//! Placeholders that hold the geometry of content still on its way, so its arrival moves nothing.

use leptos::prelude::*;

/// What a [`Skeleton`] stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkeletonShape {
    /// A line of text, as tall as its container's text and as wide as `width`.
    #[default]
    Text,
    /// A standard [`IconTile`](super::icon_tile::IconTile).
    Tile,
    /// A round control or mark, `width` across.
    Round,
}

impl SkeletonShape {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Tile => "tile",
            Self::Round => "round",
        }
    }
}

/// A shimmering placeholder hidden from assistive technology; the region it sits in announces
/// that it loads.
#[component]
pub fn Skeleton(
    #[prop(optional)] shape: SkeletonShape,
    /// A CSS length, such as `12ch`.
    #[prop(optional)]
    width: Option<&'static str>,
) -> impl IntoView {
    view! {
        <span
            class="ui-skeleton"
            data-shape=shape.as_str()
            style:width=width
            aria-hidden="true"
        ></span>
    }
}

/// A screen's frame while nothing about its content is known yet: a header and a few rows.
#[component]
pub fn SkeletonScreen() -> impl IntoView {
    view! {
        <div class="ui-skeleton-screen">
            <div class="ui-skeleton-screen-header">
                <Skeleton width="9rem" />
                <span class="ui-skeleton-screen-actions">
                    <Skeleton shape=SkeletonShape::Round width="2.75rem" />
                    <Skeleton shape=SkeletonShape::Round width="2.75rem" />
                </span>
            </div>
            <div class="ui-skeleton-screen-rows">
                {["45%", "30%", "55%", "38%"]
                    .into_iter()
                    .map(|width| {
                        view! {
                            <div class="ui-skeleton-screen-row">
                                <Skeleton shape=SkeletonShape::Tile />
                                <Skeleton width />
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </div>
    }
}
