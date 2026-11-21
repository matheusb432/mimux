//! The widget the terminal shows in. `GtkGLArea` sizes its framebuffer at the widget's whole
//! scale factor, which under fractional scaling, such as 150%, rounds up to 2, so GTK scales its
//! picture down to the surface and softens text. The canvas covers the scale GDK draws its surface
//! at instead: it finds the device pixels the widget covers, both edges rounded to whole pixels,
//! has its frames drawn at exactly that size, and draws each over exactly those pixels, so GTK
//! maps each texel to one pixel at whole and fractional scales alike.
//!
//! A [frame source](FrameSource), the terminal's [render thread](crate::render_thread), draws its
//! frames. The canvas tells the source the pixels it covers as soon as it is allocated, and in
//! each snapshot GTK takes of it shows the newest frame the source hands it, or the last one again.
//! Its resize handlers run within the snapshot, before it takes a frame, when the canvas covers
//! other pixels than in its last snapshot. A frame drawn for other pixels, as when the source
//! missed a resize, shows at its own size from the canvas's corner. Without a context the canvas
//! draws the error that kept it from rendering, as `GtkGLArea` does.

use std::{cell::RefCell, future::Future, pin::Pin, rc::Rc, sync::Arc};

use gtk4::{gdk, glib, graphene, pango, prelude::*, subclass::prelude::*};

use crate::{
    frame_probe::FrameProbe,
    surface_layout::{FramebufferScale, SurfacePixels},
};

type CanvasHandler = Rc<dyn Fn(&TerminalCanvas, SurfacePixels)>;

/// What draws a canvas's frames.
pub(crate) trait FrameSource {
    /// Notes that the canvas covers `pixels` from now on.
    fn pixels_changed(&self, pixels: SurfacePixels);

    /// The texture of the newest frame for the canvas, rows from the bottom up as GL draws them;
    /// `None` keeps the one it shows.
    fn take_frame(&self, canvas: &TerminalCanvas) -> Option<gdk::Texture>;

    /// Resolves once a frame of everything asked of the source so far was drawn.
    fn frame_drawn(&self) -> Pin<Box<dyn Future<Output = ()>>>;

    /// Has `probe` hear the stages of each frame from the next one on, or no probe.
    fn set_probe(&self, probe: Option<Arc<dyn FrameProbe>>);
}

glib::wrapper! {
    pub(crate) struct TerminalCanvas(ObjectSubclass<imp::TerminalCanvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TerminalCanvas {
    /// An expanding canvas that takes the keyboard when clicked.
    pub(crate) fn new() -> Self {
        glib::Object::builder()
            .property("hexpand", true)
            .property("vexpand", true)
            .property("focusable", true)
            .property("focus-on-click", true)
            .build()
    }

    /// Shows the frames `source` draws from now on, or none.
    pub(crate) fn set_frame_source(&self, source: Option<Rc<dyn FrameSource>>) {
        self.imp().source.replace(source);
        self.queue_draw();
    }

    /// Runs `resize` within the snapshot before a frame that covers other pixels than the last,
    /// or the first frame after the canvas realized, with that frame's pixels.
    pub(crate) fn connect_resize(&self, resize: impl Fn(&Self, SurfacePixels) + 'static) {
        self.imp()
            .resize_handlers
            .borrow_mut()
            .push(Rc::new(resize));
    }

    /// Has `probe` hear the stages of each frame from the next one on, or no probe.
    pub(crate) fn set_frame_probe(&self, probe: Option<Arc<dyn FrameProbe>>) {
        if let Some(source) = self.imp().source.borrow().clone() {
            source.set_probe(probe);
        }
    }

    /// Resolves once the frame source drew a frame of everything asked of it so far, as a
    /// picture of the window taken next wants; at once without a source.
    pub(crate) fn frame_drawn(&self) -> Pin<Box<dyn Future<Output = ()>>> {
        match self.imp().source.borrow().clone() {
            Some(source) => source.frame_drawn(),
            None => Box::pin(std::future::ready(())),
        }
    }

    /// Draws `error` in place of frames from now on, or frames again without one.
    pub(crate) fn set_error(&self, error: Option<&glib::Error>) {
        self.imp().error.replace(error.cloned());
        self.queue_draw();
    }

    /// The pixels the canvas covers on its surface; `None` before it lies on one, or while it is
    /// empty.
    pub(crate) fn pixels(&self) -> Option<SurfacePixels> {
        placement(self).map(|placement| placement.pixels)
    }

    /// Where the canvas's frames lie on its surface's device pixels; `None` before it lies on a
    /// surface, or while it is empty.
    pub(crate) fn surface_frame(&self) -> Option<SurfaceFrame> {
        placement(self).map(|placement| SurfaceFrame {
            x: placement.device_x,
            y: placement.device_y,
            pixels: placement.pixels,
        })
    }

    /// The texture of the frame the canvas shows, while it shows one. Its rows run from the bottom
    /// up, as GL draws them.
    pub(crate) fn shown_texture(&self) -> Option<gdk::Texture> {
        self.imp().texture.borrow().clone()
    }
}

/// Where a canvas's frames lie on its surface: the device pixel their first pixel covers, and
/// their pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceFrame {
    pub(crate) x: i64,
    pub(crate) y: i64,
    pub(crate) pixels: SurfacePixels,
}

impl Default for TerminalCanvas {
    fn default() -> Self {
        Self::new()
    }
}

mod imp {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use gtk4::{gdk, glib, graphene, prelude::*, subclass::prelude::*};

    use super::{CanvasHandler, FrameSource, draw_error, placement, run_handlers, watch_scale};
    use crate::surface_layout::SurfacePixels;

    #[derive(Default)]
    pub(crate) struct TerminalCanvas {
        pub(super) source: RefCell<Option<Rc<dyn FrameSource>>>,
        pub(super) error: RefCell<Option<glib::Error>>,
        pub(super) resize_handlers: RefCell<Vec<CanvasHandler>>,
        /// The pixels the last snapshot covered, which resize handlers last heard.
        pub(super) drawn_pixels: Cell<Option<SurfacePixels>>,
        /// The texture of the frame the canvas shows.
        pub(super) texture: RefCell<Option<gdk::Texture>>,
        /// The surface whose scale changes [`watch_scale`] follows.
        pub(super) scale_watch: RefCell<Option<(gdk::Surface, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TerminalCanvas {
        const NAME: &'static str = "MimuxTerminalCanvas";
        type Type = super::TerminalCanvas;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TerminalCanvas {}

    impl WidgetImpl for TerminalCanvas {
        fn realize(&self) {
            self.parent_realize();
            let canvas = self.obj();
            self.drawn_pixels.set(None);
            self.error.replace(None);
            self.scale_watch.replace(watch_scale(&canvas));
        }

        /// Runs after the handlers connected to `unrealize`, which stop the frame source first.
        fn unrealize(&self) {
            if let Some((surface, handler)) = self.scale_watch.take() {
                surface.disconnect(handler);
            }
            self.texture.replace(None);
            self.error.replace(None);
            self.drawn_pixels.set(None);
            self.parent_unrealize();
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            self.tell_pixels();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let canvas = self.obj();
            let Some(placement) = placement(&canvas) else {
                return;
            };
            let error = self.error.borrow().clone();
            if let Some(error) = error {
                draw_error(&canvas, snapshot, &error);
                return;
            }
            let pixels = placement.pixels;
            if self.drawn_pixels.replace(Some(pixels)) != Some(pixels) {
                run_handlers(&self.resize_handlers, &canvas, pixels);
            }
            let source = self.source.borrow().clone();
            let taken = source.and_then(|source| {
                source.pixels_changed(pixels);
                source.take_frame(&canvas)
            });
            if let Some(texture) = taken {
                self.texture.replace(Some(texture));
            }
            let Some(texture) = self.texture.borrow().clone() else {
                return;
            };
            let bounds = placement.bounds;
            let scale = pixels.scale;
            let shown = (
                u32::try_from(texture.width()).unwrap_or(0),
                u32::try_from(texture.height()).unwrap_or(0),
            );
            let fits = shown == (pixels.width, pixels.height);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "widget coordinates fit in f32"
            )]
            let (width, height) = if fits {
                (bounds.width(), bounds.height())
            } else {
                (
                    scale.logical_f64(f64::from(shown.0)) as f32,
                    scale.logical_f64(f64::from(shown.1)) as f32,
                )
            };
            snapshot.save();
            if !fits {
                snapshot.push_clip(&bounds);
            }
            // GL draws its rows from the bottom up and GSK reads a texture's from the top down,
            // so the texture draws flipped.
            snapshot.translate(&graphene::Point::new(bounds.x(), bounds.y() + height));
            snapshot.scale(1.0, -1.0);
            snapshot.append_texture(&texture, &graphene::Rect::new(0.0, 0.0, width, height));
            if !fits {
                snapshot.pop();
            }
            snapshot.restore();
        }
    }

    impl TerminalCanvas {
        /// Tells the frame source the pixels the canvas covers, as soon as it knows them.
        pub(super) fn tell_pixels(&self) {
            let canvas = self.obj();
            if let (Some(source), Some(placement)) =
                (self.source.borrow().clone(), placement(&canvas))
            {
                source.pixels_changed(placement.pixels);
            }
        }
    }
}

/// Runs each of `handlers` with the frame's `pixels`; the list is copied first, so a handler may
/// connect another.
fn run_handlers(
    handlers: &RefCell<Vec<CanvasHandler>>,
    canvas: &TerminalCanvas,
    pixels: SurfacePixels,
) {
    let handlers = handlers.borrow().clone();
    for handler in handlers {
        handler(canvas, pixels);
    }
}

/// Tells the frame source the canvas's pixels and draws it again whenever its surface's scale
/// changes, which GTK redraws its widgets for only when the whole scale factor changes; `None`
/// before the canvas lies on a surface.
fn watch_scale(canvas: &TerminalCanvas) -> Option<(gdk::Surface, glib::SignalHandlerId)> {
    let surface = canvas.native()?.surface()?;
    let weak = canvas.downgrade();
    let handler = surface.connect_scale_notify(move |_| {
        if let Some(canvas) = weak.upgrade() {
            canvas.imp().tell_pixels();
            canvas.queue_draw();
        }
    });
    Some((surface, handler))
}

/// Where a canvas lies on its surface's device pixels.
#[derive(Clone, Copy, Debug)]
struct Placement {
    pixels: SurfacePixels,
    /// The device pixel the framebuffer's first pixel covers.
    device_x: i64,
    device_y: i64,
    /// The pixels the framebuffer covers, in the canvas's logical coordinates.
    bounds: graphene::Rect,
}

/// The device pixels `canvas` covers on its surface, both edges rounded to whole pixels; `None`
/// before it lies on a surface, or while it is empty.
fn placement(canvas: &TerminalCanvas) -> Option<Placement> {
    let native = canvas.native()?;
    let scale = FramebufferScale::from_surface_scale(native.surface()?.scale())?;
    let origin = canvas.compute_point(&native, &graphene::Point::zero())?;
    let (surface_x, surface_y) = native.surface_transform();
    let (start_x, start_y) = (
        f64::from(origin.x()) + surface_x,
        f64::from(origin.y()) + surface_y,
    );
    let x = scale.device_span(start_x, f64::from(canvas.width()));
    let y = scale.device_span(start_y, f64::from(canvas.height()));
    let pixels = SurfacePixels::from_device_spans(x, y, scale)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "widget coordinates fit in f32"
    )]
    let logical = |pixels: f64| scale.logical_f64(pixels) as f32;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "widget coordinates fit in f32"
    )]
    let bounds = graphene::Rect::new(
        (scale.logical_f64(x.start as f64) - start_x) as f32,
        (scale.logical_f64(y.start as f64) - start_y) as f32,
        logical(f64::from(pixels.width)),
        logical(f64::from(pixels.height)),
    );
    Some(Placement {
        pixels,
        device_x: x.start,
        device_y: y.start,
        bounds,
    })
}

/// Draws `error`'s message centered across the canvas, in its text color.
fn draw_error(canvas: &TerminalCanvas, snapshot: &gtk4::Snapshot, error: &glib::Error) {
    let layout = canvas.create_pango_layout(Some(error.message()));
    layout.set_width(canvas.width().saturating_mul(pango::SCALE));
    layout.set_alignment(pango::Alignment::Center);
    let (_, height) = layout.pixel_size();
    snapshot.save();
    #[expect(clippy::cast_precision_loss, reason = "widget coordinates fit in f32")]
    snapshot.translate(&graphene::Point::new(
        0.0,
        (canvas.height() - height) as f32 / 2.0,
    ));
    snapshot.append_layout(&layout, &canvas.color());
    snapshot.restore();
}
