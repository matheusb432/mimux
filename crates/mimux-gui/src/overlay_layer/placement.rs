//! Where a panel opens beside its anchor: on its preferred side, or the opposite one once it does
//! not fit there and the opposite side has more room; shifted along the other axis to stay inside
//! the layer; and no taller than the room it got, so its body scrolls.

/// How far a panel keeps from the layer's edges.
pub(crate) const EDGE_MARGIN_PX: f32 = 6.0;
/// How far a panel keeps from its anchor.
pub(crate) const ANCHOR_GAP_PX: f32 = 4.0;

/// A rectangle in the layer, in logical pixels from its top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LayerRect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl LayerRect {
    const fn right(self) -> f32 {
        self.x + self.width
    }

    const fn bottom(self) -> f32 {
        self.y + self.height
    }
}

/// The side of its anchor a panel opens on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PanelSide {
    Below,
    Above,
    Right,
    Left,
}

impl PanelSide {
    const fn opposite(self) -> Self {
        match self {
            Self::Below => Self::Above,
            Self::Above => Self::Below,
            Self::Right => Self::Left,
            Self::Left => Self::Right,
        }
    }

    const fn is_vertical(self) -> bool {
        matches!(self, Self::Below | Self::Above)
    }
}

/// A panel's least and natural sizes, as GTK measures them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PanelSize {
    pub(crate) width_min: f32,
    pub(crate) width: f32,
    pub(crate) height_min: f32,
    pub(crate) height: f32,
}

/// What a panel's place depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PanelRequest {
    /// The layer's width and height.
    pub(crate) layer: (f32, f32),
    pub(crate) anchor: LayerRect,
    /// The side the panel prefers.
    pub(crate) side: PanelSide,
    /// Where the panel starts along the side, such as the pointer's x below a tab; the anchor's
    /// own start without one.
    pub(crate) along: Option<f32>,
    pub(crate) size: PanelSize,
}

/// Where the panel goes in the layer.
pub(crate) fn place_panel(request: PanelRequest) -> LayerRect {
    if request.side.is_vertical() {
        place_vertically(request)
    } else {
        place_horizontally(request)
    }
}

/// Above or below the anchor: the side with room for the panel's height, cut to that side's room
/// when neither has it, and starting at `along`, shifted to stay inside the layer.
fn place_vertically(request: PanelRequest) -> LayerRect {
    let PanelRequest {
        layer: (layer_width, layer_height),
        anchor,
        side,
        along,
        size,
    } = request;
    let room = |side| match side {
        PanelSide::Above => anchor.y - ANCHOR_GAP_PX - EDGE_MARGIN_PX,
        _ => layer_height - EDGE_MARGIN_PX - anchor.bottom() - ANCHOR_GAP_PX,
    };
    let side = chosen_side(side, size.height, room);
    let height = fitted(size.height, size.height_min, room(side));
    let width = fitted(
        size.width,
        size.width_min,
        layer_width - 2.0 * EDGE_MARGIN_PX,
    );
    let y = if side == PanelSide::Above {
        anchor.y - ANCHOR_GAP_PX - height
    } else {
        anchor.bottom() + ANCHOR_GAP_PX
    };
    LayerRect {
        x: shifted(along.unwrap_or(anchor.x), width, layer_width),
        y,
        width,
        height,
    }
}

/// Beside the anchor: the side with room for the panel's width, narrowed toward its least width
/// when neither has it, then shifted inside the layer; starting at `along` vertically, shifted to
/// stay inside the layer and no taller than the layer allows.
fn place_horizontally(request: PanelRequest) -> LayerRect {
    let PanelRequest {
        layer: (layer_width, layer_height),
        anchor,
        side,
        along,
        size,
    } = request;
    let room = |side| match side {
        PanelSide::Left => anchor.x - ANCHOR_GAP_PX - EDGE_MARGIN_PX,
        _ => layer_width - EDGE_MARGIN_PX - anchor.right() - ANCHOR_GAP_PX,
    };
    let side = chosen_side(side, size.width, room);
    let width = fitted(size.width, size.width_min, room(side));
    let x = if side == PanelSide::Left {
        anchor.x - ANCHOR_GAP_PX - width
    } else {
        anchor.right() + ANCHOR_GAP_PX
    };
    let height = fitted(
        size.height,
        size.height_min,
        layer_height - 2.0 * EDGE_MARGIN_PX,
    );
    LayerRect {
        x: shifted(x, width, layer_width),
        y: shifted(along.unwrap_or(anchor.y), height, layer_height),
        width,
        height,
    }
}

/// `preferred`, unless `length` does not fit there and the opposite side has more room.
fn chosen_side(preferred: PanelSide, length: f32, room: impl Fn(PanelSide) -> f32) -> PanelSide {
    let opposite = preferred.opposite();
    if length > room(preferred) && room(opposite) > room(preferred) {
        opposite
    } else {
        preferred
    }
}

/// The natural `length`, cut to `room` but never below `least`.
fn fitted(length: f32, least: f32, room: f32) -> f32 {
    length.min(room).max(least)
}

/// `start` moved as little as keeps `length` inside `extent` with its margins, or at the start
/// margin when it cannot fit.
fn shifted(start: f32, length: f32, extent: f32) -> f32 {
    let last = (extent - EDGE_MARGIN_PX - length).max(EDGE_MARGIN_PX);
    start.clamp(EDGE_MARGIN_PX, last)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYER: (f32, f32) = (1000.0, 600.0);

    fn rect(x: f32, y: f32, width: f32, height: f32) -> LayerRect {
        LayerRect {
            x,
            y,
            width,
            height,
        }
    }

    fn size(width: f32, height: f32) -> PanelSize {
        PanelSize {
            width_min: width,
            width,
            height_min: 60.0,
            height,
        }
    }

    fn request(anchor: LayerRect, side: PanelSide, panel: PanelSize) -> PanelRequest {
        PanelRequest {
            layer: LAYER,
            anchor,
            side,
            along: None,
            size: panel,
        }
    }

    #[test]
    fn a_panel_opens_on_its_side_at_its_natural_size_where_it_fits() {
        let tab = rect(200.0, 10.0, 300.0, 40.0);
        let placement = place_panel(PanelRequest {
            along: Some(260.0),
            ..request(tab, PanelSide::Below, size(240.0, 300.0))
        });
        assert_eq!(placement, rect(260.0, 54.0, 240.0, 300.0));
    }

    #[test]
    fn a_panel_flips_to_the_side_with_more_room_once_its_own_is_short() {
        let low_tab = rect(200.0, 500.0, 300.0, 40.0);
        let flipped = place_panel(request(low_tab, PanelSide::Below, size(240.0, 300.0)));
        assert_eq!(flipped.y, 500.0 - ANCHOR_GAP_PX - 300.0);
        assert_eq!(flipped.height, 300.0);

        let near_right = rect(800.0, 100.0, 120.0, 30.0);
        let beside = place_panel(request(near_right, PanelSide::Right, size(320.0, 200.0)));
        assert_eq!(beside.x, 800.0 - ANCHOR_GAP_PX - 320.0);
    }

    #[test]
    fn a_panel_keeps_its_side_when_the_other_has_no_more_room() {
        let middle = rect(200.0, 280.0, 300.0, 40.0);
        let placement = place_panel(request(middle, PanelSide::Below, size(240.0, 400.0)));
        assert_eq!(placement.y, 320.0 + ANCHOR_GAP_PX);
        assert_eq!(placement.height, 600.0 - EDGE_MARGIN_PX - placement.y);
    }

    #[test]
    fn a_panel_shifts_along_its_side_to_stay_inside_the_layer() {
        let tab = rect(900.0, 10.0, 100.0, 40.0);
        let shifted_left = place_panel(PanelRequest {
            along: Some(950.0),
            ..request(tab, PanelSide::Below, size(240.0, 200.0))
        });
        assert_eq!(shifted_left.x, 1000.0 - EDGE_MARGIN_PX - 240.0);

        let foot = rect(0.0, 560.0, 220.0, 40.0);
        let shifted_up = place_panel(request(foot, PanelSide::Right, size(320.0, 200.0)));
        assert_eq!(shifted_up.x, 220.0 + ANCHOR_GAP_PX);
        assert_eq!(shifted_up.y, 600.0 - EDGE_MARGIN_PX - 200.0);
    }

    #[test]
    fn a_panel_taller_than_its_room_takes_the_room_and_scrolls() {
        // The short quake: a tab row along the bottom of a 160-pixel window.
        let quake_tab = rect(400.0, 116.0, 200.0, 44.0);
        let placement = place_panel(PanelRequest {
            layer: (640.0, 160.0),
            ..request(quake_tab, PanelSide::Above, size(240.0, 360.0))
        });
        let room = 116.0 - ANCHOR_GAP_PX - EDGE_MARGIN_PX;
        assert_eq!(placement.height, room);
        assert_eq!(placement.y, EDGE_MARGIN_PX);

        let row = rect(10.0, 100.0, 200.0, 40.0);
        let beside = place_panel(request(row, PanelSide::Right, size(420.0, 900.0)));
        assert_eq!(beside.height, 600.0 - 2.0 * EDGE_MARGIN_PX);
        assert_eq!(beside.y, EDGE_MARGIN_PX);
    }

    #[test]
    fn a_panel_is_never_cut_below_its_least_size() {
        let quake_tab = rect(400.0, 30.0, 200.0, 44.0);
        let placement = place_panel(PanelRequest {
            layer: (180.0, 80.0),
            ..request(quake_tab, PanelSide::Above, size(240.0, 360.0))
        });
        assert_eq!(placement.height, 60.0);
        assert_eq!(placement.width, 240.0);
        assert_eq!(placement.x, EDGE_MARGIN_PX);
    }

    #[test]
    fn a_wide_panel_narrows_toward_its_least_width_to_fit_the_layer() {
        let tab = rect(10.0, 10.0, 100.0, 40.0);
        let placement = place_panel(PanelRequest {
            layer: (300.0, 600.0),
            ..request(
                tab,
                PanelSide::Below,
                PanelSize {
                    width_min: 200.0,
                    width: 420.0,
                    height_min: 60.0,
                    height: 200.0,
                },
            )
        });
        assert_eq!(placement.width, 300.0 - 2.0 * EDGE_MARGIN_PX);
    }
}
