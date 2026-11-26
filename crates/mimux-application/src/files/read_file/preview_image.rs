//! Scales large raster images down for previews. Best-effort: an image this cannot decode, an
//! animation, or one that would not shrink previews unchanged.

use std::{io::Cursor, num::NonZeroU32, path::Path};

use image::{
    DynamicImage, ImageDecoder as _, ImageEncoder as _, ImageFormat, ImageReader, Limits,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngDecoder, PngEncoder},
        webp::WebPDecoder,
    },
    metadata::Orientation,
};

/// Smaller files cost less to send than to decode and re-encode.
pub(super) const SOURCE_BYTES_MIN: usize = 256 * 1024;
/// Bounds decoding memory near a 100-megapixel RGBA image.
const DECODED_BYTES_MAX: u64 = 400 * 1024 * 1024;
const DECODED_EDGE_PIXELS_MAX: u32 = 30_000;
/// Keeps photos free of visible artifacts at phone sizes while sending about a tenth of the
/// original's pixels' worth of a camera JPEG.
const JPEG_QUALITY: u8 = 82;

#[derive(Debug)]
pub(super) struct PreviewImage {
    pub(super) content_type: &'static str,
    pub(super) bytes: Vec<u8>,
}

/// Whether an image of these dimensions needs scaling to fit `edge_pixels_max` on its longer edge.
pub(super) fn exceeds_edge(width: u32, height: u32, edge_pixels_max: NonZeroU32) -> bool {
    width.max(height) > edge_pixels_max.get()
}

/// Returns `bytes` scaled to fit `edge_pixels_max` on its longer edge after applying its EXIF
/// orientation, encoded as JPEG when opaque and PNG otherwise, or `None` to send the original.
pub(super) fn downscale(
    path: &Path,
    bytes: &[u8],
    edge_pixels_max: NonZeroU32,
) -> Option<PreviewImage> {
    if bytes.len() < SOURCE_BYTES_MIN {
        return None;
    }
    let format = ImageFormat::from_path(path).ok()?;
    let animated = match format {
        ImageFormat::Png => PngDecoder::new(Cursor::new(bytes)).ok()?.is_apng().ok()?,
        ImageFormat::WebP => WebPDecoder::new(Cursor::new(bytes)).ok()?.has_animation(),
        ImageFormat::Jpeg | ImageFormat::Bmp => false,
        _ => return None,
    };
    if animated {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(DECODED_EDGE_PIXELS_MAX);
    limits.max_image_height = Some(DECODED_EDGE_PIXELS_MAX);
    limits.max_alloc = Some(DECODED_BYTES_MAX);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if !exceeds_edge(width, height, edge_pixels_max) {
        return None;
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let icc_profile = decoder.icc_profile().ok().flatten();
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let scaled = image.thumbnail(edge_pixels_max.get(), edge_pixels_max.get());
    drop(image);
    let encoded = encode(&scaled, icc_profile)?;
    (encoded.bytes.len() < bytes.len()).then_some(encoded)
}

fn encode(image: &DynamicImage, icc_profile: Option<Vec<u8>>) -> Option<PreviewImage> {
    let mut bytes = Vec::new();
    let translucent = image
        .color()
        .has_alpha()
        .then(|| image.to_rgba8())
        .filter(|pixels| pixels.pixels().any(|pixel| pixel.0[3] != u8::MAX));
    let Some(pixels) = translucent else {
        let pixels = image.to_rgb8();
        let mut encoder = JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY);
        if let Some(icc_profile) = icc_profile {
            let _ = encoder.set_icc_profile(icc_profile);
        }
        encoder
            .write_image(
                &pixels,
                pixels.width(),
                pixels.height(),
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
        return Some(PreviewImage {
            content_type: "image/jpeg",
            bytes,
        });
    };
    let mut encoder =
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Adaptive);
    if let Some(icc_profile) = icc_profile {
        let _ = encoder.set_icc_profile(icc_profile);
    }
    encoder
        .write_image(
            &pixels,
            pixels.width(),
            pixels.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(PreviewImage {
        content_type: "image/png",
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use image::{ImageBuffer, Rgb, Rgba};

    use super::*;

    /// Small enough to keep fixtures fast, and large enough that an image fitting it can still
    /// exceed `SOURCE_BYTES_MIN`.
    const EDGE: NonZeroU32 = NonZeroU32::new(512).unwrap();

    /// Hashes a pixel channel into an incompressible byte, so encoded fixtures stay near their raw
    /// size.
    fn noise(x: u32, y: u32, channel: u32) -> u8 {
        let mut hash = x.wrapping_mul(0x9e37_79b1)
            ^ y.wrapping_mul(0x85eb_ca77)
            ^ channel.wrapping_mul(0xc2b2_ae3d);
        hash ^= hash >> 15;
        hash = hash.wrapping_mul(0x2c1b_3c6d);
        hash ^= hash >> 12;
        hash.to_le_bytes()[0]
    }

    fn noisy_rgb(width: u32, height: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(width, height, |x, y| {
            Rgb([noise(x, y, 0), noise(x, y, 1), noise(x, y, 2)])
        }))
    }

    fn encoded(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn dimensions(preview: &PreviewImage) -> (u32, u32) {
        image::load_from_memory(&preview.bytes)
            .unwrap()
            .into_rgb8()
            .dimensions()
    }

    #[test]
    fn only_a_longer_edge_past_the_bound_needs_scaling() {
        assert!(!exceeds_edge(512, 384, EDGE));
        assert!(!exceeds_edge(384, 512, EDGE));
        assert!(exceeds_edge(513, 10, EDGE));
        assert!(exceeds_edge(10, 1000, EDGE));
    }

    #[test]
    fn a_large_photo_shrinks_to_the_edge_bound_as_jpeg() {
        let bytes = encoded(&noisy_rgb(1024, 768), ImageFormat::Png);

        let preview = downscale(Path::new("/x/photo.PNG"), &bytes, EDGE).unwrap();

        assert_eq!(preview.content_type, "image/jpeg");
        assert_eq!(dimensions(&preview), (512, 384));
        assert!(preview.bytes.len() < bytes.len());
    }

    #[test]
    fn exif_orientation_turns_the_photo_upright() {
        let jpeg = encoded(&noisy_rgb(1024, 768), ImageFormat::Jpeg);
        // An APP1 segment whose only IFD entry sets Orientation to 6, a quarter turn clockwise.
        let exif = [
            b"Exif\0\0MM\0\x2a\0\0\0\x08".as_slice(),
            b"\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".as_slice(),
        ]
        .concat();
        let length = u16::try_from(exif.len() + 2).unwrap().to_be_bytes();
        let bytes = [&jpeg[..2], &[0xff, 0xe1], &length, &exif, &jpeg[2..]].concat();

        let preview = downscale(Path::new("/x/portrait.jpeg"), &bytes, EDGE).unwrap();

        assert_eq!(dimensions(&preview), (384, 512));
    }

    #[test]
    fn transparency_keeps_png() {
        let image = DynamicImage::ImageRgba8(ImageBuffer::from_fn(1536, 512, |x, y| {
            let opacity = u8::from(x % 2 == 0) * 255;
            Rgba([noise(x, y, 0), noise(x, y, 1), noise(x, y, 2), opacity])
        }));
        let bytes = encoded(&image, ImageFormat::Png);

        let preview = downscale(Path::new("/x/overlay.png"), &bytes, EDGE).unwrap();

        assert_eq!(preview.content_type, "image/png");
        assert_eq!(dimensions(&preview), (512, 171));
    }

    #[test]
    fn small_unknown_or_undecodable_images_stay_original() {
        let fitting = encoded(&noisy_rgb(512, 384), ImageFormat::Png);
        assert!(fitting.len() >= SOURCE_BYTES_MIN);
        assert!(downscale(Path::new("/x/fits.png"), &fitting, EDGE).is_none());

        let small = encoded(&noisy_rgb(1024, 20), ImageFormat::Jpeg);
        assert!(small.len() < SOURCE_BYTES_MIN);
        assert!(downscale(Path::new("/x/strip.jpg"), &small, EDGE).is_none());

        let large = encoded(&noisy_rgb(1024, 768), ImageFormat::Png);
        assert!(downscale(Path::new("/x/vector.svg"), &large, EDGE).is_none());
        assert!(downscale(Path::new("/x/animation.gif"), &large, EDGE).is_none());
        assert!(downscale(Path::new("/x/mislabeled.jpg"), &large, EDGE).is_none());
        let corrupt = vec![0_u8; SOURCE_BYTES_MIN];
        assert!(downscale(Path::new("/x/corrupt.png"), &corrupt, EDGE).is_none());
    }
}
