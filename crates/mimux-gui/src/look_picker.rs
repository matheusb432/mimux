//! The parts that choose a profile's or project's look: the [icon grid](icon_grid::IconGrid) and
//! the [color swatches](color_swatches::ColorSwatches), which any card places. Each reports what
//! the owner picks and draws what it is shown, so a pick shows once its owner shows it back.

pub(crate) mod color_swatches;
pub(crate) mod icon_grid;
