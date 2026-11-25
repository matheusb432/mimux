//! A profile's Details page, and the page that creates one.

use std::rc::Rc;

use gtk4::prelude::*;
use mimux_gui::window_shell::catalog_editor::{
    CatalogEditorCommand, NewProfileView, ProfileDetailsView, ProfileEdit,
};
use mimux_models::ProfileFileFilter;

use super::{
    CatalogEditorHandler, CatalogEditorHandlers,
    choices::{LayoutRow, ValueRow},
    fields::{TextRow, action_button, group, hint, row},
    project_page::delete_group,
};
use crate::overlay_layer::OverlayLayer;

const FILE_FILTERS: &[(ProfileFileFilter, &str)] = &[
    (
        ProfileFileFilter::ProfileProjects,
        "Only its projects' folders",
    ),
    (ProfileFileFilter::AllFiles, "Every folder"),
];

pub(super) struct ProfilePage {
    root: gtk4::Box,
    name: TextRow,
    file_filter: ValueRow<ProfileFileFilter>,
    terminal_layout: LayoutRow,
    members: gtk4::Label,
    use_profile: gtk4::Button,
    use_hint: gtk4::Label,
}

impl ProfilePage {
    pub(super) fn new(layer: &OverlayLayer, handlers: &CatalogEditorHandlers) -> Self {
        let name = name_row(handlers);
        let file_filter = ValueRow::new(
            layer,
            (
                "Files shows",
                Some(&hint("Which folders Files lists under this profile.")),
            ),
            FILE_FILTERS,
            edit(&handlers.command, ProfileEdit::FileFilter),
        );
        let terminal_layout = LayoutRow::new(
            layer,
            (
                "The default layout",
                "For its projects that choose no layout of their own.",
            ),
            edit(&handlers.command, ProfileEdit::TerminalLayout),
        );
        let members = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["catalog-value"])
            .build();
        let edit_members = action_button("Edit projects…", "quiet");
        let handler = Rc::clone(&handlers.command);
        edit_members.connect_clicked(move |_| handler(CatalogEditorCommand::EditMembers));
        let members_line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        members_line.append(&members);
        members_line.append(&edit_members);
        let use_profile = action_button("Use this profile", "quiet");
        let handler = Rc::clone(&handlers.command);
        use_profile.connect_clicked(move |_| handler(CatalogEditorCommand::UseProfile));
        let use_hint = hint("");
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["catalog-page", "catalog-details"])
            .build();
        root.append(&group(
            "Profile",
            &[
                name.widget(),
                &row("Projects", &members_line, &[]),
                &row("In this window", &use_profile, &[&use_hint]),
            ],
        ));
        root.append(&group(
            "Files and terminals",
            &[file_filter.widget(), terminal_layout.widget()],
        ));
        root.append(&delete_group(
            "Delete profile…",
            "Removes it and its project list. Its projects stay.",
            handlers,
        ));
        Self {
            root,
            name,
            file_filter,
            terminal_layout,
            members,
            use_profile,
            use_hint,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn focus(&self) {
        self.name.focus();
    }

    pub(super) fn show(&self, view: &ProfileDetailsView) {
        self.name.show(&view.name);
        self.file_filter.show(view.file_filter);
        self.terminal_layout
            .show(&view.layouts, view.terminal_layout);
        self.members.set_label(&view.members);
        if view.in_use && self.use_profile.has_focus() {
            self.focus();
        }
        self.use_profile.set_sensitive(!view.in_use);
        self.use_hint.set_label(if view.in_use {
            "This window already shows it."
        } else {
            "Switches this window to it."
        });
    }
}

pub(super) struct NewProfilePage {
    root: gtk4::Box,
    name: TextRow,
}

impl NewProfilePage {
    pub(super) fn new(handlers: &CatalogEditorHandlers) -> Self {
        let name = name_row(handlers);
        let handler = Rc::clone(&handlers.command);
        name.text()
            .connect_activate(move |_| handler(CatalogEditorCommand::Save));
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["catalog-page", "catalog-details"])
            .build();
        root.append(&group("Profile", &[name.widget()]));
        let after = hint("Choose its icon, color, and projects once it is created.");
        after.add_css_class("catalog-after");
        root.append(&after);
        Self { root, name }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn focus(&self) {
        self.name.focus();
    }

    pub(super) fn show(&self, view: &NewProfileView) {
        self.name.show(&view.name);
    }
}

fn name_row(handlers: &CatalogEditorHandlers) -> TextRow {
    TextRow::new(
        "Name",
        ("Work", Some("Each profile has its own name.")),
        edit(&handlers.command, ProfileEdit::Name),
    )
}

/// Sends the edit `make` builds from each value a control takes.
fn edit<T: 'static>(
    command: &CatalogEditorHandler,
    make: impl Fn(T) -> ProfileEdit + 'static,
) -> impl Fn(T) + 'static {
    let command = Rc::clone(command);
    move |value| command(CatalogEditorCommand::EditProfile(make(value)))
}
