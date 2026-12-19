//! GTK images that follow the scale of the display showing the icon.

use std::{cell::Cell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::appearance_texture::ColoredIcon;
use mimux_models::{
    ProjectColor, ProjectIcon, appearance_icons::AppearanceIcon,
    profiles::appearance::ProfileAppearance, rgb_color::RgbColor,
};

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
    shown: Rc<Cell<Option<ColoredIcon>>>,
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
        self.show_icon(ColoredIcon::from_project(icon, color));
    }

    pub(crate) fn show_profile(&self, appearance: ProfileAppearance) {
        self.show(appearance.icon().into(), appearance.color().rgb());
    }

    pub(crate) fn show(&self, icon: AppearanceIcon, color: RgbColor) {
        self.show_icon(ColoredIcon::new(icon, color));
    }

    fn show_icon(&self, icon: ColoredIcon) {
        let shown = Some(icon);
        if self.shown.replace(shown) != shown {
            draw(&self.image, shown);
        }
    }
}

fn draw(image: &gtk4::Image, shown: Option<ColoredIcon>) {
    let texture = shown.and_then(|icon| {
        icon.texture(u16::try_from(image.pixel_size() * image.scale_factor()).ok()?)
    });
    image.set_paintable(texture.as_ref());
}
