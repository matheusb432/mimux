//! Premultiplied RGBA images, their PNG files, and X11 window dumps.

use std::{
    fs::{self, File},
    io::{BufReader, BufWriter},
    path::Path,
};

use anyhow::{Context as _, Result, bail, ensure};

/// Bounds decoded images, far above any fixture surface.
const DIMENSION_MAX: u32 = 8192;

/// Premultiplied RGBA8 pixels, rows from top to bottom without padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl RgbaImage {
    /// Wraps premultiplied pixels; every color channel must not exceed its alpha.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self> {
        ensure!(
            width > 0 && height > 0 && width <= DIMENSION_MAX && height <= DIMENSION_MAX,
            "image size {width}x{height} is outside 1..={DIMENSION_MAX}"
        );
        ensure!(
            pixels.len() == pixel_bytes(width, height),
            "{width}x{height} RGBA needs {} bytes, not {}",
            pixel_bytes(width, height),
            pixels.len()
        );
        ensure!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[..3].iter().all(|&channel| channel <= pixel[3])),
            "a color channel exceeds its alpha, so the pixels are not premultiplied"
        );
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Wraps opaque pixels the harness drew itself, such as diff markers.
    pub(crate) fn from_opaque_markers(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        debug_assert_eq!(pixels.len(), pixel_bytes(width, height));
        debug_assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 255)
        );
        Self {
            width,
            height,
            pixels,
        }
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Whether every pixel has the same color.
    #[must_use]
    pub fn is_uniform(&self) -> bool {
        let (pixels, _) = self.pixels.as_chunks::<4>();
        pixels.iter().all(|pixel| Some(pixel) == pixels.first())
    }

    /// Reads a PNG with straight alpha, as [`RgbaImage::write_png`] stores it.
    pub fn read_png(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut decoder = png::Decoder::new(BufReader::new(file));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder
            .read_info()
            .with_context(|| format!("reading {}", path.display()))?;
        let (width, height) = (reader.info().width, reader.info().height);
        ensure!(
            width <= DIMENSION_MAX && height <= DIMENSION_MAX,
            "{} is larger than {DIMENSION_MAX} pixels",
            path.display()
        );
        let mut buffer = vec![0; reader.output_buffer_size().context("PNG is too large")?];
        let frame = reader
            .next_frame(&mut buffer)
            .with_context(|| format!("decoding {}", path.display()))?;
        ensure!(
            frame.color_type == png::ColorType::Rgba && frame.bit_depth == png::BitDepth::Eight,
            "{} is not 8-bit RGBA",
            path.display()
        );
        buffer.truncate(frame.buffer_size());
        for pixel in buffer.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            for channel in &mut pixel[..3] {
                *channel = premultiply(*channel, alpha);
            }
        }
        Self::new(width, height, buffer)
    }

    /// Writes a PNG with straight alpha, replacing `path` only once the file is complete.
    ///
    /// Reading it back restores these premultiplied pixels exactly.
    pub fn write_png(&self, path: &Path) -> Result<()> {
        let directory = path.parent().context("the image path has no directory")?;
        fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;
        let mut straight = self.pixels.clone();
        for pixel in straight.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            for channel in &mut pixel[..3] {
                *channel = unpremultiply(*channel, alpha);
            }
        }
        let partial = path.with_extension("png.partial");
        let file =
            File::create(&partial).with_context(|| format!("creating {}", partial.display()))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&straight)?;
        writer.finish()?;
        fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))
    }

    /// Decodes an `xwd` dump of a 24- or 32-bit `TrueColor` window; depth 24 is opaque.
    ///
    /// X11 ARGB windows, which GTK uses, hold premultiplied pixels already.
    pub fn from_xwd(bytes: &[u8]) -> Result<Self> {
        let header = XwdHeader::parse(bytes)?;
        let start = header.pixels_offset()?;
        let row_bytes = usize::try_from(header.bytes_per_line)?;
        let (width, height) = (header.width, header.height);
        ensure!(
            row_bytes >= usize::try_from(width)? * 4,
            "rows of {row_bytes} bytes cannot hold {width} pixels"
        );
        let end = row_bytes
            .checked_mul(usize::try_from(height)?)
            .and_then(|size| size.checked_add(start))
            .context("the dump size overflows")?;
        let data = bytes
            .get(start..end)
            .context("the dump ends before its pixels")?;
        let opaque = header.depth == 24;
        let row_pixel_bytes = usize::try_from(width)? * 4;
        let mut pixels = Vec::with_capacity(pixel_bytes(width, height));
        for row in data.chunks_exact(row_bytes) {
            for word in row[..row_pixel_bytes].as_chunks::<4>().0 {
                pixels.extend_from_slice(&xwd_pixel(*word, header.byte_order == 0, opaque));
            }
        }
        Self::new(width, height, pixels)
    }
}

/// An `xwd` ARGB word as RGBA bytes.
fn xwd_pixel(word: [u8; 4], little_endian: bool, opaque: bool) -> [u8; 4] {
    let value = if little_endian {
        u32::from_le_bytes(word)
    } else {
        u32::from_be_bytes(word)
    };
    let [alpha, red, green, blue] = value.to_be_bytes();
    [red, green, blue, if opaque { 255 } else { alpha }]
}

fn pixel_bytes(width: u32, height: u32) -> usize {
    usize::try_from(u64::from(width) * u64::from(height) * 4).unwrap_or(usize::MAX)
}

fn premultiply(channel: u8, alpha: u8) -> u8 {
    let product = u32::from(channel) * u32::from(alpha);
    u8::try_from((product + 127) / 255).unwrap_or(u8::MAX)
}

/// Inverts [`premultiply`] exactly for premultiplied input: the rounding error of the straight
/// value shrinks by `alpha / 255` when premultiplied again, so it stays below one half.
fn unpremultiply(channel: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    let straight = (u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
    u8::try_from(straight).unwrap_or(u8::MAX)
}

/// The fields of an XWD version 7 file header that locate and describe its pixels.
struct XwdHeader {
    header_size: u32,
    depth: u32,
    width: u32,
    height: u32,
    byte_order: u32,
    bytes_per_line: u32,
    colormap_entries: u32,
}

impl XwdHeader {
    const FIELDS: usize = 25;
    const ZPIXMAP: u32 = 2;
    const TRUE_COLOR: u32 = 4;

    fn parse(bytes: &[u8]) -> Result<Self> {
        let field = |index: usize| -> Result<u32> {
            let bytes = bytes
                .get(index * 4..index * 4 + 4)
                .context("the dump ends inside its header")?;
            Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        };
        let header = Self {
            header_size: field(0)?,
            depth: field(3)?,
            width: field(4)?,
            height: field(5)?,
            byte_order: field(7)?,
            bytes_per_line: field(12)?,
            colormap_entries: field(19)?,
        };
        ensure!(field(1)? == 7, "only XWD version 7 dumps are supported");
        ensure!(
            field(2)? == Self::ZPIXMAP,
            "only ZPixmap dumps are supported"
        );
        ensure!(
            field(13)? == Self::TRUE_COLOR,
            "only TrueColor dumps are supported"
        );
        let masks = (field(14)?, field(15)?, field(16)?);
        if field(11)? != 32 || masks != (0x00ff_0000, 0x0000_ff00, 0x0000_00ff) {
            bail!("only 32-bit pixels with 8-bit RGB masks are supported");
        }
        ensure!(
            matches!(header.depth, 24 | 32),
            "depth {} is not 24 or 32",
            header.depth
        );
        ensure!(
            usize::try_from(header.header_size)? >= Self::FIELDS * 4,
            "the header is too short"
        );
        ensure!(
            header.width > 0
                && header.height > 0
                && header.width <= DIMENSION_MAX
                && header.height <= DIMENSION_MAX,
            "dump size {}x{} is outside 1..={DIMENSION_MAX}",
            header.width,
            header.height
        );
        Ok(header)
    }

    /// The window name follows the header, then 12-byte colormap entries, then the pixels.
    fn pixels_offset(&self) -> Result<usize> {
        Ok(usize::try_from(self.header_size)? + usize::try_from(self.colormap_entries)? * 12)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_alpha_round_trips_every_premultiplied_value() {
        for alpha in 0..=255_u8 {
            for channel in 0..=alpha {
                assert_eq!(
                    premultiply(unpremultiply(channel, alpha), alpha),
                    channel,
                    "channel {channel} alpha {alpha}"
                );
            }
        }
    }

    #[test]
    fn png_files_restore_premultiplied_pixels() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("image.png");
        let image = RgbaImage::new(2, 1, vec![10, 20, 30, 40, 255, 128, 0, 255]).unwrap();
        image.write_png(&path).unwrap();
        assert_eq!(RgbaImage::read_png(&path).unwrap(), image);
    }

    #[test]
    fn images_reject_unpremultiplied_pixels() {
        assert!(RgbaImage::new(1, 1, vec![200, 0, 0, 100]).is_err());
        assert!(RgbaImage::new(1, 1, vec![0, 0, 0]).is_err());
    }

    fn xwd(depth: u32, byte_order: u32, pixels: &[u32], width: u32) -> Vec<u8> {
        let name = b"window\0\0";
        let header_size = 100 + u32::try_from(name.len()).unwrap();
        let height = u32::try_from(pixels.len()).unwrap() / width;
        let fields = [
            header_size,
            7,
            2,
            depth,
            width,
            height,
            0,
            byte_order,
            32,
            byte_order,
            32,
            32,
            width * 4,
            4,
            0x00ff_0000,
            0x0000_ff00,
            0x0000_00ff,
            8,
            1,
            1,
            width,
            height,
            0,
            0,
            0,
        ];
        let mut bytes: Vec<u8> = fields
            .iter()
            .flat_map(|field| field.to_be_bytes())
            .collect();
        bytes.extend_from_slice(name);
        bytes.extend_from_slice(&[0; 12]);
        for pixel in pixels {
            if byte_order == 0 {
                bytes.extend_from_slice(&pixel.to_le_bytes());
            } else {
                bytes.extend_from_slice(&pixel.to_be_bytes());
            }
        }
        bytes
    }

    #[test]
    fn window_dumps_decode_in_either_byte_order() {
        for byte_order in [0, 1] {
            let image =
                RgbaImage::from_xwd(&xwd(32, byte_order, &[0x8008_0a0c, 0xff10_2030], 1)).unwrap();
            assert_eq!(image.pixels(), [8, 10, 12, 128, 16, 32, 48, 255]);
            assert_eq!((image.width(), image.height()), (1, 2));
        }
    }

    #[test]
    fn depth_24_window_dumps_are_opaque() {
        let image = RgbaImage::from_xwd(&xwd(24, 0, &[0x0010_2030], 1)).unwrap();
        assert_eq!(image.pixels(), [16, 32, 48, 255]);
    }

    #[test]
    fn truncated_window_dumps_fail() {
        let bytes = xwd(32, 0, &[0xff00_0000, 0xff00_0000], 2);
        assert!(RgbaImage::from_xwd(&bytes[..bytes.len() - 1]).is_err());
    }
}
