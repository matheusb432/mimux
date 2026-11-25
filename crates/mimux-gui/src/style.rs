//! The session window's stylesheet, with the colors its chrome takes from the terminal.

use std::{cell::Cell, fmt::Write as _};

use gtk4::{gdk, prelude::*};
use mimux_models::{
    ghostty::config::{BackgroundOpacity, GhosttyConfig},
    rgb_color::RgbColor,
};

use crate::glass_light;

const STYLESHEET: &str = concat!(
    include_str!("style.css"),
    include_str!("file_viewer_card.css"),
    include_str!("branches_panel.css"),
    include_str!("look_picker.css"),
    include_str!("catalog_editor_view.css"),
);
/// The style class that gives a GTK window its opaque background.
const WINDOW_BACKGROUND_CLASS: &str = "background";
/// The palette entry the chrome takes its accent from: blue, in the ANSI order themes follow.
const ACCENT_PALETTE_INDEX: u8 = 4;
/// The accent when the configuration sets no palette entry for it, as the stylesheet's own blue.
const ACCENT_DEFAULT: RgbColor = RgbColor::from_rgb(120, 174, 237);
/// How far cards and lists lift the terminal background toward its foreground.
const CARD_LIFT: f64 = 0.08;

/// The colors the window's chrome takes from the terminal's configuration, so the tab row, the
/// header, the quake's list, and the cards read as part of the terminal rather than of the GTK
/// theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChromeColors {
    background: RgbColor,
    foreground: RgbColor,
    accent: RgbColor,
    opacity: BackgroundOpacity,
}

impl ChromeColors {
    pub(crate) fn from_config(config: &GhosttyConfig) -> Self {
        Self {
            background: config.background,
            foreground: config.foreground,
            accent: config
                .palette
                .get(ACCENT_PALETTE_INDEX)
                .unwrap_or(ACCENT_DEFAULT),
            opacity: config.background_opacity,
        }
    }

    pub(crate) fn is_opaque(self) -> bool {
        self.opacity >= BackgroundOpacity::OPAQUE
    }

    /// The named colors the stylesheet's rules use:
    ///
    /// - `mimux_terminal`, the terminal background at its opacity, behind the header, the tab row,
    ///   and the empty page, so they continue the terminal and a translucent terminal's chrome
    ///   stays as translucent;
    /// - `mimux_terminal_solid`, the same without its opacity, for a dragged tab;
    /// - `mimux_card`, the opaque surface of cards and lists;
    /// - `mimux_text`, the terminal foreground, which the rules fade for secondary text, hover, and
    ///   selection;
    /// - `mimux_accent`, the palette's blue, for the current row and the actions to take.
    fn named_colors(self) -> String {
        let opacity = self.opacity.value();
        let card = mix(self.background, self.foreground, CARD_LIFT);
        [
            ("mimux_terminal", rgba(self.background, opacity)),
            ("mimux_terminal_solid", rgba(self.background, 1.0)),
            ("mimux_card", rgba(card, 1.0)),
            ("mimux_text", rgba(self.foreground, 1.0)),
            ("mimux_accent", rgba(self.accent, 1.0)),
        ]
        .into_iter()
        .fold(String::new(), |mut named, (name, color)| {
            let _ = writeln!(named, "@define-color {name} {color};");
            named
        })
    }
}

/// `from` moved `amount`, from 0 to 1, of the way to `to`.
fn mix(from: RgbColor, to: RgbColor, amount: f64) -> RgbColor {
    let [from, to] = [from.components(), to.components()];
    let channel = |index: usize| {
        let (from, to) = (f64::from(from[index]), f64::from(to[index]));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a mix of two channels stays within 0 to 255"
        )]
        let mixed = (from + (to - from) * amount).round().clamp(0.0, 255.0) as u8;
        mixed
    };
    RgbColor::from_rgb(channel(0), channel(1), channel(2))
}

fn rgba(color: RgbColor, alpha: f64) -> String {
    let [red, green, blue] = color.components();
    format!("rgba({red}, {green}, {blue}, {alpha})")
}

/// The stylesheet [`load`] added to a display, and the colors it holds.
pub(crate) struct Stylesheet {
    provider: gtk4::CssProvider,
    colors: Cell<ChromeColors>,
}

/// Adds the stylesheet to `display`; [`set_colors`] changes its colors later.
///
/// The stylesheet outranks the user's `gtk.css`, where a full theme such as Sweet can land with
/// rules like `* { padding: 0; }` that would otherwise strip the window's own spacing.
pub(crate) fn load(display: &gdk::Display, colors: ChromeColors) -> Stylesheet {
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(&css(colors));
    gtk4::style_context_add_provider_for_display(
        display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
    );
    Stylesheet {
        provider,
        colors: Cell::new(colors),
    }
}

/// Takes `stylesheet`, which [`load`] added, off `display`.
pub(crate) fn unload(display: &gdk::Display, stylesheet: &Stylesheet) {
    gtk4::style_context_remove_provider_for_display(display, &stylesheet.provider);
}

/// Restyles `stylesheet` for a reloaded configuration's `colors`. Colors it already holds leave
/// it alone, since parsing the stylesheet again restyles every widget of the display.
pub(crate) fn set_colors(stylesheet: &Stylesheet, colors: ChromeColors) {
    if stylesheet.colors.replace(colors) != colors {
        stylesheet.provider.load_from_string(&css(colors));
    }
}

fn css(colors: ChromeColors) -> String {
    format!(
        "{}{STYLESHEET}\n{}",
        colors.named_colors(),
        glass_light::unlit_stylesheet(),
    )
}

/// As Ghostty's windows do, a translucent terminal background drops the window's own.
pub(crate) fn show_window_background(window: &impl IsA<gtk4::Widget>, colors: ChromeColors) {
    if colors.is_opaque() {
        window.add_css_class(WINDOW_BACKGROUND_CLASS);
    } else {
        window.remove_css_class(WINDOW_BACKGROUND_CLASS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom_one_dark() -> GhosttyConfig {
        let mut config = GhosttyConfig {
            background: RgbColor::from_rgb(0x21, 0x25, 0x2b),
            foreground: RgbColor::from_rgb(0xe6, 0xed, 0xf3),
            background_opacity: BackgroundOpacity::try_new(0.82).unwrap(),
            ..GhosttyConfig::default()
        };
        config
            .palette
            .set(ACCENT_PALETTE_INDEX, RgbColor::from_rgb(0x61, 0xaf, 0xef));
        config
    }

    fn named(colors: ChromeColors) -> Vec<String> {
        colors.named_colors().lines().map(str::to_owned).collect()
    }

    #[test]
    fn the_chrome_takes_the_terminal_background_at_its_opacity_and_cards_lift_it() {
        assert_eq!(
            named(ChromeColors::from_config(&atom_one_dark())),
            [
                "@define-color mimux_terminal rgba(33, 37, 43, 0.82);",
                "@define-color mimux_terminal_solid rgba(33, 37, 43, 1);",
                "@define-color mimux_card rgba(49, 53, 59, 1);",
                "@define-color mimux_text rgba(230, 237, 243, 1);",
                "@define-color mimux_accent rgba(97, 175, 239, 1);",
            ]
        );
    }

    /// GTK parses a custom property's `var()` again each time it restyles a node, which made
    /// every frame of a panel's motion parse the glass's gradients again.
    #[test]
    fn the_stylesheet_reads_no_custom_property() {
        let css = css(ChromeColors::from_config(&atom_one_dark()));
        assert!(!css.contains("var("));
    }

    #[test]
    fn without_a_blue_in_the_palette_the_accent_is_the_stylesheets_own() {
        let mut config = atom_one_dark();
        config.palette = GhosttyConfig::default().palette;
        assert_eq!(ChromeColors::from_config(&config).accent, ACCENT_DEFAULT);
    }
}
