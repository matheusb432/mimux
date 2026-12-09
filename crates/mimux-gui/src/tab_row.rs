//! The Mimux-owned tab row: one tab per session tab, a project-colored underline running beneath
//! each run of one project's neighboring tabs, one chip per away host whose tabs the row tucks
//! away, an optional notice, then an upload's status; the quake ends it with its new-tab button.
//!
//! Tabs share the row's whole width equally down to their minimum, the room of the session mark
//! and the shown tab's close button, then scroll instead of widening the window; other tabs show
//! their close button only while hovered, without widening. [`tab_fit`] decides what a narrow tab
//! drops, and [`strip_hold`] when tabs keep their widths while the pointer stays over them after
//! one closed. A tab that comes grows into the row and one that goes shrinks out of it, as
//! [`tab_motion`] decides and the [`tab_strip`] draws, along with the underlines. Tabs are reused
//! by id and update only when their entry or host monogram changed. The shown tab glows in its
//! project's color, as [`tab_glow`] decides. A right click opens the tab's [`tab_menu`]. In a row
//! whose tabs drag, a project's tab moves within its run, or the whole run among the runs, as
//! [`tab_drag`] decides.

mod strip_hold;
mod strip_layout;
mod tab_content;
mod tab_drag;
mod tab_fit;
mod tab_glow;
pub(crate) mod tab_menu;
mod tab_motion;
mod tab_strip;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};

use gtk4::{gdk, glib, prelude::*};
use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_gui::window_shell::{
    host_monogram::{HostMonogram, HostMonograms},
    host_shelf::HostShelf,
    row::{HostBadge, TabRowEntry, TabRowKey},
    tabs::NativeTabId,
    uploads::UploadStatusView,
};
use mimux_models::{agents::SessionMark, rgb_color::RgbColor};

pub(crate) use self::tab_glow::TabGlowLook;
use self::{
    tab_content::{TabChildren, TabClose, TabContent},
    tab_menu::{TabMenu, TabMenuHooks},
    tab_strip::{ProjectUnderline, StripEntry, TabStrip, UNDERLINE_ROOM_PX},
};
use crate::{
    appearance_icon::AppearanceIconImage,
    motion,
    overlay_layer::{OverlayLayer, PanelSide},
    session_mark::{SessionMarkView, mark_class, mark_description},
    symbolic_icon::SymbolicIconImage,
    tab_actions::TabAction,
    upload_feedback::UploadStatus,
    widget_parts::{HostMarker, MarkedMachine, set_class},
};

/// Receives a drop that moved tabs.
pub(crate) type TabMoveHandler = Rc<dyn Fn(MoveDesktopTabs)>;

const NOTICE_WIDTH_CHARS_MAX: i32 = 28;
const HOST_SHELF_SPACING_PX: i32 = 2;
const HOST_SHELF_COUNT_SPACING_PX: i32 = 5;
/// The style class of the scrolled strip holding the tabs.
pub(crate) const STRIP_CSS_CLASS: &str = "tab-strip";
/// The PWA's tabs draw their project icon this size.
const TAB_ICON_PX: i32 = 15;
/// What a tab outside every project shows where a project tab shows its icon, as the quake's
/// list does for such a session.
const SCRATCH_GLYPH_ICON: &str = "utilities-terminal-symbolic";
const SETTINGS_GLYPH_ICON: &str = "emblem-system-symbolic";
/// What a local shell tab shows in place of a project icon: this computer, since the shell runs
/// here rather than on the server.
const LOCAL_SHELL_GLYPH_ICON: &str = "computer-symbolic";
/// The local shell tab tooltip's line, after its name.
const LOCAL_SHELL_TOOLTIP: &str = "Runs on this computer, outside the Mimux server and the phone.\nUploads, path previews, and agent marks need a server session.";
/// What a tab showing its session's scratch companion adds after the name, as tmux's status bar
/// does.
const SCRATCH_MARKER_GLYPH: &str = "\u{270F}";
const SCRATCH_MARKER_LABEL: &str = "scratch";
/// The tooltip's line for a tab showing its session's scratch companion.
const SCRATCH_TOOLTIP: &str = "Shows the session\u{2019}s scratch; Alt+W switches back";

pub(crate) struct TabRow {
    row: gtk4::Box,
    strip: TabStrip,
    /// One chip per away host, after the tabs.
    shelves: gtk4::Box,
    shelves_shown: RefCell<(Vec<HostShelf>, HostMonograms)>,
    notice: gtk4::Label,
    upload: UploadStatus,
    menu: Rc<TabMenu>,
    shown: RefCell<Vec<Tab>>,
    selected_shown: Cell<Option<NativeTabId>>,
}

impl TabRow {
    /// A row whose tabs' menus open on `layer` on `menu_side` of a tab, toward the terminal.
    pub(crate) fn new(layer: &OverlayLayer, menu_side: PanelSide, hooks: TabMenuHooks) -> Self {
        let strip = TabStrip::new();
        strip.set_hexpand(true);
        let viewport = gtk4::Viewport::builder().child(&strip).build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .hexpand(true)
            .child(&viewport)
            .css_classes([STRIP_CSS_CLASS])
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
        let row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .css_classes(["tab-row"])
            .build();
        let shelves = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(HOST_SHELF_SPACING_PX)
            .valign(gtk4::Align::Center)
            .margin_bottom(UNDERLINE_ROOM_PX)
            .css_classes(["host-shelves"])
            .visible(false)
            .build();
        row.append(&scroller);
        row.append(&shelves);
        row.append(&notice);
        row.append(upload.widget());
        let menu = TabMenu::new(layer, menu_side, hooks);
        Self {
            row,
            strip,
            shelves,
            shelves_shown: RefCell::default(),
            notice,
            upload,
            menu,
            shown: RefCell::default(),
            selected_shown: Cell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.row
    }

    /// Ends the row with a button, lined up with the tabs above their underlines.
    pub(crate) fn append_button(&self, button: &gtk4::Button) {
        button.set_valign(gtk4::Align::Center);
        button.set_margin_bottom(UNDERLINE_ROOM_PX);
        self.row.append(button);
    }

    /// Lets a project's tabs move by dragging them, handing each drop to `moved`.
    pub(crate) fn enable_drag(&self, moved: TabMoveHandler) {
        self.strip.enable_drag(moved);
    }

    /// Draws the shown tab's glow in `look` instead of [`TabGlowLook::WINDOW`], as a development
    /// scene compares looks.
    pub(crate) fn set_glow_look(&self, look: TabGlowLook) {
        self.strip.set_glow_look(look);
    }

    /// Names `notice` after the tabs, or nothing when it is empty. The quake, which has no header,
    /// says here why a request failed or its server connection dropped.
    pub(crate) fn show_notice(&self, notice: &str) {
        self.notice.set_label(notice);
        self.notice
            .set_tooltip_text(Some(notice).filter(|notice| !notice.is_empty()));
        self.notice.set_visible(!notice.is_empty());
    }

    /// Shows an upload's progress or result after the tabs, fading it out without one.
    pub(crate) fn show_upload(&self, status: Option<&UploadStatusView>) {
        self.upload.show(status);
    }

    /// Opens tab `id`'s menu at its middle, as a right click there does.
    pub(crate) fn open_menu(&self, id: NativeTabId) {
        let shown = self.shown.borrow();
        if let Some(tab) = shown.iter().find(|tab| tab.id == id) {
            let content = tab.content.upcast_ref::<gtk4::Widget>();
            self.menu
                .open(id, content, f64::from(content.width()) / 2.0);
        }
    }

    /// Ends the tabs with one chip per away host of `shelves`: the host's monogram in the dashed
    /// outline of a host that does not answer and the count of its tabs the row tucks away. A
    /// click lists them.
    pub(crate) fn show_shelves(&self, shelves: &[HostShelf], monograms: &HostMonograms) {
        {
            let shown = self.shelves_shown.borrow();
            if shown.0 == shelves && shown.1 == *monograms {
                return;
            }
        }
        while let Some(chip) = self.shelves.first_child() {
            self.shelves.remove(&chip);
        }
        for shelf in shelves {
            self.shelves.append(&host_shelf_chip(shelf, monograms));
        }
        self.shelves.set_visible(!shelves.is_empty());
        self.shelves_shown
            .replace((shelves.to_vec(), monograms.clone()));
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
                .unwrap_or_else(|| Tab::new(entry.id, Rc::downgrade(&self.menu)));
            tab.show(entry, monograms);
            strip_entries.push(tab.strip_entry(entry));
            shown.push(tab);
        }
        for tab in previous.into_values() {
            tab.leave();
        }
        self.menu.follow(entries.iter().map(|entry| entry.id));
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

fn host_shelf_chip(shelf: &HostShelf, monograms: &HostMonograms) -> gtk4::Button {
    let marker = HostMarker::monogram();
    marker.show(
        MarkedMachine::Remote {
            host: shelf.host().as_ref(),
            offline: true,
        },
        monograms,
    );
    // The chip's own tooltip says more than where a session runs.
    marker.widget().set_tooltip_text(None);
    let count = gtk4::Label::builder()
        .label(shelf.tabs.len().to_string())
        .css_classes(["host-shelf-count"])
        .build();
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(HOST_SHELF_COUNT_SPACING_PX)
        .build();
    content.append(marker.widget());
    content.append(&count);
    let label = shelf.label();
    let chip = gtk4::Button::builder()
        .child(&content)
        .tooltip_text(format!("{label}\nClick to list them"))
        .action_name(TabAction::ShowHostTabs.detailed())
        .action_target(&shelf.host().to_string().to_variant())
        .css_classes(["flat", "host-shelf"])
        .build();
    chip.update_property(&[gtk4::accessible::Property::Label(&label)]);
    chip
}

struct Tab {
    id: NativeTabId,
    content: TabContent,
    mark: SessionMarkView,
    icon: AppearanceIconImage,
    glyph: SymbolicIconImage,
    /// Holds the project icon or the scratch glyph, whichever shows.
    icon_slot: gtk4::Box,
    name: gtk4::Label,
    /// Says the tab shows its session's scratch companion, as tmux's status bar does.
    scratch: gtk4::Box,
    program: gtk4::Label,
    host: HostMarker,
    /// The entry and host monogram last shown.
    shown: RefCell<Option<(TabRowEntry, Option<HostMonogram>)>>,
}

impl Tab {
    fn new(id: NativeTabId, menu: Weak<TabMenu>) -> Self {
        let target = id.get().to_variant();
        let mark = SessionMarkView::new();
        let icon = AppearanceIconImage::new(TAB_ICON_PX);
        icon.widget().set_visible(false);
        let glyph = SymbolicIconImage::new(TAB_ICON_PX);
        glyph.widget().set_valign(gtk4::Align::Center);
        glyph.widget().add_css_class("tab-glyph");
        glyph.widget().set_visible(false);
        let icon_slot = gtk4::Box::builder().valign(gtk4::Align::Center).build();
        icon_slot.append(icon.widget());
        icon_slot.append(glyph.widget());
        let name = gtk4::Label::builder()
            .xalign(0.0)
            .css_classes(["tab-name"])
            .build();
        let scratch = scratch_marker();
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
            icon: icon_slot.clone().upcast(),
            name: name.clone(),
            scratch: scratch.clone().upcast(),
            program: program.clone(),
            host: host.widget().clone().upcast(),
            close: close.upcast(),
        });
        content.add_css_class("tab");
        content.add_controller(click_gesture(id, menu));
        Self {
            id,
            content,
            mark,
            icon,
            glyph,
            icon_slot,
            name,
            scratch,
            program,
            host,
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
        let (icon_shown, glyph_shown) = match tab_title {
            Some((appearance, title)) if title.shows_icon() => {
                self.icon
                    .show_project(appearance.icon(), appearance.color());
                (true, false)
            }
            Some(_) => (false, false),
            None => {
                self.glyph.show(match entry.key {
                    TabRowKey::Settings => SETTINGS_GLYPH_ICON,
                    TabRowKey::LocalShell(_) => LOCAL_SHELL_GLYPH_ICON,
                    TabRowKey::Session(_) => SCRATCH_GLYPH_ICON,
                });
                (false, true)
            }
        };
        self.icon.widget().set_visible(icon_shown);
        self.glyph.widget().set_visible(glyph_shown);
        self.icon_slot.set_visible(icon_shown || glyph_shown);
        let text_shown = tab_title.is_none_or(|(_, title)| title.shows_name());
        self.name.set_label(&entry.label.primary);
        self.name.set_visible(text_shown);
        let program = entry.label.program.as_deref().unwrap_or_default();
        self.program.set_label(program);
        self.program.set_visible(text_shown && !program.is_empty());
        self.scratch.set_visible(entry.scratch);
        self.mark.show(entry.mark);
        // A tab whose agent needs the owner or failed tints itself, as the Agents panel's cards do.
        for mark in [SessionMark::NeedsOwner, SessionMark::Failed] {
            set_class(&self.content, mark_class(mark), entry.mark == Some(mark));
        }
        self.show_host(entry.host.as_ref(), monograms);
        set_class(&self.content, "selected", entry.selected);
        set_class(&self.content, "stopped", entry.stopped);
        self.content
            .set_tooltip_markup(Some(&tooltip_markup(entry)));
        self.content.set_close(if entry.selected {
            TabClose::Kept
        } else {
            TabClose::OnHover
        });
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
            selected: entry.selected,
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
        self.content.set_close(TabClose::Never);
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

/// A pencil and `scratch` on a near-black pill, as tmux's status bar marks a scratch companion.
fn scratch_marker() -> gtk4::Box {
    let marker = gtk4::Box::builder()
        .spacing(4)
        .valign(gtk4::Align::Center)
        .css_classes(["tab-scratch"])
        .visible(false)
        .build();
    marker.append(
        &gtk4::Label::builder()
            .label(SCRATCH_MARKER_GLYPH)
            .css_classes(["tab-scratch-glyph"])
            .build(),
    );
    marker.append(&gtk4::Label::new(Some(SCRATCH_MARKER_LABEL)));
    marker
}

fn marked_machine(badge: &HostBadge) -> MarkedMachine<'_> {
    MarkedMachine::Remote {
        host: badge.host.as_ref(),
        offline: badge.offline,
    }
}

/// A primary click selects the tab, unless it lands on the close button, a middle press closes
/// it, and a secondary press opens its menu. The primary press stays unclaimed, since claiming it
/// would cancel the close button's click. It selects on release, so a press the strip's drag
/// claims, which cancels this gesture, moves the tab without showing it, and the keyboard stays
/// with the shown terminal.
fn click_gesture(id: NativeTabId, menu: Weak<TabMenu>) -> gtk4::GestureClick {
    let gesture = gtk4::GestureClick::builder().button(0).build();
    gesture.connect_pressed(move |gesture, _, x, _| match gesture.current_button() {
        gdk::BUTTON_MIDDLE => {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            activate(gesture, TabAction::Close, id);
        }
        gdk::BUTTON_SECONDARY => {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            if let (Some(menu), Some(widget)) = (menu.upgrade(), gesture.widget()) {
                menu.open(id, &widget, x);
            }
        }
        _ => {}
    });
    gesture.connect_released(move |gesture, _, x, y| {
        if gesture.current_button() != gdk::BUTTON_PRIMARY {
            return;
        }
        let Some(content) = gesture.widget().and_downcast::<TabContent>() else {
            return;
        };
        let on_close = content
            .pick(x, y, gtk4::PickFlags::DEFAULT)
            .is_some_and(|picked| content.is_close(&picked));
        if content.contains(x, y) && !on_close {
            activate(gesture, TabAction::Select, id);
        }
    });
    gesture
}

fn activate(gesture: &gtk4::GestureClick, action: TabAction, id: NativeTabId) {
    if let Some(widget) = gesture.widget()
        && let Err(error) = widget.activate_action(action.detailed(), Some(&id.get().to_variant()))
    {
        eprintln!("activating {}: {error}", action.detailed());
    }
}

/// The tab's name and program title, whether it shows its scratch, and where it runs, which a
/// narrow tab's hidden monogram would otherwise not tell.
fn tooltip_markup(entry: &TabRowEntry) -> String {
    let label = &entry.label;
    let program = label.program.as_ref().map_or_default(|program| {
        format!(
            " <span alpha=\"50%\">— {}</span>",
            glib::markup_escape_text(program)
        )
    });
    let stopped = if entry.stopped { " (stopped)" } else { "" };
    let local_shell = if matches!(entry.key, TabRowKey::LocalShell(_)) {
        format!("\n{LOCAL_SHELL_TOOLTIP}")
    } else {
        String::new()
    };
    let scratch = if entry.scratch {
        format!("\n{SCRATCH_TOOLTIP}")
    } else {
        String::new()
    };
    let host = entry.host.as_ref().map_or_default(|badge| {
        format!(
            "\n{}",
            glib::markup_escape_text(&marked_machine(badge).description())
        )
    });
    let mark = entry
        .mark
        .and_then(mark_description)
        .map_or_default(|description| format!("\n{description}"));
    format!(
        "<b>{}</b>{program}{stopped}{local_shell}{scratch}{host}{mark}",
        glib::markup_escape_text(&label.primary)
    )
}

#[cfg(test)]
mod tests {
    use mimux_gui::window_shell::{row::TabLabel, tabs::WindowTabs};
    use mimux_models::RemoteHost;

    use super::*;

    fn entry(primary: &str, program: Option<&str>) -> TabRowEntry {
        TabRowEntry {
            id: WindowTabs::with_startup_picker().add_settings(0).unwrap(),
            key: TabRowKey::Settings,
            label: TabLabel {
                primary: primary.to_owned(),
                program: program.map(str::to_owned),
            },
            host: None,
            project: None,
            mark: None,
            selected: false,
            stopped: false,
            scratch: false,
        }
    }

    #[test]
    fn a_local_shell_tab_says_it_runs_outside_the_server_and_what_it_lacks() {
        let shell = entry("Local shell", None);
        let local = TabRowEntry {
            key: TabRowKey::LocalShell(shell.id),
            ..shell
        };
        assert_eq!(
            tooltip_markup(&local),
            "<b>Local shell</b>\nRuns on this computer, outside the Mimux server and the phone.\n\
             Uploads, path previews, and agent marks need a server session."
        );
    }

    #[test]
    fn the_tooltip_names_the_tab_then_its_program_state_host_and_mark() {
        assert_eq!(tooltip_markup(&entry("alpha", None)), "<b>alpha</b>");
        let everything = TabRowEntry {
            host: Some(HostBadge {
                host: RemoteHost::try_new("laptop".to_owned()).unwrap(),
                offline: true,
            }),
            mark: Some(SessionMark::NeedsOwner),
            stopped: true,
            ..entry("alpha", Some("vim"))
        };
        assert_eq!(
            tooltip_markup(&everything),
            "<b>alpha</b> <span alpha=\"50%\">— vim</span> (stopped)\n\
             Runs on laptop, which is offline\nClaude needs you"
        );
        let bell = TabRowEntry {
            mark: Some(SessionMark::Attention),
            ..entry("alpha", None)
        };
        assert_eq!(tooltip_markup(&bell), "<b>alpha</b>");
    }

    #[test]
    fn the_tooltip_says_when_the_tab_shows_its_scratch() {
        let scratch = TabRowEntry {
            scratch: true,
            host: Some(HostBadge {
                host: RemoteHost::try_new("laptop".to_owned()).unwrap(),
                offline: false,
            }),
            ..entry("alpha", Some("zsh"))
        };
        assert_eq!(
            tooltip_markup(&scratch),
            "<b>alpha</b> <span alpha=\"50%\">— zsh</span>\n\
             Shows the session\u{2019}s scratch; Alt+W switches back\nRuns on laptop"
        );
    }

    #[test]
    fn the_tooltip_escapes_the_names_it_shows() {
        assert_eq!(
            tooltip_markup(&entry("a<b>&c", Some("x < y"))),
            "<b>a&lt;b&gt;&amp;c</b> <span alpha=\"50%\">— x &lt; y</span>"
        );
    }
}
