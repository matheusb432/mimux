//! Small widgets the session window's tab row, palette, and quake chrome share.

use gtk4::prelude::*;
use mimux_models::rgb_color::RgbColor;

const HOST_ICON: &str = "computer-symbolic";
const HOST_OFFLINE_ICON: &str = "network-offline-symbolic";
const HOST_ICON_PX: i32 = 12;
const COLOR_DOT_PX: i32 = 7;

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

/// The machine a badge names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BadgeMachine<'a> {
    /// This machine, by its host name.
    Local(&'a str),
    Remote {
        host: &'a str,
        offline: bool,
    },
}

/// A pill naming the machine a session runs on, dimmed while another host does not answer.
pub(crate) struct MachineBadge {
    badge: gtk4::Box,
    icon: gtk4::Image,
    name: gtk4::Label,
}

impl MachineBadge {
    pub(crate) fn new() -> Self {
        let icon = gtk4::Image::builder().pixel_size(HOST_ICON_PX).build();
        let name = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let badge = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .valign(gtk4::Align::Center)
            .css_classes(["host-badge"])
            .build();
        badge.append(&icon);
        badge.append(&name);
        Self { badge, icon, name }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.badge
    }

    pub(crate) fn show(&self, machine: BadgeMachine<'_>) {
        let (name, offline, local) = match machine {
            BadgeMachine::Local(name) => (name, false, true),
            BadgeMachine::Remote { host, offline } => (host, offline, false),
        };
        self.name.set_label(name);
        self.icon.set_icon_name(Some(if offline {
            HOST_OFFLINE_ICON
        } else {
            HOST_ICON
        }));
        set_class(&self.badge, "local", local);
        set_class(&self.badge, "offline", offline);
        self.badge.set_tooltip_text(Some(&if local {
            "Runs on this machine".to_owned()
        } else if offline {
            format!("{name} is offline")
        } else {
            format!("Runs on {name}")
        }));
    }
}
