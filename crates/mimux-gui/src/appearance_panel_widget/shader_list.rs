//! The Shaders group's rows, after the MUX-0387 Filmstrip pick: one per role, with what the role
//! does, the picture and name of the shader the draft keeps for it, and an amber bar while that
//! differs from the saved choice; a click opens the strip on the role. Shaders the stack runs
//! outside the catalog follow, each with its remove button.

use std::{cell::RefCell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::appearance_panel::{
    AppearanceCommand, AppearanceRow, OutsideShaderView, ShaderRoleRowView, ShadersView,
};

use super::{
    CommandSender,
    choice_list::reveal,
    shader_strip::{role_picture, sized_picture},
};
use crate::{shader_pictures::ShaderPictures, widget_parts::set_class};

/// A role row's picture, in logical pixels.
const ROLE_PICTURE_WIDTH_PX: i32 = 54;
const ROLE_PICTURE_HEIGHT_PX: i32 = 32;

pub(super) struct ShaderList {
    root: gtk4::Box,
    roles: Vec<RoleRow>,
    outside: gtk4::Box,
    outside_rows: RefCell<Vec<gtk4::Box>>,
    drawn_outside: RefCell<Option<Vec<OutsideShaderView>>>,
    send: CommandSender,
    pictures: Option<Rc<ShaderPictures>>,
}

struct RoleRow {
    row: AppearanceRow,
    root: gtk4::Box,
    title: gtk4::Label,
    caption: gtk4::Label,
    picture_frame: gtk4::Overlay,
    picture: gtk4::Picture,
    value: gtk4::Label,
    chevron: gtk4::Image,
}

impl ShaderList {
    pub(super) fn new(send: &CommandSender, pictures: Option<Rc<ShaderPictures>>) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["appearance-shaders"])
            .build();
        let roles: Vec<RoleRow> = mimux_gui::appearance_panel::STRIP_ROLES
            .into_iter()
            .map(|role| RoleRow::new(AppearanceRow::ShaderRole(role), send))
            .collect();
        for row in &roles {
            root.append(&row.root);
        }
        let outside = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        root.append(&outside);
        Self {
            root,
            roles,
            outside,
            outside_rows: RefCell::default(),
            drawn_outside: RefCell::default(),
            send: Rc::clone(send),
            pictures,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Draws `view`'s rows and the keyboard on `keyboard`; `scroller` scrolls to the keyboard's
    /// row when the draw `follows_command`.
    pub(super) fn show(
        &self,
        view: &ShadersView,
        keyboard: Option<AppearanceRow>,
        scroller: &gtk4::ScrolledWindow,
        follows_command: bool,
    ) {
        for (row, role) in self.roles.iter().zip(&view.roles) {
            row.show(role, self.pictures.as_ref());
            let focused = keyboard == Some(row.row);
            set_class(&row.root, "keyboard", focused);
            if focused && follows_command {
                reveal(scroller, row.root.upcast_ref());
            }
        }
        if self.drawn_outside.borrow().as_ref() != Some(&view.outside) {
            self.rebuild_outside(&view.outside);
        }
        for (position, row) in self.outside_rows.borrow().iter().enumerate() {
            let focused = keyboard == Some(AppearanceRow::OutsideShader(position));
            set_class(row, "keyboard", focused);
            if focused && follows_command {
                reveal(scroller, row.upcast_ref());
            }
        }
    }

    fn rebuild_outside(&self, shaders: &[OutsideShaderView]) {
        while let Some(child) = self.outside.first_child() {
            self.outside.remove(&child);
        }
        let mut rows = Vec::with_capacity(shaders.len());
        for (position, shader) in shaders.iter().enumerate() {
            let line = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(10)
                .css_classes(["appearance-role", "appearance-outside"])
                .build();
            set_class(&line, "unsaved", shader.unsaved);
            line.append(
                &gtk4::Box::builder()
                    .valign(gtk4::Align::Fill)
                    .css_classes(["appearance-unsaved-bar"])
                    .build(),
            );
            let text = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .valign(gtk4::Align::Center)
                .hexpand(true)
                .build();
            text.append(
                &gtk4::Label::builder()
                    .label(&shader.name)
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .css_classes(["appearance-label"])
                    .build(),
            );
            text.append(
                &gtk4::Label::builder()
                    .label("From the Ghostty configuration, outside the catalog")
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .css_classes(["appearance-role-caption"])
                    .build(),
            );
            line.append(&text);
            let remove = gtk4::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(format!("Remove {}", shader.name))
                .valign(gtk4::Align::Center)
                .focus_on_click(false)
                .css_classes(["flat", "appearance-remove"])
                .build();
            remove.connect_clicked({
                let send = Rc::clone(&self.send);
                move |_| send(AppearanceCommand::RemoveShader(position))
            });
            line.append(&remove);
            self.outside.append(&line);
            rows.push(line);
        }
        self.outside_rows.replace(rows);
        self.drawn_outside.replace(Some(shaders.to_vec()));
    }
}

impl RoleRow {
    fn new(row: AppearanceRow, send: &CommandSender) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["appearance-role", "expandable"])
            .build();
        root.append(
            &gtk4::Box::builder()
                .valign(gtk4::Align::Fill)
                .css_classes(["appearance-unsaved-bar"])
                .build(),
        );
        let title = gtk4::Label::builder()
            .xalign(0.0)
            .css_classes(["appearance-label"])
            .build();
        let caption = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["appearance-role-caption"])
            .build();
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .build();
        text.append(&title);
        text.append(&caption);
        root.append(&text);
        let (picture_frame, picture) = sized_picture(
            ROLE_PICTURE_WIDTH_PX,
            ROLE_PICTURE_HEIGHT_PX,
            "appearance-role-picture",
        );
        picture_frame.set_valign(gtk4::Align::Center);
        picture_frame.set_visible(false);
        root.append(&picture_frame);
        let value = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(16)
            .xalign(1.0)
            .css_classes(["appearance-value"])
            .build();
        root.append(&value);
        let chevron = gtk4::Image::builder()
            .icon_name("pan-end-symbolic")
            .css_classes(["appearance-chevron"])
            .build();
        root.append(&chevron);
        let clicks = gtk4::GestureClick::new();
        clicks.connect_released({
            let send = Rc::clone(send);
            move |_, _, _, _| send(AppearanceCommand::ToggleList(row))
        });
        root.add_controller(clicks);
        Self {
            row,
            root,
            title,
            caption,
            picture_frame,
            picture,
            value,
            chevron,
        }
    }

    fn show(&self, view: &ShaderRoleRowView, pictures: Option<&Rc<ShaderPictures>>) {
        if self.title.label() != view.title {
            self.title.set_label(view.title);
        }
        if self.caption.label() != view.caption {
            self.caption.set_label(view.caption);
        }
        let value = if view.chosen.is_empty() {
            "None".to_owned()
        } else {
            view.chosen
                .iter()
                .map(|shader| shader.title.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        self.value.set_label(&value);
        self.value.set_tooltip_text(Some(&value));
        set_class(&self.value, "none", view.chosen.is_empty());
        let texture = view
            .chosen
            .first()
            .and_then(|shader| role_picture(pictures, &shader.path));
        self.picture_frame.set_visible(texture.is_some());
        self.picture.set_paintable(texture.as_ref());
        set_class(&self.root, "unsaved", view.unsaved);
        set_class(&self.root, "open", view.open);
        self.chevron.set_icon_name(Some(if view.open {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        }));
    }
}
