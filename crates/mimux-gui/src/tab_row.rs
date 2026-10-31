//! The Mimux-owned tab row: one tab per session tab, a project-colored underline running beneath
//! each run of one project's neighboring tabs, an optional notice, an upload's status, then the
//! new-tab button.
//!
//! Tabs share the row's width equally down to their minimum, the room of the session mark and the
//! shown tab's close button, then scroll instead of widening the window; [`tab_fit`] decides what a
//! narrow tab drops. A tab that comes grows into the row and one that goes shrinks out of it, as
//! [`tab_motion`] decides and the [`tab_strip`] draws, along with the underlines. Tabs are reused
//! by id and update only when their entry or host monogram changed.

mod strip_layout;
mod tab_content;
mod tab_fit;
mod tab_motion;
mod tab_strip;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::{
    host_monogram::{HostMonogram, HostMonograms},
    row::{HostBadge, TabRowEntry},
    tabs::NativeTabId,
    uploads::UploadStatusView,
};
use mimux_models::{agents::SessionMark, rgb_color::RgbColor};

use self::{
    tab_content::{TabChildren, TabContent},
    tab_strip::{ProjectUnderline, StripEntry, TabStrip, UNDERLINE_ROOM_PX},
};
use crate::{
    motion,
    project_icon::ProjectIconImage,
    session_mark::{SessionMarkView, mark_class, mark_description},
    tab_actions::TabAction,
    upload_feedback::UploadStatus,
    widget_parts::{HostMarker, MarkedMachine, set_class},
};

const NOTICE_WIDTH_CHARS_MAX: i32 = 28;
/// The PWA's tabs draw their project icon this size.
const TAB_ICON_PX: i32 = 15;
const PRIMARY_BUTTON: u32 = 1;
const MIDDLE_BUTTON: u32 = 2;

pub(crate) struct TabRow {
    row: gtk4::Box,
    strip: TabStrip,
    notice: gtk4::Label,
    upload: UploadStatus,
    shown: RefCell<Vec<Tab>>,
    selected_shown: Cell<Option<NativeTabId>>,
}

impl TabRow {
    pub(crate) fn new() -> Self {
        let strip = TabStrip::new();
        strip.set_hexpand(true);
        let viewport = gtk4::Viewport::builder().child(&strip).build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .hexpand(true)
            .child(&viewport)
            .build();
        let notice = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(NOTICE_WIDTH_CHARS_MAX)
            .valign(gtk4::Align::Center)
            .margin_bottom(UNDERLINE_ROOM_PX)
            .css_classes(["tab-row-notice"])
            .visible(false)
            .build();
        let upload = UploadStatus::new(UNDERLINE_ROOM_PX);
        let new_tab = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .action_name(TabAction::New.detailed())
            .tooltip_text("New tab")
            .valign(gtk4::Align::Center)
            .margin_bottom(UNDERLINE_ROOM_PX)
            .css_classes(["flat"])
            .build();
        let row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .css_classes(["tab-row"])
            .build();
        row.append(&scroller);
        row.append(&notice);
        row.append(upload.widget());
        row.append(&new_tab);
        Self {
            row,
            strip,
            notice,
            upload,
            shown: RefCell::default(),
            selected_shown: Cell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.row
    }

    /// Names `notice` before the new-tab button, or nothing when it is empty. The quake, which has
    /// no header, says here why a request failed or its server connection dropped.
    pub(crate) fn show_notice(&self, notice: &str) {
        self.notice.set_label(notice);
        self.notice
            .set_tooltip_text(Some(notice).filter(|notice| !notice.is_empty()));
        self.notice.set_visible(!notice.is_empty());
    }

    /// Shows an upload's progress or result before the new-tab button, fading it out without one.
    pub(crate) fn show_upload(&self, status: Option<&UploadStatusView>) {
        self.upload.show(status);
    }

    /// Shows `entries` in order, reusing the tabs of ids already shown, and keeps a newly
    /// selected tab in view. A tab that is no longer shown gives up its clicks, keyboard, and
    /// selected look at once and shrinks out of the row.
    pub(crate) fn show(&self, entries: &[TabRowEntry], monograms: &HostMonograms) {
        let mut shown = self.shown.borrow_mut();
        let mut previous: HashMap<NativeTabId, Tab> =
            shown.drain(..).map(|tab| (tab.id, tab)).collect();
        let mut strip_entries = Vec::with_capacity(entries.len());
        for entry in entries {
            let tab = previous
                .remove(&entry.id)
                .unwrap_or_else(|| Tab::new(entry.id));
            tab.show(entry, monograms);
            strip_entries.push(tab.strip_entry(entry));
            shown.push(tab);
        }
        for tab in previous.into_values() {
            tab.leave();
        }
        self.strip.show(strip_entries);
        let selected = entries.iter().find(|entry| entry.selected);
        let selected_id = selected.map(|entry| entry.id);
        if self.selected_shown.replace(selected_id) != selected_id
            && let Some(entry) = selected
        {
            self.strip.keep_in_view(entry.key.clone());
        }
    }
}

struct Tab {
    id: NativeTabId,
    content: TabContent,
    mark: SessionMarkView,
    icon: ProjectIconImage,
    name: gtk4::Label,
    program: gtk4::Label,
    host: HostMarker,
    close: gtk4::Button,
    /// The entry and host monogram last shown.
    shown: RefCell<Option<(TabRowEntry, Option<HostMonogram>)>>,
}

impl Tab {
    fn new(id: NativeTabId) -> Self {
        let target = id.get().to_variant();
        let mark = SessionMarkView::new();
        let icon = ProjectIconImage::new(TAB_ICON_PX);
        icon.widget().set_visible(false);
        let name = gtk4::Label::builder()
            .xalign(0.0)
            .css_classes(["tab-name"])
            .build();
        let program = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .xalign(0.0)
            .css_classes(["tab-program"])
            .visible(false)
            .build();
        let host = HostMarker::monogram();
        host.widget().set_visible(false);
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close tab")
            .valign(gtk4::Align::Center)
            .action_name(TabAction::Close.detailed())
            .css_classes(["flat", "circular", "tab-close"])
            .focus_on_click(false)
            .visible(false)
            .build();
        close.set_action_target_value(Some(&target));
        let content = TabContent::new(TabChildren {
            mark: mark.widget().clone().upcast(),
            icon: icon.widget().clone().upcast(),
            name: name.clone(),
            program: program.clone(),
            host: host.widget().clone().upcast(),
            close: close.clone().upcast(),
        });
        content.add_css_class("tab");
        content.add_controller(click_gesture(id));
        Self {
            id,
            content,
            mark,
            icon,
            name,
            program,
            host,
            close,
            shown: RefCell::new(None),
        }
    }

    fn show(&self, entry: &TabRowEntry, monograms: &HostMonograms) {
        let monogram = entry
            .host
            .as_ref()
            .map(|badge| monograms.monogram(badge.host.as_ref()));
        if self
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|shown| shown.0 == *entry && shown.1 == monogram)
        {
            return;
        }
        let tab_title = entry
            .project
            .as_ref()
            .map(|project| (&project.appearance, project.appearance.terminal_tab_title()));
        match tab_title {
            Some((appearance, title)) if title.shows_icon() => {
                self.icon.show(appearance.icon(), appearance.color());
                self.icon.widget().set_visible(true);
            }
            Some(_) | None => self.icon.widget().set_visible(false),
        }
        let text_shown = tab_title.is_none_or(|(_, title)| title.shows_name());
        self.name.set_label(&entry.label.primary);
        self.name.set_visible(text_shown);
        let program = entry.label.program.as_deref().unwrap_or_default();
        self.program.set_label(program);
        self.program.set_visible(text_shown && !program.is_empty());
        self.mark.show(entry.mark);
        // A tab whose agent waits on the owner or failed tints itself, after the pick.
        for mark in [SessionMark::NeedsOwner, SessionMark::Failed] {
            set_class(&self.content, mark_class(mark), entry.mark == Some(mark));
        }
        self.show_host(entry.host.as_ref(), monograms);
        set_class(&self.content, "selected", entry.selected);
        set_class(&self.content, "stopped", entry.stopped);
        self.content
            .set_tooltip_markup(Some(&tooltip_markup(entry)));
        self.close.set_visible(entry.selected);
        self.shown.replace(Some((entry.clone(), monogram)));
    }

    fn strip_entry(&self, entry: &TabRowEntry) -> StripEntry {
        StripEntry {
            key: entry.key.clone(),
            content: self.content.clone(),
            project: entry.project.as_ref().map(|project| ProjectUnderline {
                project: project.id.clone(),
                rgb: RgbColor::from(project.appearance.color()).components(),
            }),
        }
    }

    /// Gives up the tab's clicks, keyboard, hover, tooltip, and selected look as it starts to
    /// leave the row, and hides it from assistive technologies.
    fn leave(&self) {
        let content = self.content.upcast_ref::<gtk4::Widget>();
        content.set_can_target(false);
        content.set_can_focus(false);
        motion::release_focus(content);
        // Hover lasts until the pointer next moves, which an untargetable tab would not see.
        content.unset_state_flags(gtk4::StateFlags::PRELIGHT);
        content.remove_css_class("selected");
        content.set_has_tooltip(false);
        content.update_state(&[gtk4::accessible::State::Hidden(true)]);
        self.close.set_visible(false);
    }

    fn show_host(&self, badge: Option<&HostBadge>, monograms: &HostMonograms) {
        let Some(badge) = badge else {
            self.host.widget().set_visible(false);
            return;
        };
        self.host.show(marked_machine(badge), monograms);
        self.host.widget().set_visible(true);
    }
}

fn marked_machine(badge: &HostBadge) -> MarkedMachine<'_> {
    MarkedMachine::Remote {
        host: badge.host.as_ref(),
        offline: badge.offline,
    }
}

/// A primary press selects the tab and a middle press closes it. The primary press stays
/// unclaimed, since claiming it would cancel the close button's click.
fn click_gesture(id: NativeTabId) -> gtk4::GestureClick {
    let gesture = gtk4::GestureClick::builder().button(0).build();
    gesture.connect_pressed(move |gesture, _, _, _| {
        let action = match gesture.current_button() {
            PRIMARY_BUTTON => TabAction::Select,
            MIDDLE_BUTTON => {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                TabAction::Close
            }
            _ => return,
        };
        if let Some(widget) = gesture.widget()
            && let Err(error) =
                widget.activate_action(action.detailed(), Some(&id.get().to_variant()))
        {
            eprintln!("activating {}: {error}", action.detailed());
        }
    });
    gesture
}

/// The tab's name and program title, and where it runs, which a narrow tab's hidden monogram
/// would otherwise not tell.
fn tooltip_markup(entry: &TabRowEntry) -> String {
    let label = &entry.label;
    let program = label
        .program
        .as_ref()
        .map(|program| {
            format!(
                " <span alpha=\"50%\">— {}</span>",
                glib::markup_escape_text(program)
            )
        })
        .unwrap_or_default();
    let stopped = if entry.stopped { " (stopped)" } else { "" };
    let host = entry
        .host
        .as_ref()
        .map(|badge| {
            format!(
                "\n{}",
                glib::markup_escape_text(&marked_machine(badge).description())
            )
        })
        .unwrap_or_default();
    let mark = entry
        .mark
        .and_then(mark_description)
        .map(|description| format!("\n{description}"))
        .unwrap_or_default();
    format!(
        "<b>{}</b>{program}{stopped}{host}{mark}",
        glib::markup_escape_text(&label.primary)
    )
}
