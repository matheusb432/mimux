//! Kitty graphics images the viewport shows: their placements, which libghostty-vt's render state
//! positions, including Unicode placeholder and relative placements, and owned copies of their
//! pixels for the renderer.

use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
};

use libghostty_vt::{
    Terminal,
    kitty::graphics::{Graphics, ImageFormat},
    render::{self, ImageIterator, ImageProtocol, Snapshot},
};

use crate::error::{EngineError, UpstreamResultExt as _};

/// Where an image is drawn relative to the cells, in drawing order.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ImageLayer {
    BelowBackground,
    /// Above the cell backgrounds and below the text.
    BelowText,
    AboveText,
}

/// A kitty graphics image's ID within its terminal.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ImageId(u32);

impl ImageId {
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// One placement of an image in the viewport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImagePlacement {
    pub image: ImageId,
    pub layer: ImageLayer,
    /// Orders placements within a layer, lowest first.
    pub z: i32,
    /// The top-left cell's column; negative when the placement starts left of the viewport.
    pub column: i32,
    /// The top-left cell's row; negative when the placement starts above the viewport.
    pub row: i32,
    /// From the top-left cell's corner to the image's, in pixels.
    pub cell_offset: [u32; 2],
    /// The drawn width and height, in pixels.
    pub size: [u32; 2],
    /// The drawn part of the image, in image pixels: left, top, width, and height.
    pub source: [u32; 4],
}

/// An image's pixels at one generation, as straight-alpha RGBA rows from the top; clones share
/// the pixels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImagePixels {
    /// Changes whenever the image's pixels may have changed, including an animation's frame.
    generation: u64,
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
}

impl ImagePixels {
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// `width × height × 4` bytes.
    #[must_use]
    pub const fn rgba(&self) -> &Arc<[u8]> {
        &self.rgba
    }
}

/// The images a [`RenderFrame`](crate::RenderFrame) shows.
#[derive(Clone, Debug, Default)]
pub struct FrameImages {
    placements: Vec<ImagePlacement>,
    pixels: HashMap<ImageId, ImagePixels>,
    /// The placements and storage generations the placements were read at.
    read_at: Option<(u64, u64)>,
}

impl FrameImages {
    /// The placements in drawing order: by layer, then z-index, then image.
    #[must_use]
    pub fn placements(&self) -> &[ImagePlacement] {
        &self.placements
    }

    /// The pixels of a placed image.
    #[must_use]
    pub fn pixels(&self, image: ImageId) -> Option<&ImagePixels> {
        self.pixels.get(&image)
    }

    /// Reads the placements again when they or the stored images changed, copying the pixels of
    /// placed images whose generation the frame lacks and dropping those no longer placed;
    /// returns whether anything changed.
    ///
    /// A `captured` snapshot is older than the terminal's storage, as a render hold's capture is:
    /// an image the storage replaced or deleted since keeps the pixels the frame showed, and the
    /// next update reads the placements again.
    pub(crate) fn update<'alloc>(
        &mut self,
        snapshot: &Snapshot<'alloc, '_>,
        terminal: &Terminal<'_, '_>,
        iterator: &mut ImageIterator<'alloc>,
        captured: bool,
    ) -> Result<bool, EngineError> {
        let graphics = terminal
            .kitty_graphics()
            .during("read the kitty image storage")?;
        let read_at = (
            snapshot
                .image_placements_generation()
                .during("read the image placements generation")?,
            graphics
                .generation()
                .during("read the kitty image storage generation")?,
        );
        if self.read_at == Some(read_at) {
            return Ok(false);
        }
        // A read that fails partway is retried by the next update.
        self.read_at = None;
        self.placements.clear();
        let mut placed = HashMap::with_capacity(self.pixels.len());
        let mut iteration = iterator
            .update(snapshot)
            .during("iterate the image placements")?;
        while let Some(entry) = iteration.next() {
            if let Some(placement) =
                read_placement(entry, &graphics, &mut self.pixels, &mut placed, captured)?
            {
                self.placements.push(placement);
            }
        }
        self.pixels = placed;
        self.read_at = (!captured).then_some(read_at);
        self.placements
            .sort_by_key(|placement| (placement.layer, placement.z, placement.image));
        Ok(true)
    }
}

/// The entry's kitty placement, with its image's pixels in `placed`: the copy in `previous` while
/// it is current, or a new one. `None` for another protocol, or an image the storage no longer
/// holds whole, which Ghostty skips too. For a `captured` entry, an image the storage no longer
/// holds at the entry's generation keeps the copy in `previous`.
fn read_placement(
    entry: &render::ImageIteration<'_, '_>,
    graphics: &Graphics<'_>,
    previous: &mut HashMap<ImageId, ImagePixels>,
    placed: &mut HashMap<ImageId, ImagePixels>,
    captured: bool,
) -> Result<Option<ImagePlacement>, EngineError> {
    if entry.protocol().during("read an image protocol")? != ImageProtocol::Kitty {
        return Ok(None);
    }
    let image = ImageId(entry.image_id().during("read an image ID")?);
    if let Entry::Vacant(vacant) = placed.entry(image) {
        let generation = entry
            .image_generation()
            .during("read an image generation")?;
        let pixels = match previous.remove(&image) {
            Some(pixels) if pixels.generation == generation => Some(pixels),
            shown if captured && stored_generation(graphics, image)? != Some(generation) => shown,
            _ => copy_pixels(graphics, image, generation)?,
        };
        let Some(pixels) = pixels else {
            return Ok(None);
        };
        vacant.insert(pixels);
    }
    placement(image, entry).map(Some)
}

fn placement(
    image: ImageId,
    entry: &render::ImageIteration<'_, '_>,
) -> Result<ImagePlacement, EngineError> {
    Ok(ImagePlacement {
        image,
        layer: match entry.layer().during("read an image layer")? {
            render::ImageLayer::BelowBackground => ImageLayer::BelowBackground,
            render::ImageLayer::BelowText => ImageLayer::BelowText,
            render::ImageLayer::AboveText => ImageLayer::AboveText,
        },
        z: entry.z().during("read an image z-index")?,
        column: entry.viewport_col().during("read an image column")?,
        row: entry.viewport_row().during("read an image row")?,
        cell_offset: [
            entry.cell_offset_x().during("read an image offset")?,
            entry.cell_offset_y().during("read an image offset")?,
        ],
        size: [
            entry.pixel_width().during("read an image width")?,
            entry.pixel_height().during("read an image height")?,
        ],
        source: [
            entry.source_x().during("read an image source")?,
            entry.source_y().during("read an image source")?,
            entry.source_width().during("read an image source")?,
            entry.source_height().during("read an image source")?,
        ],
    })
}

fn stored_generation(graphics: &Graphics<'_>, image: ImageId) -> Result<Option<u64>, EngineError> {
    graphics
        .image(image.0)
        .map(|stored| stored.generation())
        .transpose()
        .during("read an image's generation")
}

/// The image's pixels converted to RGBA, or `None` when the storage no longer holds them whole.
fn copy_pixels(
    graphics: &Graphics<'_>,
    image: ImageId,
    generation: u64,
) -> Result<Option<ImagePixels>, EngineError> {
    let Some(stored) = graphics.image(image.0) else {
        return Ok(None);
    };
    let Some(data) = stored.data().during("read an image's pixels")? else {
        return Ok(None);
    };
    let width = stored.width().during("read an image's width")?;
    let height = stored.height().during("read an image's height")?;
    let format = stored.format().during("read an image's format")?;
    let channels = match format {
        ImageFormat::Gray => 1,
        ImageFormat::GrayAlpha => 2,
        ImageFormat::Rgb => 3,
        ImageFormat::Rgba => 4,
        // The storage decodes PNG payloads before it keeps them, and a later format is unknown.
        _ => return Ok(None),
    };
    let pixels = usize::try_from(u64::from(width) * u64::from(height)).ok();
    let Some(data) = pixels
        .and_then(|pixels| data.get(..pixels.checked_mul(channels)?))
        .filter(|_| width > 0 && height > 0)
    else {
        return Ok(None);
    };
    let pixels = data.chunks_exact(channels);
    let rgba: Arc<[u8]> = match format {
        ImageFormat::Gray => pixels
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], u8::MAX])
            .collect(),
        ImageFormat::GrayAlpha => pixels
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        ImageFormat::Rgb => pixels
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], u8::MAX])
            .collect(),
        _ => Arc::from(data),
    };
    Ok(Some(ImagePixels {
        generation,
        width,
        height,
        rgba,
    }))
}
