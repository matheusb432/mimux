//! Symbolic theme icons drawn as ready-colored pictures. GTK's GPU renderer colors a symbolic
//! icon by tinting a cached mask of its shapes, which on NVIDIA's driver can come out black in
//! one of the window's buffers and stay there, since GTK repaints only what changed. Rasterizing
//! the icon once on the CPU, in the colors the image's CSS gives it, leaves the GPU a plain
//! picture to draw.

use std::{cell::RefCell, collections::HashMap};

use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

/// Bounds the rasterized icons kept for reuse; reaching it starts the cache over.
const TEXTURES_MAX: usize = 64;

/// An image that shows one symbolic theme icon at a time, in the colors its CSS gives it, redrawn
/// whenever its scale changes so it stays sharp.
pub(crate) struct SymbolicIconImage {
    image: gtk4::Image,
    paintable: SymbolicIconPaintable,
}

impl SymbolicIconImage {
    pub(crate) fn new(size_px: i32) -> Self {
        let paintable = SymbolicIconPaintable::new();
        let image = gtk4::Image::builder()
            .pixel_size(size_px)
            .paintable(&paintable)
            .build();
        paintable.imp().image.set(Some(&image));
        image.connect_scale_factor_notify(WidgetExt::queue_draw);
        Self { image, paintable }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Image {
        &self.image
    }

    pub(crate) fn show(&self, icon_name: &'static str) {
        if self.paintable.imp().icon_name.replace(Some(icon_name)) != Some(icon_name) {
            self.paintable.invalidate_contents();
        }
    }
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct TextureKey {
    icon_name: &'static str,
    /// The symbolic colors' components, as bits so they can key the cache.
    colors: Vec<[u32; 4]>,
    size_px: i32,
    scale: i32,
}

thread_local! {
    static TEXTURES: RefCell<HashMap<TextureKey, gdk::Texture>> = RefCell::new(HashMap::new());
}

/// Draws `icon_name` from `image`'s icon theme at `size_px` logical pixels in `colors`, as a
/// cached picture rasterized at `image`'s scale, or as the theme draws it when rasterizing fails.
fn snapshot_icon(
    snapshot: &gtk4::Snapshot,
    image: &gtk4::Image,
    icon_name: &'static str,
    size_px: i32,
    colors: &[gdk::RGBA],
) {
    let key = TextureKey {
        icon_name,
        colors: colors
            .iter()
            .map(|color| {
                [color.red(), color.green(), color.blue(), color.alpha()].map(f32::to_bits)
            })
            .collect(),
        size_px,
        scale: image.scale_factor(),
    };
    let texture = TEXTURES
        .with_borrow(|textures| textures.get(&key).cloned())
        .or_else(|| {
            let texture = rasterize(image, &key, colors)
                .inspect_err(
                    |error| tracing::warn!(%error, icon_name, "rasterizing an icon failed"),
                )
                .ok()?;
            TEXTURES.with_borrow_mut(|textures| {
                if textures.len() >= TEXTURES_MAX {
                    textures.clear();
                }
                textures.insert(key.clone(), texture.clone());
            });
            Some(texture)
        });
    #[allow(clippy::cast_precision_loss)]
    let bounds = graphene::Rect::new(0.0, 0.0, size_px as f32, size_px as f32);
    match texture {
        Some(texture) => snapshot.append_texture(&texture, &bounds),
        None => theme_icon(image, &key).snapshot_symbolic(
            snapshot,
            f64::from(size_px),
            f64::from(size_px),
            colors,
        ),
    }
}

fn theme_icon(image: &gtk4::Image, key: &TextureKey) -> gtk4::IconPaintable {
    gtk4::IconTheme::for_display(&image.display()).lookup_icon(
        key.icon_name,
        &[],
        key.size_px,
        key.scale,
        image.direction(),
        gtk4::IconLookupFlags::empty(),
    )
}

fn rasterize(
    image: &gtk4::Image,
    key: &TextureKey,
    colors: &[gdk::RGBA],
) -> Result<gdk::Texture, glib::Error> {
    let size_px = key.size_px * key.scale;
    let snapshot = gtk4::Snapshot::new();
    theme_icon(image, key).snapshot_symbolic(
        &snapshot,
        f64::from(size_px),
        f64::from(size_px),
        colors,
    );
    #[allow(clippy::cast_precision_loss)]
    let viewport = graphene::Rect::new(0.0, 0.0, size_px as f32, size_px as f32);
    let node = snapshot
        .to_node()
        .unwrap_or_else(|| gsk::ContainerNode::new(&[]).upcast());
    let renderer = gsk::CairoRenderer::new();
    renderer.realize_for_display(&image.display())?;
    let texture = renderer.render_texture(&node, Some(&viewport));
    renderer.unrealize();
    Ok(texture)
}

glib::wrapper! {
    /// A symbolic paintable, so its image hands it the colors its CSS gives the icon.
    struct SymbolicIconPaintable(ObjectSubclass<imp::SymbolicIconPaintable>)
        @implements gdk::Paintable, gtk4::SymbolicPaintable;
}

impl SymbolicIconPaintable {
    fn new() -> Self {
        glib::Object::new()
    }
}

mod imp {
    use std::cell::Cell;

    use gtk4::{gdk, glib, prelude::*, subclass::prelude::*};

    use super::snapshot_icon;

    #[derive(Default)]
    pub(super) struct SymbolicIconPaintable {
        pub(super) icon_name: Cell<Option<&'static str>>,
        /// The image that shows it, whose display, scale, and direction pick the icon to draw.
        pub(super) image: glib::WeakRef<gtk4::Image>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SymbolicIconPaintable {
        const NAME: &'static str = "MimuxSymbolicIconPaintable";
        type Type = super::SymbolicIconPaintable;
        type Interfaces = (gdk::Paintable, gtk4::SymbolicPaintable);
    }

    impl ObjectImpl for SymbolicIconPaintable {}

    impl PaintableImpl for SymbolicIconPaintable {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            self.snapshot_symbolic(snapshot, width, height, &[]);
        }
    }

    impl gtk4::subclass::symbolic_paintable::SymbolicPaintableImpl for SymbolicIconPaintable {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            width: f64,
            height: f64,
            colors: &[gdk::RGBA],
        ) {
            let (Some(icon_name), Some(image), Some(snapshot)) = (
                self.icon_name.get(),
                self.image.upgrade(),
                snapshot.downcast_ref::<gtk4::Snapshot>(),
            ) else {
                return;
            };
            // Image sizes are whole pixels, well within i32.
            #[allow(clippy::cast_possible_truncation)]
            let size_px = width.min(height).round() as i32;
            snapshot_icon(snapshot, &image, icon_name, size_px, colors);
        }
    }
}
