//! The maker's mark beside an agent or a usage account, which tells Claude Code from Codex. GTK
//! fills the mark's path at the display's own scale, so it stays sharp at any size; a mark
//! without its own color takes the color of the text around it.

use std::{cell::RefCell, collections::HashMap};

use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use mimux_models::agents::{AgentHarness, HarnessMark};

/// `harness`'s mark, `size_px` wide and tall, named for assistive technologies.
pub(crate) fn harness_icon(harness: AgentHarness, size_px: i32) -> gtk4::Image {
    let image = gtk4::Image::builder()
        .pixel_size(size_px)
        .valign(gtk4::Align::Center)
        .css_classes(["harness-icon"])
        .paintable(&HarnessMarkPaintable::new(harness))
        .build();
    image.update_property(&[gtk4::accessible::Property::Label(harness_name(harness))]);
    image.set_tooltip_text(Some(harness_name(harness)));
    image
}

pub(crate) const fn harness_name(harness: AgentHarness) -> &'static str {
    match harness {
        AgentHarness::ClaudeCode => "Claude Code",
        AgentHarness::Codex => "Codex",
    }
}

/// Fills `harness`'s mark centered in `bounds`, in its own color or else `text_color`.
pub(crate) fn snapshot_mark(
    snapshot: &gtk4::Snapshot,
    harness: AgentHarness,
    bounds: &graphene::Rect,
    text_color: &gdk::RGBA,
) {
    let Some(shape) = MarkShape::cached(harness) else {
        return;
    };
    let scale = (bounds.width() / shape.width).min(bounds.height() / shape.height);
    snapshot.save();
    snapshot.translate(&graphene::Point::new(
        bounds.x() + shape.width.mul_add(-scale, bounds.width()) / 2.0,
        bounds.y() + shape.height.mul_add(-scale, bounds.height()) / 2.0,
    ));
    snapshot.scale(scale, scale);
    snapshot.translate(&graphene::Point::new(-shape.x, -shape.y));
    snapshot.append_fill(
        &shape.path,
        shape.fill_rule,
        shape.color.as_ref().unwrap_or(text_color),
    );
    snapshot.restore();
}

/// `harness`'s own color, which its mark keeps whatever the text around it, if it has one.
pub(crate) fn mark_color(harness: AgentHarness) -> Option<gdk::RGBA> {
    MarkShape::cached(harness)?.color
}

/// A mark's path parsed once, on its view box.
#[derive(Clone)]
struct MarkShape {
    path: gsk::Path,
    fill_rule: gsk::FillRule,
    color: Option<gdk::RGBA>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

thread_local! {
    static SHAPES: RefCell<HashMap<AgentHarness, Option<MarkShape>>> = RefCell::default();
}

impl MarkShape {
    fn cached(harness: AgentHarness) -> Option<Self> {
        SHAPES.with_borrow_mut(|shapes| {
            shapes
                .entry(harness)
                .or_insert_with(|| {
                    Self::parse(harness.mark())
                        .inspect_err(
                            |error| tracing::warn!(%error, "reading a harness mark failed"),
                        )
                        .ok()
                })
                .clone()
        })
    }

    fn parse(mark: HarnessMark) -> Result<Self, String> {
        let view_box: Vec<f32> = mark
            .view_box
            .split_ascii_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|error| format!("view box `{}`: {error}", mark.view_box))?;
        let &[x, y, width, height] = view_box.as_slice() else {
            return Err(format!("view box `{}` needs four numbers", mark.view_box));
        };
        if width <= 0.0 || height <= 0.0 {
            return Err(format!("view box `{}` is empty", mark.view_box));
        }
        let color = mark
            .color
            .map(|color| {
                gdk::RGBA::parse(color).map_err(|error| format!("color `{color}`: {error}"))
            })
            .transpose()?;
        Ok(Self {
            path: gsk::Path::parse(mark.path).map_err(|error| error.to_string())?,
            fill_rule: if mark.even_odd {
                gsk::FillRule::EvenOdd
            } else {
                gsk::FillRule::Winding
            },
            color,
            x,
            y,
            width,
            height,
        })
    }
}

glib::wrapper! {
    /// Draws a harness's mark at whatever size its image gives it; a symbolic paintable, so a
    /// mark without its own color follows the image's text color.
    pub(crate) struct HarnessMarkPaintable(ObjectSubclass<imp::HarnessMarkPaintable>)
        @implements gdk::Paintable, gtk4::SymbolicPaintable;
}

impl HarnessMarkPaintable {
    fn new(harness: AgentHarness) -> Self {
        let paintable: Self = glib::Object::new();
        paintable.imp().harness.set(harness);
        paintable
    }
}

mod imp {
    use std::cell::Cell;

    use gtk4::{gdk, glib, graphene, prelude::*, subclass::prelude::*};

    use super::{AgentHarness, snapshot_mark};

    #[derive(Default)]
    pub(crate) struct HarnessMarkPaintable {
        pub(super) harness: Cell<AgentHarness>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HarnessMarkPaintable {
        const NAME: &'static str = "MimuxHarnessMarkPaintable";
        type Type = super::HarnessMarkPaintable;
        type Interfaces = (gdk::Paintable, gtk4::SymbolicPaintable);
    }

    impl ObjectImpl for HarnessMarkPaintable {}

    impl HarnessMarkPaintable {
        fn draw(&self, snapshot: &gdk::Snapshot, width: f64, height: f64, color: &gdk::RGBA) {
            let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else {
                return;
            };
            // Image sizes are whole pixels, well within f32.
            #[allow(clippy::cast_possible_truncation)]
            let bounds = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
            snapshot_mark(snapshot, self.harness.get(), &bounds, color);
        }
    }

    impl PaintableImpl for HarnessMarkPaintable {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE | gdk::PaintableFlags::STATIC_CONTENTS
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            self.draw(snapshot, width, height, &gdk::RGBA::WHITE);
        }
    }

    impl gtk4::subclass::symbolic_paintable::SymbolicPaintableImpl for HarnessMarkPaintable {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            width: f64,
            height: f64,
            colors: &[gdk::RGBA],
        ) {
            let color = colors.first().copied().unwrap_or(gdk::RGBA::WHITE);
            self.draw(snapshot, width, height, &color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_marks_parse_onto_their_view_boxes() {
        let claude = MarkShape::parse(AgentHarness::ClaudeCode.mark()).unwrap();
        assert_eq!((claude.width, claude.height), (256.0, 257.0));
        assert!(claude.color.is_some());
        let codex = MarkShape::parse(AgentHarness::Codex.mark()).unwrap();
        assert_eq!((codex.x, codex.width), (100.0, 411.0));
        assert_eq!(codex.fill_rule, gsk::FillRule::EvenOdd);
        assert!(
            codex.color.is_none(),
            "the OpenAI mark takes the text's color"
        );
    }
}
