//! Project icons from the shared appearance catalog, drawn with Lucide's strokes in the project's
//! color as the PWA draws them.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_models::{ProjectColor, ProjectIcon, rgb_color::RgbColor};

/// Bounds the rasterized icons kept for reuse; reaching it starts the cache over.
const TEXTURES_MAX: usize = 256;

macro_rules! icon_body {
    (KeyboardEscape) => {
        mimux_models::appearance_icons::KEYBOARD_ESCAPE_SVG
    };
    (KeyboardTab) => {
        mimux_models::appearance_icons::KEYBOARD_TAB_SVG
    };
    ($icon:ident) => {
        icondata::$icon.data
    };
}

macro_rules! project_icon_bodies {
    ($(($id:literal, $label:literal, $icon:ident),)*) => {
        /// Each catalog ID with the SVG elements that draw it on Lucide's 24-pixel grid.
        static PROJECT_ICON_BODIES: &[(&str, &str)] = &[$(($id, icon_body!($icon)),)*];
    };
}

mimux_models::appearance_icon_catalog!(project_icon_bodies);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct TextureKey {
    body: &'static str,
    rgb: [u8; 3],
    size_px: i32,
}

thread_local! {
    static TEXTURES: RefCell<HashMap<TextureKey, gdk::Texture>> = RefCell::new(HashMap::new());
}

/// `icon` in `color`, `size_px` logical pixels square.
pub(crate) fn project_icon(icon: &ProjectIcon, color: ProjectColor, size_px: i32) -> gtk4::Image {
    let image = ProjectIconImage::new(size_px);
    image.show(icon, color);
    image.image
}

/// An image that shows one project icon at a time, redrawn whenever its scale changes so its
/// strokes stay sharp.
pub(crate) struct ProjectIconImage {
    image: gtk4::Image,
    shown: Rc<Cell<Option<ShownIcon>>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct ShownIcon {
    body: &'static str,
    rgb: [u8; 3],
}

impl ProjectIconImage {
    pub(crate) fn new(size_px: i32) -> Self {
        let image = gtk4::Image::builder()
            .pixel_size(size_px)
            .valign(gtk4::Align::Center)
            .css_classes(["project-icon"])
            .build();
        let shown = Rc::new(Cell::new(None));
        let drawn = Rc::clone(&shown);
        image.connect_scale_factor_notify(move |image| draw(image, drawn.get()));
        Self { image, shown }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Image {
        &self.image
    }

    pub(crate) fn show(&self, icon: &ProjectIcon, color: ProjectColor) {
        let shown = Some(ShownIcon {
            body: icon_body(icon),
            rgb: RgbColor::from(color).components(),
        });
        if self.shown.replace(shown) != shown {
            draw(&self.image, shown);
        }
    }
}

fn draw(image: &gtk4::Image, shown: Option<ShownIcon>) {
    let texture = shown.and_then(|ShownIcon { body, rgb }| {
        texture(TextureKey {
            body,
            rgb,
            size_px: image.pixel_size() * image.scale_factor(),
        })
    });
    image.set_paintable(texture.as_ref());
}

/// The catalog entry that draws `icon`, or Lucide's circle-help for an ID the catalog lacks.
fn icon_body(icon: &ProjectIcon) -> &'static str {
    PROJECT_ICON_BODIES
        .iter()
        .find(|(id, _)| *id == icon.as_str())
        .map_or(icondata::LuCircleHelp.data, |(_, body)| body)
}

fn texture(key: TextureKey) -> Option<gdk::Texture> {
    TEXTURES.with_borrow_mut(|textures| {
        if let Some(texture) = textures.get(&key) {
            return Some(texture.clone());
        }
        let texture = gdk::Texture::from_bytes(&glib::Bytes::from_owned(icon_svg(key)))
            .inspect_err(|error| tracing::warn!(%error, "drawing a project icon failed"))
            .ok()?;
        if textures.len() >= TEXTURES_MAX {
            textures.clear();
        }
        textures.insert(key, texture.clone());
        Some(texture)
    })
}

fn icon_svg(key: TextureKey) -> Vec<u8> {
    let TextureKey { body, rgb, size_px } = key;
    let [red, green, blue] = rgb;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size_px}\" height=\"{size_px}\" \
         viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"#{red:02x}{green:02x}{blue:02x}\" \
         stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{body}</svg>"
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_icons_fall_back_to_circle_help() {
        let icon = |id: &str| icon_body(&ProjectIcon::try_new(id.to_owned()).unwrap());
        assert_eq!(icon("folder-git-2"), icondata::LuFolderGit2.data);
        assert_eq!(
            icon("keyboard-tab"),
            mimux_models::appearance_icons::KEYBOARD_TAB_SVG
        );
        assert_eq!(icon("not-in-the-catalog"), icondata::LuCircleHelp.data);
    }

    #[test]
    fn icons_rasterize_at_the_scaled_size() {
        let texture = texture(TextureKey {
            body: icondata::LuFolderGit2.data,
            rgb: [0x4f, 0xc1, 0xb0],
            size_px: 40,
        })
        .unwrap();
        assert_eq!((texture.width(), texture.height()), (40, 40));
    }
}
