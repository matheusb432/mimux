//! The frost grain: a still tile of noise the glass repeats over its tint and under its content,
//! so the glass reads as a material over dark or flat pictures. The tile is the same on every
//! start, and GTK uploads it once and draws it without redrawing anything.

use gtk4::{gdk, glib, prelude::*};

/// The tile's side in texels, one per logical pixel. A multiple of 4 spans a whole number of
/// device pixels at 125%, 150%, and 200%, so the repeats meet on pixel edges there.
pub(super) const TILE_SIDE_PX: u16 = 128;
const _: () = assert!(TILE_SIDE_PX.is_multiple_of(4));
/// Seeds the noise, so every start draws the same grain.
const SEED: u64 = 0x6d69_6d75_785f_6772;
const TEXEL_BYTES: usize = 4;

/// The tile's texels as rows of straight-alpha RGBA: white and black specks, about as many of
/// each, whose alpha reaches `alpha_max`, so the grain leaves the glass's brightness about as it
/// was. Faint specks are commoner than strong ones.
pub(super) fn texels(alpha_max: f32) -> Vec<u8> {
    let alpha_max = alpha_max.clamp(0.0, 1.0);
    let count = usize::from(TILE_SIDE_PX).pow(2);
    let mut state = SEED;
    let mut texels = Vec::with_capacity(count * TEXEL_BYTES);
    for _ in 0..count {
        // Two uniform draws, centered on zero, give a triangular spread.
        let level = unit(&mut state) + unit(&mut state) - 1.0;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the alpha lies within 0 to 255"
        )]
        let alpha = (level.abs() * alpha_max * 255.0).round() as u8;
        let channel = if level >= 0.0 { u8::MAX } else { 0 };
        texels.extend([channel, channel, channel, alpha]);
    }
    texels
}

/// The tile as a PNG `data:` URL, which a stylesheet's `url()` reads without a file.
pub(super) fn data_url(alpha_max: f32) -> String {
    let side = i32::from(TILE_SIDE_PX);
    let texture = gdk::MemoryTexture::new(
        side,
        side,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(texels(alpha_max)),
        usize::from(TILE_SIDE_PX) * TEXEL_BYTES,
    );
    let png = texture.save_to_png_bytes();
    format!("data:image/png;base64,{}", glib::base64_encode(&png))
}

/// The next of `SplitMix64`'s numbers from `state`, as a fraction from 0 to 1.
fn unit(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut mixed = *state;
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^= mixed >> 31;
    let high = u16::try_from(mixed >> 48).unwrap_or(u16::MAX);
    f32::from(high) / 65_536.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alphas(texels: &[u8]) -> impl Iterator<Item = (bool, u8)> + '_ {
        texels
            .as_chunks::<TEXEL_BYTES>()
            .0
            .iter()
            .map(|[red, _, _, alpha]| (*red == u8::MAX, *alpha))
    }

    #[test]
    fn the_tile_is_the_same_each_time_and_covers_its_side() {
        let tile = texels(0.05);
        assert_eq!(tile, texels(0.05));
        assert_eq!(tile.len(), 128 * 128 * 4);
        assert!(
            tile.as_chunks::<4>()
                .0
                .iter()
                .all(|[red, green, blue, _]| red == green
                    && green == blue
                    && (*red == 0 || *red == 255))
        );
    }

    #[test]
    fn specks_reach_the_alpha_and_lighten_about_as_much_as_they_darken() {
        let tile = texels(0.1);
        let strongest = alphas(&tile).map(|(_, alpha)| alpha).max().unwrap();
        // 0.1 of 255, reached by a draw within a few hundredths of either end.
        assert!(
            (24..=26).contains(&strongest),
            "strongest speck {strongest}"
        );
        let (light, dark): (Vec<_>, Vec<_>) = alphas(&tile).partition(|(white, _)| *white);
        let sum = |specks: &[(bool, u8)]| {
            specks
                .iter()
                .map(|(_, alpha)| u32::from(*alpha))
                .sum::<u32>()
        };
        let (light, dark) = (sum(&light), sum(&dark));
        assert!(
            light.abs_diff(dark) * 20 < light + dark,
            "light {light}, dark {dark}"
        );
    }

    #[test]
    fn no_grain_leaves_every_texel_clear() {
        assert!(alphas(&texels(0.0)).all(|(_, alpha)| alpha == 0));
    }
}
