//! Kitty graphics images a terminal draws, as its emulator positioned them, with the pixels of
//! each placed image.

use std::{collections::HashMap, sync::Arc};

/// Where an image is drawn relative to the cells, in drawing order.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ImageLayer {
    BelowBackground,
    /// Above the cell backgrounds and below the text.
    BelowText,
    AboveText,
}

/// An image's pixels at one generation, as straight-alpha RGBA rows from the top.
#[derive(Clone, Debug)]
pub struct ImagePixels {
    /// Changes whenever the pixels may have changed, so an uploaded copy can tell it is current.
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    /// `width × height × 4` bytes.
    pub rgba: Arc<[u8]>,
}

/// One placement of an image.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImagePlacement {
    /// The image's ID within its terminal.
    pub image: u32,
    pub layer: ImageLayer,
    /// The top-left cell's column and row; negative when the placement starts outside the grid.
    pub cell: [i32; 2],
    /// From the top-left cell's corner to the image's, in pixels.
    pub cell_offset: [u32; 2],
    /// The drawn width and height, in pixels.
    pub size: [u32; 2],
    /// The drawn part of the image, in image pixels: left, top, width, and height.
    pub source: [u32; 4],
}

/// What a terminal's images draw: placements in drawing order and each placed image's pixels.
#[derive(Clone, Debug, Default)]
pub struct TerminalImages {
    /// By layer, then z-index within it, lowest first.
    pub placements: Vec<ImagePlacement>,
    pub pixels: HashMap<u32, ImagePixels>,
}

impl TerminalImages {
    /// Whether `other` places the same images in the same places at the same generations, so a
    /// draw of one looks like a draw of the other.
    pub(crate) fn draws_like(&self, other: &Self) -> bool {
        self.placements == other.placements
            && self.pixels.len() == other.pixels.len()
            && self.pixels.iter().all(|(image, pixels)| {
                other
                    .pixels
                    .get(image)
                    .is_some_and(|others| others.generation == pixels.generation)
            })
    }
}
