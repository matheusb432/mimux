//! Icons from the shared appearance catalog, drawn with Lucide's strokes in a profile's or
//! project's color as the PWA draws them.

use std::{cell::RefCell, collections::HashMap, hash::Hash};

use gtk4::{gdk, glib, prelude::*};
use mimux_models::{
    ProjectColor, ProjectIcon, appearance_icons::AppearanceIcon, rgb_color::RgbColor,
};
use resvg::{tiny_skia, usvg};

/// Bounds the rasterized icons kept for reuse, at 8 KiB each for an icon grid's cell at scale 2.
/// The grid holds about 450 cells built, so this keeps them in two colors; rasterizing one again
/// takes about 45 µs.
pub const TEXTURES_MAX: usize = 1024;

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
pub struct ColoredIcon {
    body: &'static str,
    rgb: [u8; 3],
}

impl ColoredIcon {
    #[must_use]
    pub fn new(icon: AppearanceIcon, color: RgbColor) -> Self {
        Self {
            body: icon_body(icon),
            rgb: color.components(),
        }
    }

    #[must_use]
    pub fn from_project(icon: &ProjectIcon, color: ProjectColor) -> Self {
        Self {
            body: project_icon_body(icon),
            rgb: RgbColor::from(color).components(),
        }
    }

    #[must_use]
    pub fn texture(self, size_px: u16) -> Option<gdk::Texture> {
        let key = TextureKey {
            icon: self,
            size_px,
        };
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

    /// Cache the desktop PNG across quake redraws.
    pub(crate) fn desktop_png(self) -> Option<glib::Bytes> {
        PROJECT_PNGS.with_borrow_mut(|icons| {
            if let Some(bytes) = icons.get(&self) {
                return Some(bytes);
            }
            let bytes = self.texture(32)?.save_to_png_bytes();
            icons.insert(self, bytes.clone());
            Some(bytes)
        })
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct TextureKey {
    icon: ColoredIcon,
    size_px: u16,
}

thread_local! {
    static TEXTURES: RefCell<RecentCache<TextureKey, gdk::Texture>> =
        RefCell::new(RecentCache::new(TEXTURES_MAX));
    static PROJECT_PNGS: RefCell<RecentCache<ColoredIcon, glib::Bytes>> =
        RefCell::new(RecentCache::new(TEXTURES_MAX));
}

fn icon_body(icon: AppearanceIcon) -> &'static str {
    ICON_BODIES[icon.catalog_index()]
}

/// What draws a project's `icon`, Lucide's circle-help for an ID the catalog lacks.
fn project_icon_body(icon: &ProjectIcon) -> &'static str {
    AppearanceIcon::find_by_id(icon.as_str()).map_or(icondata::LuCircleHelp.data, icon_body)
}

/// Draw on the CPU because GTK's SVG loader can produce black GPU masks.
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
    let TextureKey { icon, size_px } = key;
    let ColoredIcon { body, rgb } = icon;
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
        let color = RgbColor::from_rgb(0x4f, 0xc1, 0xb0);
        for icon in AppearanceIcon::all() {
            let texture = rasterize(TextureKey {
                icon: ColoredIcon::new(icon, color),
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
                    .zip(color.components())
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
