const SPOTLIGHT_PADDING_PX: f64 = 6.0;
const VIEWPORT_MARGIN_PX: f64 = 12.0;
const CARD_GAP_PX: f64 = 12.0;
const CARD_WIDTH_PX_MAX: f64 = 360.0;
const CARD_HEIGHT_PX_MIN: f64 = 176.0;

/// A rectangle relative to the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GuidedTourRect {
    pub(super) left_px: f64,
    pub(super) top_px: f64,
    pub(super) width_px: f64,
    pub(super) height_px: f64,
}

impl GuidedTourRect {
    fn right_px(self) -> f64 {
        self.left_px + self.width_px
    }

    fn bottom_px(self) -> f64 {
        self.top_px + self.height_px
    }

    fn is_empty(self) -> bool {
        self.width_px <= 0.0 || self.height_px <= 0.0
    }

    fn padded_within(self, viewport: GuidedTourViewport) -> Self {
        let left_px = (self.left_px - SPOTLIGHT_PADDING_PX).max(0.0);
        let top_px = (self.top_px - SPOTLIGHT_PADDING_PX).max(0.0);
        let right_px = (self.right_px() + SPOTLIGHT_PADDING_PX).min(viewport.width_px);
        let bottom_px = (self.bottom_px() + SPOTLIGHT_PADDING_PX).min(viewport.height_px);
        Self {
            left_px,
            top_px,
            width_px: (right_px - left_px).max(0.0),
            height_px: (bottom_px - top_px).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GuidedTourViewport {
    pub(super) width_px: f64,
    pub(super) height_px: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum GuidedTourCardEdge {
    Top { top_px: f64, height_px_max: f64 },
    Bottom { bottom_px: f64, height_px_max: f64 },
    Centered { height_px_max: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GuidedTourLayout {
    pub(super) spotlight: Option<GuidedTourRect>,
    pub(super) card_left_px: f64,
    pub(super) card_width_px: f64,
    pub(super) card_edge: GuidedTourCardEdge,
}

pub(super) fn guided_tour_layout(
    target: Option<GuidedTourRect>,
    viewport: GuidedTourViewport,
) -> GuidedTourLayout {
    let card_width_px =
        (viewport.width_px - 2.0 * VIEWPORT_MARGIN_PX).clamp(0.0, CARD_WIDTH_PX_MAX);
    let card_left_px_max =
        (viewport.width_px - VIEWPORT_MARGIN_PX - card_width_px).max(VIEWPORT_MARGIN_PX);
    let height_px_max = (viewport.height_px - 2.0 * VIEWPORT_MARGIN_PX).max(0.0);
    let spotlight = target
        .filter(|target| !target.is_empty())
        .map(|target| target.padded_within(viewport))
        .filter(|spotlight| !spotlight.is_empty());
    let Some(spotlight) = spotlight else {
        return GuidedTourLayout {
            spotlight: None,
            card_left_px: ((viewport.width_px - card_width_px) / 2.0).max(0.0),
            card_width_px,
            card_edge: GuidedTourCardEdge::Centered { height_px_max },
        };
    };
    let card_left_px = (spotlight.left_px + spotlight.width_px / 2.0 - card_width_px / 2.0)
        .clamp(VIEWPORT_MARGIN_PX, card_left_px_max);
    let space_below_px =
        viewport.height_px - spotlight.bottom_px() - CARD_GAP_PX - VIEWPORT_MARGIN_PX;
    let space_above_px = spotlight.top_px - CARD_GAP_PX - VIEWPORT_MARGIN_PX;
    let card_edge = if space_below_px >= CARD_HEIGHT_PX_MIN {
        GuidedTourCardEdge::Top {
            top_px: spotlight.bottom_px() + CARD_GAP_PX,
            height_px_max: space_below_px,
        }
    } else if space_above_px >= CARD_HEIGHT_PX_MIN {
        GuidedTourCardEdge::Bottom {
            bottom_px: viewport.height_px - spotlight.top_px + CARD_GAP_PX,
            height_px_max: space_above_px,
        }
    } else {
        GuidedTourCardEdge::Bottom {
            bottom_px: VIEWPORT_MARGIN_PX,
            height_px_max,
        }
    };
    GuidedTourLayout {
        spotlight: Some(spotlight),
        card_left_px,
        card_width_px,
        card_edge,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: GuidedTourViewport = GuidedTourViewport {
        width_px: 390.0,
        height_px: 844.0,
    };

    fn rect(left_px: f64, top_px: f64, width_px: f64, height_px: f64) -> GuidedTourRect {
        GuidedTourRect {
            left_px,
            top_px,
            width_px,
            height_px,
        }
    }

    #[test]
    fn missing_hidden_or_offscreen_targets_center_the_card_without_a_spotlight() {
        for target in [
            None,
            Some(rect(20.0, 40.0, 0.0, 0.0)),
            Some(rect(420.0, 40.0, 30.0, 30.0)),
        ] {
            assert_eq!(
                guided_tour_layout(target, PHONE),
                GuidedTourLayout {
                    spotlight: None,
                    card_left_px: 15.0,
                    card_width_px: 360.0,
                    card_edge: GuidedTourCardEdge::Centered {
                        height_px_max: 820.0
                    },
                }
            );
        }
    }

    #[test]
    fn a_target_near_the_top_places_the_card_below_its_padded_spotlight() {
        assert_eq!(
            guided_tour_layout(Some(rect(300.0, 8.0, 44.0, 44.0)), PHONE),
            GuidedTourLayout {
                spotlight: Some(rect(294.0, 2.0, 56.0, 56.0)),
                card_left_px: 18.0,
                card_width_px: 360.0,
                card_edge: GuidedTourCardEdge::Top {
                    top_px: 70.0,
                    height_px_max: 762.0,
                },
            }
        );
    }

    #[test]
    fn a_target_near_the_bottom_places_the_card_above_it() {
        assert_eq!(
            guided_tour_layout(Some(rect(0.0, 790.0, 390.0, 48.0)), PHONE).card_edge,
            GuidedTourCardEdge::Bottom {
                bottom_px: 72.0,
                height_px_max: 760.0,
            }
        );
    }

    #[test]
    fn a_target_filling_the_viewport_docks_the_card_over_it() {
        assert_eq!(
            guided_tour_layout(Some(rect(0.0, 60.0, 390.0, 700.0)), PHONE).card_edge,
            GuidedTourCardEdge::Bottom {
                bottom_px: 12.0,
                height_px_max: 820.0,
            }
        );
    }

    #[test]
    fn narrow_viewports_shrink_the_card_and_keep_it_on_screen() {
        let viewport = GuidedTourViewport {
            width_px: 300.0,
            height_px: 600.0,
        };

        assert_eq!(
            guided_tour_layout(Some(rect(-40.0, 100.0, 60.0, 40.0)), viewport),
            GuidedTourLayout {
                spotlight: Some(rect(0.0, 94.0, 26.0, 52.0)),
                card_left_px: 12.0,
                card_width_px: 276.0,
                card_edge: GuidedTourCardEdge::Top {
                    top_px: 158.0,
                    height_px_max: 430.0,
                },
            }
        );
    }
}
