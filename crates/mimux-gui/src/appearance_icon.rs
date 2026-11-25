//! Icons from the shared appearance catalog, drawn with Lucide's strokes in a profile's or
//! project's color as the PWA draws them.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::Hash,
    rc::Rc,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_models::{
    ProjectColor, ProjectIcon, appearance_icons::AppearanceIcon,
    profiles::appearance::ProfileAppearance, rgb_color::RgbColor,
};
use resvg::{tiny_skia, usvg};

/// Bounds the rasterized icons kept for reuse, at 9 KiB each for 24 logical pixels at scale 2. An
/// icon grid holds about 300 cells built, so it scrolls and changes color within this; rasterizing
/// one again takes about 45 µs.
const TEXTURES_MAX: usize = 512;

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

macro_rules! icon_bodies {
    ($(($id:literal, $label:literal, $icon:ident),)*) => {
        /// The SVG elements that draw each icon on Lucide's 24-pixel grid, in catalog order.
        static ICON_BODIES: &[&str] = &[$(icon_body!($icon),)*];
    };
}

mimux_models::appearance_icon_catalog!(icon_bodies);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct TextureKey {
    body: &'static str,
    rgb: [u8; 3],
    size_px: u16,
}

thread_local! {
    static TEXTURES: RefCell<RecentCache<TextureKey, gdk::Texture>> =
        RefCell::new(RecentCache::new(TEXTURES_MAX));
}

/// A project's `icon` in `color`, `size_px` logical pixels square.
pub(crate) fn project_icon(icon: &ProjectIcon, color: ProjectColor, size_px: i32) -> gtk4::Image {
    let image = AppearanceIconImage::new(size_px);
    image.show_project(icon, color);
    image.image
}

/// A profile's icon in its color, `size_px` logical pixels square.
pub(crate) fn profile_icon(appearance: ProfileAppearance, size_px: i32) -> gtk4::Image {
    let image = AppearanceIconImage::new(size_px);
    image.show_profile(appearance);
    image.image
}

/// An image that shows one catalog icon at a time, redrawn whenever its scale changes so its
/// strokes stay sharp.
#[derive(Clone)]
pub(crate) struct AppearanceIconImage {
    image: gtk4::Image,
    shown: Rc<Cell<Option<ShownIcon>>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct ShownIcon {
    body: &'static str,
    rgb: [u8; 3],
}

impl AppearanceIconImage {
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

    pub(crate) fn show_project(&self, icon: &ProjectIcon, color: ProjectColor) {
        self.show_body(project_icon_body(icon), RgbColor::from(color));
    }

    pub(crate) fn show_profile(&self, appearance: ProfileAppearance) {
        self.show(appearance.icon().into(), appearance.color().rgb());
    }

    pub(crate) fn show(&self, icon: AppearanceIcon, color: RgbColor) {
        self.show_body(icon_body(icon), color);
    }

    fn show_body(&self, body: &'static str, color: RgbColor) {
        let shown = Some(ShownIcon {
            body,
            rgb: color.components(),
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
            size_px: u16::try_from(image.pixel_size() * image.scale_factor()).ok()?,
        })
    });
    image.set_paintable(texture.as_ref());
}

fn icon_body(icon: AppearanceIcon) -> &'static str {
    ICON_BODIES[icon.catalog_index()]
}

/// What draws a project's `icon`, Lucide's circle-help for an ID the catalog lacks.
fn project_icon_body(icon: &ProjectIcon) -> &'static str {
    AppearanceIcon::find_by_id(icon.as_str()).map_or(icondata::LuCircleHelp.data, icon_body)
}

fn texture(key: TextureKey) -> Option<gdk::Texture> {
    TEXTURES.with_borrow_mut(|textures| {
        if let Some(texture) = textures.get(&key) {
            return Some(texture);
        }
        let texture = rasterize(key)
            .inspect_err(|error| tracing::warn!(%error, "drawing an icon failed"))
            .ok()?;
        textures.insert(key, texture.clone());
        Some(texture)
    })
}

/// Draws the icon on the CPU: GTK's own SVG loader takes about 2 ms an icon, and its GPU masks can
/// come out black, as [`crate::symbolic_icon`] describes.
fn rasterize(key: TextureKey) -> Result<gdk::Texture, IconRasterError> {
    let tree = usvg::Tree::from_str(&icon_svg(key), &usvg::Options::default())?;
    let size_px = u32::from(key.size_px);
    let mut pixmap =
        tiny_skia::Pixmap::new(size_px, size_px).ok_or(IconRasterError::Size(key.size_px))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let size = i32::from(key.size_px);
    Ok(gdk::MemoryTexture::new(
        size,
        size,
        gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &glib::Bytes::from_owned(pixmap.take()),
        usize::from(key.size_px) * 4,
    )
    .upcast())
}

#[derive(Debug, thiserror::Error)]
enum IconRasterError {
    #[error("reading its SVG")]
    Svg(#[from] usvg::Error),
    #[error("{0} pixels is no icon size")]
    Size(u16),
}

fn icon_svg(key: TextureKey) -> String {
    let TextureKey { body, rgb, size_px } = key;
    let [red, green, blue] = rgb;
    let color = format!("#{red:02x}{green:02x}{blue:02x}");
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size_px}\" height=\"{size_px}\" \
         viewBox=\"0 0 24 24\" fill=\"none\" color=\"{color}\" stroke=\"{color}\" \
         stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{body}</svg>"
    )
}

/// Keeps at most `entries_max` values, dropping the half used longest ago once it is full, so
/// what shows now stays while a longer list scrolls past.
struct RecentCache<K, V> {
    entries: HashMap<K, RecentEntry<V>>,
    entries_max: usize,
    uses: u64,
}

struct RecentEntry<V> {
    value: V,
    used: u64,
}

impl<K: Copy + Eq + Hash, V: Clone> RecentCache<K, V> {
    fn new(entries_max: usize) -> Self {
        Self {
            entries: HashMap::new(),
            entries_max,
            uses: 0,
        }
    }

    fn get(&mut self, key: &K) -> Option<V> {
        self.uses += 1;
        let entry = self.entries.get_mut(key)?;
        entry.used = self.uses;
        Some(entry.value.clone())
    }

    fn insert(&mut self, key: K, value: V) {
        if self.entries.len() >= self.entries_max {
            self.drop_least_recent_half();
        }
        self.uses += 1;
        self.entries.insert(
            key,
            RecentEntry {
                value,
                used: self.uses,
            },
        );
    }

    fn drop_least_recent_half(&mut self) {
        let mut used: Vec<u64> = self.entries.values().map(|entry| entry.used).collect();
        let middle = used.len() / 2;
        if middle == 0 {
            self.entries.clear();
            return;
        }
        let (_, oldest_kept, _) = used.select_nth_unstable(middle);
        let oldest_kept = *oldest_kept;
        self.entries.retain(|_, entry| entry.used >= oldest_kept);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_icons_fall_back_to_circle_help() {
        let icon = |id: &str| project_icon_body(&ProjectIcon::try_new(id.to_owned()).unwrap());
        assert_eq!(icon("folder-git-2"), icondata::LuFolderGit2.data);
        assert_eq!(
            icon("keyboard-tab"),
            mimux_models::appearance_icons::KEYBOARD_TAB_SVG
        );
        assert_eq!(icon("not-in-the-catalog"), icondata::LuCircleHelp.data);
    }

    #[test]
    fn every_catalog_icon_rasterizes_in_its_color() {
        let rgb = [0x4f, 0xc1, 0xb0];
        for icon in AppearanceIcon::all() {
            let texture = rasterize(TextureKey {
                body: icon_body(icon),
                rgb,
                size_px: 24,
            })
            .unwrap();
            assert_eq!((texture.width(), texture.height()), (24, 24));
            let mut downloader = gdk::TextureDownloader::new(&texture);
            downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
            let (bytes, _) = downloader.download_bytes();
            let solid: Vec<_> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[3] > 0x80)
                .collect();
            assert!(!solid.is_empty(), "{} drew nothing", icon.id());
            assert!(
                solid.iter().all(|pixel| pixel[..3]
                    .iter()
                    .zip(rgb)
                    .all(|(drawn, asked)| drawn.abs_diff(asked) <= 4)),
                "{} drew another color",
                icon.id()
            );
        }
    }

    #[test]
    fn a_full_cache_keeps_what_was_used_last() {
        let mut cache = RecentCache::new(4);
        for key in 0..4 {
            cache.insert(key, key);
        }
        assert_eq!(cache.get(&0), Some(0));
        cache.insert(4, 4);
        let kept: Vec<_> = (0..5).filter(|key| cache.get(key).is_some()).collect();
        assert_eq!(kept, [0, 3, 4]);
        for key in 5..100 {
            cache.insert(key, key);
            assert!(cache.entries.len() <= 4);
        }
    }
}
