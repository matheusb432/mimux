//! The shader stack under the Shaders row, in the order it runs: each shader's role and name, an
//! amber dot on one the saved stack lacks, and its remove button; then Add shader, which expands
//! the catalog by role with each shader's description.

use std::{cell::RefCell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::appearance_panel::{
    AppearanceCommand, AppearanceRow, ShaderCatalogView, ShaderRowView,
};
use mimux_models::ghostty::shader_catalog::{CatalogShaderIndex, ShaderRole};

use super::{
    CommandSender,
    choice_list::{reveal, reveal_later},
};
use crate::widget_parts::set_class;

/// The catalog's height before it scrolls.
const CATALOG_HEIGHT_MAX_PX: i32 = 300;

type CatalogContents = Vec<(ShaderRole, Vec<(CatalogShaderIndex, String, bool)>)>;

pub(super) struct ShaderList {
    root: gtk4::Box,
    stack: gtk4::Box,
    add: gtk4::Button,
    catalog: gtk4::Box,
    catalog_scroller: gtk4::ScrolledWindow,
    catalog_rows: gtk4::ListBox,
    catalog_status: gtk4::Label,
    send: CommandSender,
    drawn_stack: RefCell<Option<Vec<ShaderRowView>>>,
    stack_rows: RefCell<Vec<gtk4::Box>>,
    drawn_catalog: RefCell<Option<CatalogContents>>,
    /// Each catalog row's shader; role headings hold none.
    catalog_indices: Rc<RefCell<Vec<Option<CatalogShaderIndex>>>>,
    /// The highlighted catalog row the catalog last scrolled to.
    revealed_highlight: RefCell<Option<gtk4::ListBoxRow>>,
}

impl ShaderList {
    pub(super) fn new(send: &CommandSender) -> Self {
        let stack = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        let add_content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        add_content.append(&gtk4::Image::from_icon_name("list-add-symbolic"));
        add_content.append(&gtk4::Label::new(Some("Add shader")));
        let add = gtk4::Button::builder()
            .child(&add_content)
            .halign(gtk4::Align::Start)
            .focus_on_click(false)
            .css_classes(["flat", "appearance-add-shader"])
            .build();
        add.connect_clicked({
            let send = Rc::clone(send);
            move |_| send(AppearanceCommand::ToggleList(AppearanceRow::AddShader))
        });
        let catalog_rows = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .activate_on_single_click(true)
            .css_classes(["appearance-choices"])
            .build();
        let catalog_indices: Rc<RefCell<Vec<Option<CatalogShaderIndex>>>> = Rc::default();
        let activate_send = Rc::clone(send);
        let activate_indices = Rc::clone(&catalog_indices);
        catalog_rows.connect_row_activated(move |_, row| {
            let index = usize::try_from(row.index())
                .ok()
                .and_then(|index| activate_indices.borrow().get(index).copied().flatten());
            if let Some(index) = index {
                activate_send(AppearanceCommand::AddShader(index));
            }
        });
        let catalog_scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(CATALOG_HEIGHT_MAX_PX)
            .child(&catalog_rows)
            .build();
        let catalog_status = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["appearance-choices-status"])
            .build();
        let catalog = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .css_classes(["appearance-catalog"])
            .build();
        catalog.append(&catalog_status);
        catalog.append(&catalog_scroller);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["appearance-sub", "appearance-shaders"])
            .build();
        root.append(&stack);
        root.append(&add);
        root.append(&catalog);
        Self {
            root,
            stack,
            add,
            catalog,
            catalog_scroller,
            catalog_rows,
            catalog_status,
            send: Rc::clone(send),
            drawn_stack: RefCell::default(),
            stack_rows: RefCell::default(),
            drawn_catalog: RefCell::default(),
            catalog_indices,
            revealed_highlight: RefCell::default(),
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Draws the stack's `rows`, the keyboard on `keyboard`, and the catalog when expanded;
    /// `scroller` scrolls to the keyboard's row when the draw `follows_command`.
    pub(super) fn show(
        &self,
        rows: &[ShaderRowView],
        keyboard: Option<AppearanceRow>,
        catalog: Option<&ShaderCatalogView>,
        scroller: &gtk4::ScrolledWindow,
        follows_command: bool,
    ) {
        if self.drawn_stack.borrow().as_deref() != Some(rows) {
            self.rebuild_stack(rows);
        }
        for (position, row) in self.stack_rows.borrow().iter().enumerate() {
            let focused = keyboard == Some(AppearanceRow::Shader(position));
            set_class(row, "keyboard", focused);
            if focused && follows_command {
                reveal(scroller, row.upcast_ref());
            }
        }
        let adding = keyboard == Some(AppearanceRow::AddShader);
        set_class(&self.add, "keyboard", adding);
        if adding && catalog.is_none() && follows_command {
            reveal_later(scroller, &self.add);
        }
        set_class(&self.add, "expanded", catalog.is_some());
        if let Some(catalog) = catalog {
            let opening = !self.catalog.is_visible();
            self.show_catalog(catalog);
            if opening {
                reveal_later(scroller, &self.catalog);
            }
        } else {
            self.catalog.set_visible(false);
            self.revealed_highlight.replace(None);
        }
    }

    fn rebuild_stack(&self, rows: &[ShaderRowView]) {
        while let Some(child) = self.stack.first_child() {
            self.stack.remove(&child);
        }
        let mut drawn = Vec::with_capacity(rows.len());
        for (position, row) in rows.iter().enumerate() {
            let line = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(10)
                .css_classes(["appearance-shader"])
                .build();
            line.append(
                &gtk4::Label::builder()
                    .label(row.role.map_or("Shader", role_title))
                    .xalign(0.0)
                    .width_request(64)
                    .css_classes(["appearance-shader-role"])
                    .build(),
            );
            line.append(
                &gtk4::Label::builder()
                    .label(&row.name)
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .width_chars(4)
                    .css_classes(["appearance-shader-name"])
                    .build(),
            );
            if row.added {
                line.append(
                    &gtk4::Box::builder()
                        .valign(gtk4::Align::Center)
                        .tooltip_text("Not saved yet")
                        .css_classes(["appearance-unsaved-dot"])
                        .build(),
                );
            }
            let remove = gtk4::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(format!("Remove {}", row.name))
                .halign(gtk4::Align::End)
                .hexpand(true)
                .focus_on_click(false)
                .css_classes(["flat", "appearance-remove"])
                .build();
            remove.connect_clicked({
                let send = Rc::clone(&self.send);
                move |_| send(AppearanceCommand::RemoveShader(position))
            });
            line.append(&remove);
            self.stack.append(&line);
            drawn.push(line);
        }
        *self.stack_rows.borrow_mut() = drawn;
        *self.drawn_stack.borrow_mut() = Some(rows.to_vec());
    }

    fn show_catalog(&self, view: &ShaderCatalogView) {
        self.catalog.set_visible(true);
        let status = if view.loading {
            Some("Reading the shader catalog…".to_owned())
        } else if let Some(failure) = &view.read_failure {
            Some(failure.clone())
        } else if view.roles.is_empty() {
            Some("No shaders in the Ghostty shader directory".to_owned())
        } else {
            view.failure
                .as_ref()
                .map(|failure| format!("Every shader is an overlay: {failure}"))
        };
        set_class(&self.catalog_status, "failure", view.read_failure.is_some());
        self.catalog_status.set_visible(status.is_some());
        self.catalog_status
            .set_label(status.as_deref().unwrap_or_default());
        let listed: CatalogContents = view
            .roles
            .iter()
            .map(|role| {
                (
                    role.role,
                    role.shaders
                        .iter()
                        .map(|shader| (shader.index, shader.name.clone(), shader.in_stack))
                        .collect(),
                )
            })
            .collect();
        if self.drawn_catalog.borrow().as_ref() != Some(&listed) {
            self.rebuild_catalog(view);
            *self.drawn_catalog.borrow_mut() = Some(listed);
        }
        let highlighted = view
            .roles
            .iter()
            .flat_map(|role| &role.shaders)
            .find(|shader| shader.highlighted)
            .map(|shader| shader.index);
        let indices = self.catalog_indices.borrow();
        let mut lit_row = None;
        let mut position = 0;
        while let Some(row) = self.catalog_rows.row_at_index(position) {
            let index = usize::try_from(position)
                .ok()
                .and_then(|position| indices.get(position).copied().flatten());
            let lit = index.is_some() && index == highlighted;
            set_class(&row, "highlighted", lit);
            if lit {
                lit_row = Some(row);
            }
            position += 1;
        }
        if let Some(row) = &lit_row
            && self.revealed_highlight.borrow().as_ref() != Some(row)
        {
            reveal_later(&self.catalog_scroller, row);
        }
        self.revealed_highlight.replace(lit_row);
    }

    fn rebuild_catalog(&self, view: &ShaderCatalogView) {
        self.catalog_rows.remove_all();
        let mut indices = Vec::new();
        for role in &view.roles {
            let heading = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(8)
                .build();
            heading.append(
                &gtk4::Label::builder()
                    .label(role_title(role.role))
                    .css_classes(["appearance-catalog-role"])
                    .build(),
            );
            heading.append(
                &gtk4::Label::builder()
                    .label(if role.role.is_exclusive() {
                        "one at a time"
                    } else {
                        "any number, in order"
                    })
                    .css_classes(["appearance-catalog-rule"])
                    .build(),
            );
            self.catalog_rows.append(
                &gtk4::ListBoxRow::builder()
                    .child(&heading)
                    .activatable(false)
                    .selectable(false)
                    .focusable(false)
                    .css_classes(["appearance-catalog-heading"])
                    .build(),
            );
            indices.push(None);
            for shader in &role.shaders {
                let text = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .hexpand(true)
                    .build();
                text.append(
                    &gtk4::Label::builder()
                        .label(&shader.name)
                        .xalign(0.0)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .width_chars(4)
                        .css_classes(["appearance-shader-name"])
                        .build(),
                );
                text.append(
                    &gtk4::Label::builder()
                        .label(&shader.description)
                        .xalign(0.0)
                        .wrap(true)
                        .width_chars(4)
                        .css_classes(["appearance-catalog-description"])
                        .build(),
                );
                let line = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Horizontal)
                    .spacing(10)
                    .build();
                line.append(&text);
                line.append(
                    &gtk4::Image::builder()
                        .icon_name("object-select-symbolic")
                        .opacity(f64::from(u8::from(shader.in_stack)))
                        .valign(gtk4::Align::Center)
                        .tooltip_text("In the stack")
                        .css_classes(["appearance-choice-tick"])
                        .build(),
                );
                self.catalog_rows.append(
                    &gtk4::ListBoxRow::builder()
                        .child(&line)
                        .focusable(false)
                        .css_classes(["appearance-choice", "appearance-catalog-shader"])
                        .build(),
                );
                indices.push(Some(shader.index));
            }
        }
        *self.catalog_indices.borrow_mut() = indices;
    }
}

/// A role as rows name it, such as `Trail`.
const fn role_title(role: ShaderRole) -> &'static str {
    match role {
        ShaderRole::Trail => "Trail",
        ShaderRole::Overlay => "Overlay",
        ShaderRole::Landscape => "Landscape",
        ShaderRole::Typing => "Typing",
        ShaderRole::Cursor => "Cursor",
    }
}
