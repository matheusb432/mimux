//! Small widgets the session window's tab row, palette, quake chrome, and panels share.

use gtk4::prelude::*;
use mimux_gui::window_shell::host_monogram::{HostMonogram, HostMonograms, HostTint};
use mimux_models::rgb_color::RgbColor;

const HOST_MARKER_SPACING_PX: i32 = 7;
const COLOR_DOT_PX: i32 = 7;
/// The mockups' icons are strokes on this grid.
const ICON_GRID_PX: f64 = 16.0;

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
pub(crate) fn color_dot(color: RgbColor) -> gtk4::DrawingArea {
    let dot = gtk4::DrawingArea::builder()
        .content_width(COLOR_DOT_PX)
        .content_height(COLOR_DOT_PX)
        .valign(gtk4::Align::Center)
        .build();
    let [red, green, blue] = color.components();
    dot.set_draw_func(move |_, context, width, height| {
        let radius = f64::from(width.min(height)) / 2.0;
        context.set_source_rgb(
            f64::from(red) / 255.0,
            f64::from(green) / 255.0,
            f64::from(blue) / 255.0,
        );
        context.arc(radius, radius, radius, 0.0, std::f64::consts::TAU);
        if let Err(error) = context.fill() {
            eprintln!("drawing a project color: {error}");
        }
    });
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

/// A `size_px` square that strokes `path`, drawn on the mockups' 16px grid scaled to `icon_px`
/// and centered, in the widget's color, so it looks the same under every icon theme.
pub(crate) fn stroked_icon(
    size_px: i32,
    icon_px: i32,
    path: impl Fn(&gtk4::cairo::Context) + 'static,
) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::builder()
        .content_width(size_px)
        .content_height(size_px)
        .build();
    area.set_draw_func(move |area, context, width, height| {
        let icon = f64::from(icon_px);
        context.translate(
            (f64::from(width) - icon) / 2.0,
            (f64::from(height) - icon) / 2.0,
        );
        context.scale(icon / ICON_GRID_PX, icon / ICON_GRID_PX);
        let color = area.color();
        context.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            f64::from(color.alpha()),
        );
        context.set_line_width(1.5);
        context.set_line_cap(gtk4::cairo::LineCap::Round);
        context.set_line_join(gtk4::cairo::LineJoin::Round);
        path(context);
        if let Err(error) = context.stroke() {
            eprintln!("drawing an icon: {error}");
        }
    });
    area
}

/// Adds a stroke through `points` on the icon grid.
pub(crate) fn polyline(context: &gtk4::cairo::Context, points: &[(f64, f64)]) {
    let mut points = points.iter();
    if let Some((x, y)) = points.next() {
        context.move_to(*x, *y);
    }
    for (x, y) in points {
        context.line_to(*x, *y);
    }
}
