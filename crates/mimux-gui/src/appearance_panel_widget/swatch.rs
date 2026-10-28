//! A theme's swatch chip, after the MUX-0287 grouped list pick: an "Aa" sample in the theme's
//! foreground on its background, then its palette's red through cyan.

use gtk4::prelude::*;
use mimux_models::{ghostty::ThemeSwatch, rgb_color::RgbColor};

const SAMPLE_WIDTH_PX: i32 = 26;
const ACCENT_WIDTH_PX: i32 = 7;
const HEIGHT_PX: i32 = 18;
const CORNER_RADIUS_PX: f64 = 4.0;
/// Stands in for a palette color the theme leaves to the terminal's default palette.
const ACCENT_UNSET: RgbColor = RgbColor::from_rgb(0x55, 0x55, 0x5c);

/// The chip for `swatch`.
pub(super) fn theme_swatch(swatch: &ThemeSwatch) -> gtk4::Overlay {
    let accents = swatch.accents.map(|accent| accent.unwrap_or(ACCENT_UNSET));
    let background = swatch.background;
    let area = gtk4::DrawingArea::builder()
        .content_width(
            SAMPLE_WIDTH_PX + ACCENT_WIDTH_PX * i32::try_from(accents.len()).unwrap_or(0),
        )
        .content_height(HEIGHT_PX)
        .build();
    area.set_draw_func(move |_, context, width, height| {
        let (width, height) = (f64::from(width), f64::from(height));
        rounded_rectangle(context, width, height, CORNER_RADIUS_PX);
        context.clip();
        fill(context, background, 0.0, f64::from(SAMPLE_WIDTH_PX), height);
        for (position, accent) in accents.iter().enumerate() {
            let left = f64::from(SAMPLE_WIDTH_PX)
                + f64::from(ACCENT_WIDTH_PX) * f64::from(u8::try_from(position).unwrap_or(0));
            fill(context, *accent, left, f64::from(ACCENT_WIDTH_PX), height);
        }
        rounded_rectangle(context, width, height, CORNER_RADIUS_PX);
        context.set_source_rgba(0.0, 0.0, 0.0, 0.35);
        context.set_line_width(2.0);
        if let Err(error) = context.stroke() {
            eprintln!("drawing a theme swatch: {error}");
        }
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

fn fill(context: &gtk4::cairo::Context, color: RgbColor, left: f64, width: f64, height: f64) {
    let [red, green, blue] = color.components();
    context.set_source_rgb(
        f64::from(red) / 255.0,
        f64::from(green) / 255.0,
        f64::from(blue) / 255.0,
    );
    context.rectangle(left, 0.0, width, height);
    if let Err(error) = context.fill() {
        eprintln!("drawing a theme swatch: {error}");
    }
}

fn rounded_rectangle(context: &gtk4::cairo::Context, width: f64, height: f64, radius: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    context.new_sub_path();
    context.arc(width - radius, radius, radius, -FRAC_PI_2, 0.0);
    context.arc(width - radius, height - radius, radius, 0.0, FRAC_PI_2);
    context.arc(radius, height - radius, radius, FRAC_PI_2, PI);
    context.arc(radius, radius, radius, PI, 3.0 * FRAC_PI_2);
    context.close_path();
}

fn hex(color: RgbColor) -> String {
    let [red, green, blue] = color.components();
    format!("#{red:02x}{green:02x}{blue:02x}")
}
