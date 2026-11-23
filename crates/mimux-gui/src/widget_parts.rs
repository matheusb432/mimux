//! Small widgets the session window's tab row, palette, quake chrome, and panels share.

use gtk4::{graphene, gsk, prelude::*};
use mimux_gui::window_shell::host_monogram::{HostMonogram, HostMonograms, HostTint};
use mimux_models::rgb_color::RgbColor;

use crate::snapshot_area::{SnapshotArea, append_disc, opaque_rgba};

const HOST_MARKER_SPACING_PX: i32 = 7;
const COLOR_DOT_PX: i32 = 7;
/// The mockups' icons are strokes on this grid.
const ICON_GRID_PX: f32 = 16.0;
const ICON_STROKE_PX: f32 = 1.5;

pub(crate) fn set_class(widget: &impl IsA<gtk4::Widget>, class: &str, present: bool) {
    if present {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

/// A key or chord drawn as a keyboard key.
pub(crate) fn keycap(keys: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(keys)
        .valign(gtk4::Align::Center)
        .css_classes(["keycap"])
        .build()
}

/// A small disc in a project's color.
pub(crate) fn color_dot(color: RgbColor) -> SnapshotArea {
    let color = opaque_rgba(color);
    let dot = SnapshotArea::new(COLOR_DOT_PX, COLOR_DOT_PX, move |snapshot, size, _| {
        let radius = size.width().min(size.height()) / 2.0;
        append_disc(
            snapshot,
            graphene::Point::new(radius, radius),
            radius,
            &color,
        );
    });
    dot.set_valign(gtk4::Align::Center);
    dot
}

/// The machine a host marker names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MarkedMachine<'a> {
    /// This machine, by its host name.
    Local(&'a str),
    Remote {
        host: &'a str,
        offline: bool,
    },
}

impl<'a> MarkedMachine<'a> {
    const fn name(self) -> &'a str {
        match self {
            Self::Local(name) | Self::Remote { host: name, .. } => name,
        }
    }

    /// Where the session runs, such as `Runs on laptop`.
    pub(crate) fn description(self) -> String {
        match self {
            Self::Local(_) => "Runs on this machine".to_owned(),
            Self::Remote {
                host,
                offline: false,
            } => format!("Runs on {host}"),
            Self::Remote {
                host,
                offline: true,
            } => format!("Runs on {host}, which is offline"),
        }
    }
}

/// The machine a session runs on as its monogram, after the MUX-0303 Monogram pick, with its
/// name beside it where rows have room: gray for this machine, and a dashed outline while
/// another host does not answer.
pub(crate) struct HostMarker {
    marker: gtk4::Box,
    monogram: gtk4::Label,
    name: Option<gtk4::Label>,
}

impl HostMarker {
    /// The monogram alone, as tabs show it; its tooltip names the machine.
    pub(crate) fn monogram() -> Self {
        Self::new(None)
    }

    /// The monogram and the machine's name, as palette and quake rows show it.
    pub(crate) fn named() -> Self {
        Self::new(Some(
            gtk4::Label::builder()
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(["host-name"])
                .build(),
        ))
    }

    fn new(name: Option<gtk4::Label>) -> Self {
        let monogram = gtk4::Label::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["host-monogram"])
            .build();
        let marker = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(HOST_MARKER_SPACING_PX)
            .valign(gtk4::Align::Center)
            .css_classes(["host-marker"])
            .build();
        marker.append(&monogram);
        if let Some(name) = &name {
            marker.append(name);
        }
        Self {
            marker,
            monogram,
            name,
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.marker
    }

    pub(crate) fn show(&self, machine: MarkedMachine<'_>, monograms: &HostMonograms) {
        self.show_monogram(&monograms.monogram(machine.name()));
        if let Some(label) = &self.name {
            label.set_label(machine.name());
        }
        set_class(
            &self.marker,
            "local",
            matches!(machine, MarkedMachine::Local(_)),
        );
        set_class(
            &self.marker,
            "offline",
            matches!(machine, MarkedMachine::Remote { offline: true, .. }),
        );
        self.marker.set_tooltip_text(Some(&machine.description()));
    }

    /// Replaces the name [`Self::show`] wrote with Pango markup, such as a search's matches.
    pub(crate) fn set_name_markup(&self, markup: &str) {
        if let Some(label) = &self.name {
            label.set_markup(markup);
        }
    }

    fn show_monogram(&self, monogram: &HostMonogram) {
        self.monogram.set_label(&monogram.letters);
        set_host_tint(&self.monogram, monogram.tint);
    }
}

/// Gives `widget` the stylesheet class of `tint`, such as `tint-0`, and drops the others, so a
/// host's monogram and the quake's host edge share its color.
pub(crate) fn set_host_tint(widget: &impl IsA<gtk4::Widget>, tint: Option<HostTint>) {
    for candidate in HostTint::all() {
        set_class(
            widget,
            &format!("tint-{}", candidate.index()),
            Some(candidate) == tint,
        );
    }
}

/// A `size_px` square that strokes the [icon path](icon_path) `draw` traces at `icon_px`,
/// centered, in the widget's color, so it looks the same under every icon theme.
pub(crate) fn stroked_icon(
    size_px: i32,
    icon_px: i32,
    draw: impl FnOnce(&IconPen),
) -> SnapshotArea {
    let path = icon_path(icon_px, draw);
    stroked_icon_choosing(size_px, icon_px, move || path.clone())
}

/// A [stroked icon](stroked_icon) that strokes whichever `icon_px` path `path` hands out, each
/// built once.
pub(crate) fn stroked_icon_choosing(
    size_px: i32,
    icon_px: i32,
    path: impl Fn() -> gsk::Path + 'static,
) -> SnapshotArea {
    // Icon sizes are a few pixels, well within f32.
    #[allow(clippy::cast_precision_loss)]
    let icon = icon_px as f32;
    let stroke = gsk::Stroke::new(ICON_STROKE_PX * icon / ICON_GRID_PX);
    stroke.set_line_cap(gsk::LineCap::Round);
    stroke.set_line_join(gsk::LineJoin::Round);
    SnapshotArea::new(size_px, size_px, move |snapshot, size, color| {
        snapshot.save();
        snapshot.translate(&graphene::Point::new(
            (size.width() - icon) / 2.0,
            (size.height() - icon) / 2.0,
        ));
        snapshot.append_stroke(&path(), &stroke, color);
        snapshot.restore();
    })
}

/// The path `draw` traces on the mockups' 16px grid, scaled to `icon_px`. GTK keeps a path's
/// stroke rasterized while the same path draws it, so an icon builds its paths once. GTK
/// rasterizes a path at the power of two at or above the scale it draws at, so scaling the points
/// rather than the drawing keeps an icon sharp at whole display scales.
pub(crate) fn icon_path(icon_px: i32, draw: impl FnOnce(&IconPen)) -> gsk::Path {
    // Icon sizes are a few pixels, well within f32.
    #[allow(clippy::cast_precision_loss)]
    let pen = IconPen {
        path: gsk::PathBuilder::new(),
        scale: icon_px as f32 / ICON_GRID_PX,
    };
    draw(&pen);
    pen.path.to_path()
}

/// Traces an icon's path in the mockups' 16px grid's coordinates.
pub(crate) struct IconPen {
    path: gsk::PathBuilder,
    scale: f32,
}

impl IconPen {
    pub(crate) fn move_to(&self, x: f32, y: f32) {
        self.path.move_to(x * self.scale, y * self.scale);
    }

    pub(crate) fn line_to(&self, x: f32, y: f32) {
        self.path.line_to(x * self.scale, y * self.scale);
    }

    /// A stroke through `points`.
    pub(crate) fn polyline(&self, points: &[(f32, f32)]) {
        let mut points = points.iter();
        if let Some((x, y)) = points.next() {
            self.move_to(*x, *y);
        }
        for (x, y) in points {
            self.line_to(*x, *y);
        }
    }

    /// A quarter circle from the current point to `end`, bending around `corner`.
    pub(crate) fn quarter_arc(&self, corner: (f32, f32), end: (f32, f32)) {
        self.path.conic_to(
            corner.0 * self.scale,
            corner.1 * self.scale,
            end.0 * self.scale,
            end.1 * self.scale,
            std::f32::consts::FRAC_1_SQRT_2,
        );
    }

    pub(crate) fn circle(&self, center: (f32, f32), radius: f32) {
        self.path.add_circle(
            &graphene::Point::new(center.0 * self.scale, center.1 * self.scale),
            radius * self.scale,
        );
    }

    pub(crate) fn close(&self) {
        self.path.close();
    }
}
