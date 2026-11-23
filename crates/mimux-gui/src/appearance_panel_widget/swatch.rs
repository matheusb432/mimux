//! A theme's swatch chip, after the MUX-0287 grouped list pick: an "Aa" sample in the theme's
//! foreground on its background, then its palette's red through cyan.

use gtk4::{gdk, graphene, gsk, prelude::*};
use mimux_models::{ghostty::ThemeSwatch, rgb_color::RgbColor};

use crate::snapshot_area::{SnapshotArea, opaque_rgba};

const SAMPLE_WIDTH_PX: i32 = 26;
const ACCENT_WIDTH_PX: i32 = 7;
const HEIGHT_PX: i32 = 18;
const CORNER_RADIUS_PX: f32 = 4.0;
/// The chip's darker edge inside its corners.
const BORDER_PX: f32 = 1.0;
const BORDER: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.35);
/// Stands in for a palette color the theme leaves to the terminal's default palette.
const ACCENT_UNSET: RgbColor = RgbColor::from_rgb(0x55, 0x55, 0x5c);

/// The chip for `swatch`.
pub(super) fn theme_swatch(swatch: &ThemeSwatch) -> gtk4::Overlay {
    let accents = swatch.accents.map(|accent| accent.unwrap_or(ACCENT_UNSET));
    let background = swatch.background;
    let width_px = SAMPLE_WIDTH_PX + ACCENT_WIDTH_PX * i32::try_from(accents.len()).unwrap_or(0);
    let area = SnapshotArea::new(width_px, HEIGHT_PX, move |snapshot, size, _| {
        let chip = gsk::RoundedRect::from_rect(
            graphene::Rect::new(0.0, 0.0, size.width(), size.height()),
            CORNER_RADIUS_PX,
        );
        snapshot.push_rounded_clip(&chip);
        // Chip widths are a few dozen pixels, well within f32.
        #[allow(clippy::cast_precision_loss)]
        let (sample, accent) = (SAMPLE_WIDTH_PX as f32, ACCENT_WIDTH_PX as f32);
        snapshot.append_color(
            &opaque_rgba(background),
            &graphene::Rect::new(0.0, 0.0, sample, size.height()),
        );
        for (position, color) in accents.iter().enumerate() {
            let left = accent.mul_add(f32::from(u8::try_from(position).unwrap_or(0)), sample);
            snapshot.append_color(
                &opaque_rgba(*color),
                &graphene::Rect::new(left, 0.0, accent, size.height()),
            );
        }
        snapshot.pop();
        snapshot.append_border(&chip, &[BORDER_PX; 4], &[BORDER; 4]);
    });
    let sample = gtk4::Label::builder()
        .use_markup(true)
        .label(format!(
            "<span foreground=\"{}\">Aa</span>",
            hex(swatch.foreground)
        ))
        .width_request(SAMPLE_WIDTH_PX)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .css_classes(["theme-swatch-sample"])
        .build();
    let overlay = gtk4::Overlay::builder()
        .child(&area)
        .valign(gtk4::Align::Center)
        .css_classes(["theme-swatch"])
        .build();
    overlay.add_overlay(&sample);
    overlay
}

fn hex(color: RgbColor) -> String {
    let [red, green, blue] = color.components();
    format!("#{red:02x}{green:02x}{blue:02x}")
}
