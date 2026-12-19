//! Square glyph textures packed with a skyline allocator.
//!
//! The packing follows Ghostty 1.4.0's `src/font/Atlas.zig` (see `LICENSE-GHOSTTY`):
//! a one-pixel empty border keeps sampling from bleeding across glyphs.

use thiserror::Error;

/// Pixel layout of an atlas and of the bitmaps stored in it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AtlasFormat {
    /// One coverage byte per pixel.
    Grayscale,
    /// Premultiplied red, green, blue, and alpha bytes per pixel.
    Rgba,
}

impl AtlasFormat {
    /// Bytes per pixel.
    #[must_use]
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Grayscale => 1,
            Self::Rgba => 4,
        }
    }
}

/// A tightly packed bitmap whose buffer matches its dimensions and format.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bitmap {
    width: u32,
    height: u32,
    format: AtlasFormat,
    pixels: Vec<u8>,
}

/// The pixel buffer length does not match the bitmap dimensions.
#[derive(Debug, Error)]
#[error("a {width}x{height} {format:?} bitmap needs {expected} bytes, got {actual}")]
pub struct BitmapSizeError {
    width: u32,
    height: u32,
    format: AtlasFormat,
    expected: usize,
    actual: usize,
}

impl Bitmap {
    /// Wraps row-major pixels without padding between rows.
    pub fn new(
        width: u32,
        height: u32,
        format: AtlasFormat,
        pixels: Vec<u8>,
    ) -> Result<Self, BitmapSizeError> {
        let expected = pixel_index(width, height, 0, format.bytes_per_pixel());
        if pixels.len() != expected {
            return Err(BitmapSizeError {
                width,
                height,
                format,
                expected,
                actual: pixels.len(),
            });
        }
        Ok(Self {
            width,
            height,
            format,
            pixels,
        })
    }

    /// A bitmap with no pixels, for glyphs that draw nothing.
    #[must_use]
    pub fn empty(format: AtlasFormat) -> Self {
        Self {
            width: 0,
            height: 0,
            format,
            pixels: Vec::new(),
        }
    }

    /// Width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pixel format.
    #[must_use]
    pub fn format(&self) -> AtlasFormat {
        self.format
    }

    /// Row-major pixels.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

fn pixel_index(stride_pixels: u32, row: u32, column: u32, bytes_per_pixel: usize) -> usize {
    let index = u64::from(row) * u64::from(stride_pixels) + u64::from(column);
    usize::try_from(index)
        .unwrap_or(usize::MAX)
        .saturating_mul(bytes_per_pixel)
}

/// Where a bitmap was placed in an atlas.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct AtlasRegion {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Why a bitmap could not be stored.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum AtlasInsertError {
    /// No free area fits the bitmap at the current size.
    #[error("the atlas has no room for a {width}x{height} bitmap")]
    Full {
        /// Bitmap width.
        width: u32,
        /// Bitmap height.
        height: u32,
    },
    /// The bitmap's format differs from the atlas format.
    #[error("cannot store a {bitmap:?} bitmap in a {atlas:?} atlas")]
    WrongFormat {
        /// Atlas format.
        atlas: AtlasFormat,
        /// Bitmap format.
        bitmap: AtlasFormat,
    },
}

#[derive(Clone, Copy, Debug)]
struct SkylineNode {
    x: u32,
    y: u32,
    width: u32,
}

/// A square texture that stores glyph bitmaps.
///
/// `revision` changes whenever pixels change and `size` whenever the texture is
/// reallocated, so a GPU uploader can tell when and how to resynchronize.
#[derive(Debug)]
pub struct Atlas {
    format: AtlasFormat,
    size: u32,
    pixels: Vec<u8>,
    skyline: Vec<SkylineNode>,
    revision: u64,
}

impl Atlas {
    /// Creates an empty atlas `size` pixels square; sizes below 3 hold nothing.
    #[must_use]
    pub fn new(format: AtlasFormat, size: u32) -> Self {
        let mut atlas = Self {
            format,
            size,
            pixels: vec![0; pixel_index(size, size, 0, format.bytes_per_pixel())],
            skyline: Vec::new(),
            revision: 1,
        };
        atlas.reset_skyline();
        atlas
    }

    /// Pixel format.
    #[must_use]
    pub fn format(&self) -> AtlasFormat {
        self.format
    }

    /// Edge length in pixels.
    #[must_use]
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Row-major texture pixels.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Counter that increases whenever pixels change.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Stores a bitmap and returns its region. Empty bitmaps occupy no space.
    pub fn insert(&mut self, bitmap: &Bitmap) -> Result<AtlasRegion, AtlasInsertError> {
        if bitmap.format != self.format {
            return Err(AtlasInsertError::WrongFormat {
                atlas: self.format,
                bitmap: bitmap.format,
            });
        }
        let region = self.reserve(bitmap.width, bitmap.height)?;
        self.write(region, &bitmap.pixels);
        Ok(region)
    }

    /// Discards every stored bitmap.
    pub fn clear(&mut self) {
        self.pixels.fill(0);
        self.reset_skyline();
        self.revision += 1;
    }

    fn reset_skyline(&mut self) {
        self.skyline.clear();
        if self.size > 2 {
            self.skyline.push(SkylineNode {
                x: 1,
                y: 1,
                width: self.size - 2,
            });
        }
    }

    /// Include the empty border beneath the glyphs. An unused sampler needs a complete
    /// texture, for which the first blank row suffices.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn upload_height(&self) -> u32 {
        let bottom = self.skyline.iter().map(|node| node.y).max().unwrap_or(0);
        if bottom > 1 {
            bottom + 1
        } else {
            self.size.min(1)
        }
    }

    /// Enlarges the texture to `size` pixels, keeping stored bitmaps at their regions.
    pub fn grow(&mut self, size: u32) {
        if size <= self.size {
            return;
        }
        let bytes_per_pixel = self.format.bytes_per_pixel();
        let mut pixels = vec![0; pixel_index(size, size, 0, bytes_per_pixel)];
        let old_row_bytes = pixel_index(self.size, 1, 0, bytes_per_pixel);
        if old_row_bytes > 0 {
            for (row, old_row) in self.pixels.chunks_exact(old_row_bytes).enumerate() {
                let start = row * pixel_index(size, 1, 0, bytes_per_pixel);
                pixels[start..start + old_row_bytes].copy_from_slice(old_row);
            }
        }
        let old_size = self.size;
        self.pixels = pixels;
        self.size = size;
        if old_size > 2 {
            self.skyline.push(SkylineNode {
                x: old_size - 1,
                y: 1,
                width: size - old_size,
            });
        } else {
            self.skyline = vec![SkylineNode {
                x: 1,
                y: 1,
                width: size.saturating_sub(2),
            }];
        }
        self.merge_skyline();
        self.revision += 1;
    }

    fn reserve(&mut self, width: u32, height: u32) -> Result<AtlasRegion, AtlasInsertError> {
        let mut region = AtlasRegion {
            x: 0,
            y: 0,
            width,
            height,
        };
        if width == 0 || height == 0 {
            return Ok(region);
        }

        let mut best: Option<(usize, u32, u32)> = None;
        for index in 0..self.skyline.len() {
            let Some(y) = self.fit(index, width, height) else {
                continue;
            };
            let node = self.skyline[index];
            let bottom = y + height;
            let better = match best {
                None => true,
                Some((_, best_bottom, best_width)) => {
                    bottom < best_bottom || (bottom == best_bottom && node.width < best_width)
                }
            };
            if better {
                best = Some((index, bottom, node.width));
                region.x = node.x;
                region.y = y;
            }
        }
        let Some((index, _, _)) = best else {
            return Err(AtlasInsertError::Full { width, height });
        };

        self.skyline.insert(
            index,
            SkylineNode {
                x: region.x,
                y: region.y + height,
                width,
            },
        );
        let next = index + 1;
        while next < self.skyline.len() {
            let previous = self.skyline[next - 1];
            let previous_end = previous.x + previous.width;
            let node = &mut self.skyline[next];
            if node.x >= previous_end {
                break;
            }
            let shrink = previous_end - node.x;
            node.x += shrink;
            node.width = node.width.saturating_sub(shrink);
            if node.width == 0 {
                self.skyline.remove(next);
            } else {
                break;
            }
        }
        self.merge_skyline();
        Ok(region)
    }

    /// The top of a `width` x `height` area whose left edge starts at node `index`.
    fn fit(&self, index: usize, width: u32, height: u32) -> Option<u32> {
        let limit = self.size - 1;
        let node = self.skyline[index];
        if node.x + width > limit {
            return None;
        }
        let mut y = node.y;
        let mut width_left = width;
        for node in &self.skyline[index..] {
            y = y.max(node.y);
            if y + height > limit {
                return None;
            }
            width_left = width_left.saturating_sub(node.width);
            if width_left == 0 {
                return Some(y);
            }
        }
        None
    }

    fn merge_skyline(&mut self) {
        self.skyline.dedup_by(|next, current| {
            if current.y == next.y {
                current.width += next.width;
                true
            } else {
                false
            }
        });
    }

    fn write(&mut self, region: AtlasRegion, pixels: &[u8]) {
        let bytes_per_pixel = self.format.bytes_per_pixel();
        let row_bytes = pixel_index(region.width, 1, 0, bytes_per_pixel);
        if row_bytes == 0 {
            return;
        }
        for (row, source) in pixels.chunks_exact(row_bytes).enumerate() {
            let row = u32::try_from(row).unwrap_or(u32::MAX);
            let start = pixel_index(self.size, region.y + row, region.x, bytes_per_pixel);
            self.pixels[start..start + row_bytes].copy_from_slice(source);
        }
        self.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{Atlas, AtlasFormat, AtlasInsertError, AtlasRegion, Bitmap};

    fn gray(width: u32, height: u32, value: u8) -> Bitmap {
        let length = usize::try_from(width * height).unwrap();
        Bitmap::new(width, height, AtlasFormat::Grayscale, vec![value; length]).unwrap()
    }

    fn overlaps(first: AtlasRegion, second: AtlasRegion) -> bool {
        first.x < second.x + second.width
            && second.x < first.x + first.width
            && first.y < second.y + second.height
            && second.y < first.y + first.height
    }

    #[test]
    fn packed_regions_stay_inside_the_border_and_never_overlap() {
        let mut atlas = Atlas::new(AtlasFormat::Grayscale, 64);
        let mut regions = Vec::new();
        for (index, (width, height)) in [(10, 20), (7, 7), (30, 5), (12, 18), (9, 9), (20, 3)]
            .into_iter()
            .enumerate()
        {
            let value = u8::try_from(index + 1).unwrap();
            let region = atlas.insert(&gray(width, height, value)).unwrap();
            assert!(region.x >= 1 && region.y >= 1);
            assert!(region.x + region.width < 64 && region.y + region.height < 64);
            for previous in &regions {
                assert!(
                    !overlaps(region, *previous),
                    "{region:?} overlaps {previous:?}"
                );
            }
            regions.push(region);
        }

        let first = regions[0];
        let pixel = usize::try_from((first.y + 3) * 64 + first.x + 4).unwrap();
        assert_eq!(atlas.pixels()[pixel], 1);
    }

    #[test]
    fn a_full_atlas_reports_full_until_it_grows_and_keeps_its_pixels() {
        let mut atlas = Atlas::new(AtlasFormat::Grayscale, 16);
        let first = atlas.insert(&gray(14, 14, 9)).unwrap();
        assert_eq!(
            atlas.insert(&gray(4, 4, 1)),
            Err(AtlasInsertError::Full {
                width: 4,
                height: 4
            })
        );

        let revision = atlas.revision();
        atlas.grow(32);
        assert!(atlas.revision() > revision);
        let second = atlas.insert(&gray(4, 4, 1)).unwrap();
        assert!(!overlaps(first, second));
        let kept = usize::try_from((first.y + 13) * 32 + first.x + 13).unwrap();
        assert_eq!(atlas.pixels()[kept], 9);
    }

    #[test]
    fn uploaded_rows_cover_the_tallest_glyph_and_border_after_growth() {
        let mut atlas = Atlas::new(AtlasFormat::Grayscale, 16);
        assert_eq!(atlas.upload_height(), 1);
        atlas.insert(&gray(7, 14, 9)).unwrap();
        atlas.grow(32);
        atlas.insert(&gray(7, 3, 2)).unwrap();
        assert_eq!(atlas.upload_height(), 16);
        atlas.clear();
        assert_eq!(atlas.upload_height(), 1);
    }

    #[test]
    fn clearing_frees_the_whole_area() {
        let mut atlas = Atlas::new(AtlasFormat::Grayscale, 16);
        atlas.insert(&gray(14, 14, 9)).unwrap();
        atlas.clear();
        assert!(atlas.pixels().iter().all(|pixel| *pixel == 0));
        assert_eq!(
            atlas.insert(&gray(14, 14, 9)).unwrap(),
            AtlasRegion {
                x: 1,
                y: 1,
                width: 14,
                height: 14
            }
        );
    }

    #[test]
    fn growing_an_atlas_too_small_for_a_border_makes_it_usable() {
        for format in [AtlasFormat::Grayscale, AtlasFormat::Rgba] {
            for size in 0..3 {
                let mut atlas = Atlas::new(format, size);
                let bitmap =
                    Bitmap::new(3, 3, format, vec![7; 9 * format.bytes_per_pixel()]).unwrap();
                assert!(matches!(
                    atlas.insert(&bitmap),
                    Err(AtlasInsertError::Full { .. })
                ));

                atlas.grow(5);

                assert_eq!(atlas.size(), 5);
                assert_eq!(atlas.pixels().len(), 25 * format.bytes_per_pixel());
                assert_eq!(
                    atlas.insert(&bitmap).unwrap(),
                    AtlasRegion {
                        x: 1,
                        y: 1,
                        width: 3,
                        height: 3
                    }
                );
                let start = 6 * format.bytes_per_pixel();
                assert_eq!(
                    &atlas.pixels()[start..start + 3 * format.bytes_per_pixel()],
                    &bitmap.pixels()[..3 * format.bytes_per_pixel()]
                );
            }
        }
    }

    #[test]
    fn bitmaps_must_match_their_dimensions_and_the_atlas_format() {
        assert!(Bitmap::new(2, 2, AtlasFormat::Rgba, vec![0; 15]).is_err());
        let color = Bitmap::new(1, 1, AtlasFormat::Rgba, vec![0; 4]).unwrap();
        let mut atlas = Atlas::new(AtlasFormat::Grayscale, 16);
        assert!(matches!(
            atlas.insert(&color),
            Err(AtlasInsertError::WrongFormat { .. })
        ));
    }
}
