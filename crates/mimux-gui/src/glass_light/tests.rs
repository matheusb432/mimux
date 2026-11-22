use std::time::{Duration, Instant};

use gtk4::{glib, prelude::*};
use mimux_models::ghostty::config::GhosttyConfig;

use super::*;
use crate::{
    glass_look::{self, GlassLook},
    overlay_layer::OverlayLayer,
    style::{self, ChromeColors},
    top_bar,
    window_header::WindowHeader,
};

/// Bounds the wait for the test window to lay out and draw a change.
const SETTLE_DURATION_MAX: Duration = Duration::from_secs(5);
/// Long enough for a restyled window to draw again.
const RESTYLE_DURATION: Duration = Duration::from_millis(300);

fn light() -> GlassLight {
    GlassLight {
        hairline_alpha: 0.25,
        sheen_alpha: 0.5,
        sheen_height_px: 30,
        edge_alpha: 0.125,
        edge_glow_alpha: 0.75,
        edge_glow_width_px: 12,
        grain_alpha: 0.05,
        button_hover_fill_alpha: 1.0,
    }
}

/// The rule for `selector` in `rules`, from its selector to its closing brace.
fn rule<'a>(rules: &'a str, selector: &str) -> &'a str {
    let start = rules.find(&format!("{selector} {{")).unwrap();
    let end = start + rules[start..].find('}').unwrap() + 1;
    &rules[start..end]
}

/// Whether `css` holds a placeholder the templates name, such as `{sheen}`.
fn has_placeholder(css: &str) -> bool {
    css.match_indices('{')
        .any(|(index, _)| css[index + 1..].starts_with(|next: char| next.is_ascii_lowercase()))
}

#[test]
fn the_lit_rules_carry_each_value_in_css_units() {
    let rules = GlassPaint::lit(light(), "data:image/png;base64,AAAA".to_owned()).rules();
    assert_eq!(
        rule(&rules, ".window-top-bar"),
        ".window-top-bar {\n  \
         border-bottom: 1px solid rgba(255, 255, 255, 0.125);\n  \
         background-image:\n    \
         linear-gradient(to bottom, rgba(255, 255, 255, 0.5), alpha(white, 0) 30px),\n    \
         linear-gradient(to top, rgba(255, 255, 255, 0.75), alpha(white, 0) 12px),\n    \
         url(\"data:image/png;base64,AAAA\");\n  \
         box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.25), 0 1px 0 rgba(0, 0, 0, 0.3);\n\
         }"
    );
    let palette = rule(&rules, ".palette");
    assert!(palette.contains("border: 1px solid rgba(255, 255, 255, 0.125);"));
    assert!(palette.contains("box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.25), "));
}

#[test]
fn the_unlit_rules_draw_no_light_and_the_unlit_edges() {
    let rules = unlit_stylesheet();
    assert_eq!(
        rule(&rules, ".window-top-bar"),
        ".window-top-bar {\n  \
         border-bottom: 1px solid rgba(255, 255, 255, 0.12);\n  \
         background-image:\n    \
         linear-gradient(to bottom, rgba(255, 255, 255, 0), alpha(white, 0) 0px),\n    \
         linear-gradient(to top, rgba(255, 255, 255, 0), alpha(white, 0) 0px),\n    \
         image(transparent);\n  \
         box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0), 0 1px 0 rgba(0, 0, 0, 0.3);\n\
         }"
    );
    let palette = rule(&rules, ".palette");
    assert!(palette.contains("border: 1px solid rgba(255, 255, 255, 0.14);"));
    assert!(palette.contains("box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.16), "));
}

/// GTK parses a custom property's `var()` again each time it restyles a node, so the light's
/// rules write every value out.
#[test]
fn the_glass_rules_and_header_buttons_write_every_value_out() {
    let stylesheets = [
        unlit_stylesheet(),
        GlassPaint::lit(light(), "data:image/png;base64,AAAA".to_owned()).rules(),
        light().header_buttons(),
    ];
    for css in stylesheets {
        assert!(!has_placeholder(&css), "a placeholder is left in:\n{css}");
        assert!(
            !css.contains("var("),
            "a custom property is read in:\n{css}"
        );
    }
    assert!(
        light()
            .header_buttons()
            .contains("alpha(rgba(255, 255, 255, 1), 1.6)")
    );
}

/// A window holding the session window's header in its top bar over an empty stage, in the
/// window's stylesheet and glass tint, with the window controls the owner's GNOME shows.
struct TopBarWindow {
    window: gtk4::Window,
    view: libadwaita::ToolbarView,
    _header: WindowHeader,
}

impl TopBarWindow {
    fn open() -> Self {
        gtk4::init().unwrap();
        libadwaita::init().unwrap();
        let display = gdk::Display::default().unwrap();
        gtk4::Settings::for_display(&display)
            .set_gtk_decoration_layout(Some(":minimize,maximize,close"));
        style::load(
            &display,
            ChromeColors::from_config(&GhosttyConfig::default()),
        );
        glass_look::load_tint(&display, GlassLook::SMOKED);
        let header = WindowHeader::new(
            &OverlayLayer::new(),
            "app.select-profile".to_owned(),
            || {},
            || {},
            crate::window_header::HeaderPanelToggles::ignored(),
        );
        let stage = gtk4::Box::builder().vexpand(true).build();
        let view = top_bar::new(&[header.widget().upcast_ref()], &stage, |_| {});
        let window = gtk4::Window::builder()
            .decorated(false)
            .default_width(640)
            .default_height(200)
            .child(&view)
            .build();
        window.present();
        settle(|| view.is_mapped() && top_bar::height(&view) > 0);
        Self {
            window,
            view,
            _header: header,
        }
    }

    /// The top bar as it draws now, in logical pixels.
    fn top_bar(&self) -> Picture {
        let deadline = Instant::now() + RESTYLE_DURATION;
        settle(|| Instant::now() >= deadline);
        let (width, height) = (self.view.width(), self.view.height());
        let paintable = gtk4::WidgetPaintable::new(Some(&self.view));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        let node = snapshot.to_node().unwrap();
        let texture = self.window.renderer().unwrap().render_texture(&node, None);
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8Premultiplied);
        let (bytes, stride) = downloader.download_bytes();
        Picture {
            bytes: bytes.to_vec(),
            stride,
            width: usize::try_from(texture.width()).unwrap(),
            height: usize::try_from(top_bar::height(&self.view)).unwrap(),
        }
    }
}

/// Runs the main loop until `done`, for at most [`SETTLE_DURATION_MAX`].
fn settle(done: impl Fn() -> bool) {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + SETTLE_DURATION_MAX;
    while !done() && Instant::now() < deadline {
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Premultiplied RGBA rows.
struct Picture {
    bytes: Vec<u8>,
    stride: usize,
    width: usize,
    height: usize,
}

impl Picture {
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let start = y * self.stride + x * 4;
        [0, 1, 2, 3].map(|channel| self.bytes[start + channel])
    }

    /// The pixel's brightness, as the sum of its premultiplied color channels.
    fn brightness(&self, x: usize, y: usize) -> u32 {
        self.pixel(x, y)[..3]
            .iter()
            .map(|&channel| u32::from(channel))
            .sum()
    }

    /// The mean brightness of row `y` across the band's empty middle, between the header's
    /// buttons at either end.
    fn middle_mean(&self, y: usize) -> f64 {
        let columns = self.width * 2 / 5..self.width * 3 / 5;
        let count = columns.len();
        let sum: u32 = columns.map(|x| self.brightness(x, y)).sum();
        f64::from(sum) / f64::from(u32::try_from(count).unwrap())
    }

    /// How many pixels differ in brightness from the pixel beside them along row `y` across
    /// the band's empty middle.
    fn middle_changes(&self, y: usize) -> usize {
        (self.width * 2 / 5..self.width * 3 / 5)
            .filter(|&x| self.brightness(x, y) != self.brightness(x + 1, y))
            .count()
    }

    /// How many pixels in the band are strongly red.
    fn red_pixels(&self) -> usize {
        (0..self.height)
            .flat_map(|y| (0..self.width).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let [red, green, blue, alpha] = self.pixel(x, y);
                alpha > 128 && red > 180 && green < 90 && blue < 90
            })
            .count()
    }
}

#[test]
#[ignore = "requires GTK on a private display"]
fn the_light_draws_its_hairline_sheen_and_grain_on_the_top_bar_without_a_blur_beneath() {
    let window = TopBarWindow::open();
    let unlit = window.top_bar();
    let display = gdk::Display::default().unwrap();
    load(&display, GlassLight::WINDOW);
    let lit = window.top_bar();
    let middle = lit.height / 2;
    assert!(
        lit.middle_mean(0) > unlit.middle_mean(0) + 20.0,
        "the top edge's hairline: lit {}, unlit {}",
        lit.middle_mean(0),
        unlit.middle_mean(0)
    );
    assert!(
        lit.middle_mean(4) > unlit.middle_mean(4) + 5.0,
        "the sheen below it: lit {}, unlit {}",
        lit.middle_mean(4),
        unlit.middle_mean(4)
    );
    assert_eq!(unlit.middle_changes(middle), 0);
    assert!(
        lit.middle_changes(middle) > lit.width / 10,
        "the grain changes {} of the row's pixels",
        lit.middle_changes(middle)
    );
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_gtk_theme_cannot_repaint_the_headers_buttons() {
    let window = TopBarWindow::open();
    let display = gdk::Display::default().unwrap();
    let theme = gtk4::CssProvider::new();
    theme.load_from_string(
        "headerbar button, windowcontrols button, windowcontrols button > image { \
           background: rgb(255, 0, 0); color: rgb(255, 0, 0); border: 3px solid rgb(255, 0, 0); \
           box-shadow: 0 0 0 3px rgb(255, 0, 0); outline: 3px solid rgb(255, 0, 0); } \
         button label { color: rgb(255, 0, 0); }",
    );
    gtk4::style_context_add_provider_for_display(
        &display,
        &theme,
        gtk4::STYLE_PROVIDER_PRIORITY_USER,
    );
    assert!(
        window.top_bar().red_pixels() > 0,
        "the theme paints nothing"
    );
    load(&display, GlassLight::WINDOW);
    assert_eq!(window.top_bar().red_pixels(), 0);
}
