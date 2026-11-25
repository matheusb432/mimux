//! A project's Details page, for an existing project or one to create.

use std::{cell::Cell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::window_shell::catalog_editor::{
    CatalogEditorCommand, ProjectAvailability, ProjectDetailsView, ProjectEdit,
};
use mimux_models::{
    ProjectQuickReadMode, project::upload_directory::ProjectUploadDirectoryKind,
    terminal_layout::ProjectTerminalLayout,
};

use super::{
    CatalogEditorHandler, CatalogEditorHandlers,
    choices::{LayoutRow, ValueRow},
    extensions_row::ExtensionsRow,
    fields::{SwitchRow, TextRow, action_button, group, hint, row},
};
use crate::overlay_layer::OverlayLayer;

const QUICK_READ_MODES: &[(ProjectQuickReadMode, &str)] = &[
    (ProjectQuickReadMode::All, "Every detected file"),
    (ProjectQuickReadMode::Include, "Only some extensions"),
    (ProjectQuickReadMode::Exclude, "All but some extensions"),
    (ProjectQuickReadMode::Disabled, "Off"),
];
const UPLOAD_KINDS: &[(ProjectUploadDirectoryKind, &str)] = &[
    (
        ProjectUploadDirectoryKind::Relative,
        "Inside the project folder",
    ),
    (ProjectUploadDirectoryKind::Absolute, "Elsewhere"),
];

pub(super) struct ProjectPage {
    root: gtk4::Box,
    identity: IdentityRows,
    session_name: TextRow,
    terminal_layout: LayoutRow,
    files: FileRows,
    push_notifications: SwitchRow,
    /// Present for an existing project.
    existing: Option<ExistingRows>,
}

impl ProjectPage {
    pub(super) fn new(
        view: &ProjectDetailsView,
        layer: &OverlayLayer,
        handlers: &CatalogEditorHandlers,
    ) -> Self {
        let command = &handlers.command;
        let exists = view.availability.is_some();
        let identity = IdentityRows::new(handlers, exists);
        let session_name = TextRow::new(
            "Session name",
            (
                "project",
                Some("Its terminals' multiplexer sessions start with this name."),
            ),
            edit(command, ProjectEdit::SessionName),
        );
        let terminal_layout = LayoutRow::new(
            layer,
            (
                "The profile's layout",
                "The key bar, command menu, and floating controls on the phone.",
            ),
            edit(command, |layout: Option<_>| {
                ProjectEdit::TerminalLayout(layout.map_or_else(
                    ProjectTerminalLayout::default,
                    ProjectTerminalLayout::selected,
                ))
            }),
        );
        let files = FileRows::new(layer, command);
        let push_notifications = SwitchRow::new(
            "Push notifications",
            "Notifies subscribed devices when a session needs attention and nobody views it.",
            edit(command, ProjectEdit::PushNotifications),
        );
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["catalog-page", "catalog-details"])
            .build();
        root.append(&identity.root);
        root.append(&group(
            "Terminals",
            &[session_name.widget(), terminal_layout.widget()],
        ));
        root.append(&files.root);
        root.append(&group("Notifications", &[push_notifications.widget()]));
        let existing = exists.then(|| ExistingRows::new(&root, handlers));
        Self {
            root,
            identity,
            session_name,
            terminal_layout,
            files,
            push_notifications,
            existing,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Focuses the field a new project starts with, or an existing one's name.
    pub(super) fn focus(&self) {
        if self.existing.is_some() {
            self.identity.display_name.focus();
        } else {
            self.identity.directory.focus();
        }
    }

    pub(super) fn focus_directory(&self) {
        self.identity.directory.focus();
    }

    pub(super) fn show(&self, view: &ProjectDetailsView) {
        self.identity.show(view);
        self.session_name.show(&view.session_name);
        self.terminal_layout
            .show(&view.layouts, view.terminal_layout.selection());
        self.files.show(view);
        self.push_notifications.show(view.push_notifications);
        if let (Some(existing), Some(availability)) = (&self.existing, view.availability) {
            existing.show(availability);
        }
    }
}

struct IdentityRows {
    root: gtk4::Box,
    directory: TextRow,
    display_name: TextRow,
    project_id: TextRow,
    joins_profile: gtk4::Label,
}

impl IdentityRows {
    fn new(handlers: &CatalogEditorHandlers, exists: bool) -> Self {
        let command = &handlers.command;
        let directory = TextRow::new(
            "Folder",
            (
                "/home/me/project",
                Some("Its terminals start here, and Files opens it."),
            ),
            edit(command, ProjectEdit::Directory),
        );
        let choose = action_button("Choose folder…", "quiet");
        let choose_folder = Rc::clone(&handlers.choose_folder);
        choose.connect_clicked(move |_| choose_folder());
        directory.append(&choose);
        let display_name = TextRow::new(
            "Display name",
            ("Project name", Some("Names it in tabs and lists.")),
            edit(command, ProjectEdit::DisplayName),
        );
        let project_id = TextRow::new(
            "Project ID",
            (
                "ABC",
                Some("2–4 letters, saved uppercase. It stays the same afterwards."),
            ),
            edit(command, ProjectEdit::ProjectId),
        );
        project_id.widget().set_visible(!exists);
        let joins_profile = hint("");
        let root = group(
            "Project",
            &[
                directory.widget(),
                display_name.widget(),
                project_id.widget(),
            ],
        );
        root.append(&joins_profile);
        Self {
            root,
            directory,
            display_name,
            project_id,
            joins_profile,
        }
    }

    fn show(&self, view: &ProjectDetailsView) {
        self.directory.show(&view.directory);
        self.display_name.show(&view.display_name);
        self.project_id.show(&view.project_id);
        self.joins_profile.set_visible(view.joins_profile.is_some());
        if let Some(profile) = &view.joins_profile {
            self.joins_profile
                .set_label(&format!("It joins the profile {profile}."));
        }
    }
}

struct FileRows {
    root: gtk4::Box,
    hides_git_ignored: SwitchRow,
    quick_read: ValueRow<ProjectQuickReadMode>,
    quick_read_hint: gtk4::Label,
    extensions: ExtensionsRow,
    upload_kind: ValueRow<ProjectUploadDirectoryKind>,
    upload_directory: TextRow,
}

impl FileRows {
    fn new(layer: &OverlayLayer, command: &CatalogEditorHandler) -> Self {
        let hides_git_ignored = SwitchRow::new(
            "Hide Git-ignored files",
            "Files leaves out what .gitignore names.",
            edit(command, ProjectEdit::HideGitIgnored),
        );
        let quick_read_hint = hint("");
        let quick_read = ValueRow::new(
            layer,
            ("Quick read", Some(&quick_read_hint)),
            QUICK_READ_MODES,
            edit(command, ProjectEdit::QuickReadMode),
        );
        let extensions = ExtensionsRow::new(command);
        let upload_kind = ValueRow::new(
            layer,
            ("Uploads go", None),
            UPLOAD_KINDS,
            edit(command, ProjectEdit::UploadDirectoryKind),
        );
        let upload_directory = TextRow::new(
            "Upload folder",
            ("", None),
            edit(command, ProjectEdit::UploadDirectory),
        );
        let root = group(
            "Files",
            &[
                hides_git_ignored.widget(),
                quick_read.widget(),
                extensions.widget(),
                upload_kind.widget(),
                upload_directory.widget(),
            ],
        );
        Self {
            root,
            hides_git_ignored,
            quick_read,
            quick_read_hint,
            extensions,
            upload_kind,
            upload_directory,
        }
    }

    fn show(&self, view: &ProjectDetailsView) {
        self.hides_git_ignored.show(view.hides_git_ignored);
        self.quick_read.show(view.quick_read_mode);
        self.quick_read_hint
            .set_label(quick_read_hint(view.quick_read_mode));
        self.extensions
            .widget()
            .set_visible(view.extensions.is_some());
        if let Some(extensions) = &view.extensions {
            self.extensions.show(extensions);
        }
        self.upload_kind.show(view.upload_directory_kind);
        self.upload_directory.show(&view.upload_directory);
        self.upload_directory
            .text()
            .set_placeholder_text(Some(match view.upload_directory_kind {
                ProjectUploadDirectoryKind::Relative => "uploads",
                ProjectUploadDirectoryKind::Absolute => "/home/me/uploads",
            }));
    }
}

struct ExistingRows {
    availability_hint: gtk4::Label,
    availability: gtk4::Button,
    shown: Rc<Cell<Option<ProjectAvailability>>>,
}

impl ExistingRows {
    fn new(page: &gtk4::Box, handlers: &CatalogEditorHandlers) -> Self {
        let shown: Rc<Cell<Option<ProjectAvailability>>> = Rc::default();
        let availability = action_button("Pause project", "quiet");
        let handler = Rc::clone(&handlers.command);
        let pressed = Rc::clone(&shown);
        availability.connect_clicked(move |_| match pressed.get() {
            Some(ProjectAvailability::Active) => handler(CatalogEditorCommand::PauseProject),
            Some(ProjectAvailability::Paused) => handler(CatalogEditorCommand::ResumeProject),
            Some(ProjectAvailability::Unmanaged) | None => {}
        });
        let availability_hint = hint("");
        page.append(&group(
            "Availability",
            &[&row("Status", &availability, &[&availability_hint])],
        ));
        page.append(&delete_group(
            "Delete project…",
            "Removes it from Mimux. Its folder and sessions stay.",
            handlers,
        ));
        Self {
            availability_hint,
            availability,
            shown,
        }
    }

    fn show(&self, availability: ProjectAvailability) {
        let (label, hint) = match availability {
            ProjectAvailability::Active => (
                "Pause project",
                "Active. Pausing hides it from profiles, Files, and Terminal; its sessions keep \
                 running.",
            ),
            ProjectAvailability::Paused => (
                "Resume project",
                "Paused, so it is hidden from profiles, Files, and Terminal.",
            ),
            ProjectAvailability::Unmanaged => (
                "Resume project",
                "Out of management and hidden as a paused project is. `mimux project manage` \
                 brings it back.",
            ),
        };
        self.availability.set_label(label);
        self.availability
            .set_sensitive(availability != ProjectAvailability::Unmanaged);
        self.availability_hint.set_label(hint);
        self.shown.set(Some(availability));
    }
}

/// The group that deletes what the page edits, set apart from the fields.
pub(super) fn delete_group(
    label: &str,
    hint_text: &str,
    handlers: &CatalogEditorHandlers,
) -> gtk4::Box {
    let delete = action_button(label, "destructive");
    let handler = Rc::clone(&handlers.command);
    delete.connect_clicked(move |_| handler(CatalogEditorCommand::Delete));
    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(14)
        .css_classes(["catalog-delete"])
        .build();
    let text = hint(hint_text);
    text.set_hexpand(true);
    root.append(&text);
    root.append(&delete);
    root
}

/// Sends the edit `make` builds from each value a control takes.
fn edit<T: 'static>(
    command: &CatalogEditorHandler,
    make: impl Fn(T) -> ProjectEdit + 'static,
) -> impl Fn(T) + 'static {
    let command = Rc::clone(command);
    move |value| command(CatalogEditorCommand::EditProject(make(value)))
}

const fn quick_read_hint(mode: ProjectQuickReadMode) -> &'static str {
    match mode {
        ProjectQuickReadMode::All => "Quick read offers every file it detects.",
        ProjectQuickReadMode::Include => "Quick read offers only files with these extensions.",
        ProjectQuickReadMode::Exclude => "Quick read leaves out files with these extensions.",
        ProjectQuickReadMode::Disabled => {
            "Quick read is hidden, and Mimux records no files for this project."
        }
    }
}
