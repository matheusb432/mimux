//! The Mimux-owned tab row: one tab per session tab, a project-colored underline running beneath
//! each run of one project's neighboring tabs, an optional notice, an upload's status, then the
//! new-tab button.
//!
//! Every tab draws its own share of its run's underline, including the gap to a neighbor in the
//! same run, so runs join without a widget spanning them. Tabs share the row's width equally down
//! to their minimum, the room of the attention dot and the shown tab's close button, then scroll
//! instead of widening the window; [`tab_fit`] decides what a narrow tab drops. Tabs are reused by
//! id and update only when their entry or host monogram changed.

mod tab_content;
mod tab_fit;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    f64::consts::PI,
    rc::Rc,
};

use gtk4::{cairo, glib, prelude::*};
use mimux_gui::window_shell::{
    host_monogram::{HostMonogram, HostMonograms},
    row::{HostBadge, ProjectRun, TabRowEntry},
    tabs::NativeTabId,
    uploads::UploadStatusView,
};
use mimux_models::rgb_color::RgbColor;

use self::tab_content::{TabChildren, TabContent};
use crate::{
    project_icon::ProjectIconImage,
    tab_actions::TabAction,
    upload_feedback::UploadStatus,
    widget_parts::{HostMarker, MarkedMachine, set_class},
};

/// Space between neighboring tabs of one project.
const TAB_GAP_PX: i32 = 3;
/// Space after a run's last tab.
const RUN_GAP_PX: i32 = 10;
/// How far a run's underline stops short of its outer tabs' edges.
const UNDERLINE_INSET_PX: f64 = 4.0;
const UNDERLINE_HEIGHT_PX: i32 = 3;
const UNDERLINE_SPACING_PX: i32 = 2;
const UNDERLINE_ALPHA: f64 = 0.9;
const NOTICE_WIDTH_CHARS_MAX: i32 = 28;
/// The PWA's tabs draw their project icon this size.
const TAB_ICON_PX: i32 = 15;
const PRIMARY_BUTTON: u32 = 1;
const MIDDLE_BUTTON: u32 = 2;

pub(crate) struct TabRow {
    row: gtk4::Box,
    viewport: gtk4::Viewport,
    tabs: gtk4::Box,
    notice: gtk4::Label,
    upload: UploadStatus,
    shown: RefCell<Vec<Tab>>,
    selected_shown: Cell<Option<NativeTabId>>,
}

impl TabRow {
    pub(crate) fn new() -> Self {
        // Equal widths across runs, as the mockup's tabs grow from a zero basis.
        let tabs = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .homogeneous(true)
            .hexpand(true)
            .build();
        let viewport = gtk4::Viewport::builder().child(&tabs).build();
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
            .margin_bottom(UNDERLINE_SPACING_PX + UNDERLINE_HEIGHT_PX)
            .css_classes(["tab-row-notice"])
            .visible(false)
            .build();
        let upload = UploadStatus::new(UNDERLINE_SPACING_PX + UNDERLINE_HEIGHT_PX);
        let new_tab = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .action_name(TabAction::New.detailed())
            .tooltip_text("New tab")
            .valign(gtk4::Align::Center)
            .margin_bottom(UNDERLINE_SPACING_PX + UNDERLINE_HEIGHT_PX)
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
            viewport,
            tabs,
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

    /// Shows `entries` in order, reusing the tabs of ids already shown, and scrolls a newly
    /// selected tab into view.
    pub(crate) fn show(&self, entries: &[TabRowEntry], monograms: &HostMonograms) {
        let mut shown = self.shown.borrow_mut();
        let mut previous: HashMap<NativeTabId, Tab> =
            shown.drain(..).map(|tab| (tab.id, tab)).collect();
        let mut sibling: Option<gtk4::Widget> = None;
        for entry in entries {
            let tab = previous.remove(&entry.id).unwrap_or_else(|| {
                let tab = Tab::new(entry.id);
                self.tabs.append(&tab.slot);
                tab
            });
            tab.show(entry, monograms);
            self.tabs.reorder_child_after(&tab.slot, sibling.as_ref());
            sibling = Some(tab.slot.clone().upcast());
            shown.push(tab);
        }
        for tab in previous.into_values() {
            self.tabs.remove(&tab.slot);
        }
        let selected = entries
            .iter()
            .find(|entry| entry.selected)
            .map(|entry| entry.id);
        if self.selected_shown.replace(selected) != selected
            && let Some(tab) = shown.iter().find(|tab| Some(tab.id) == selected)
        {
            self.viewport.scroll_to(&tab.slot, None);
        }
    }
}

/// A run's underline beneath one tab and the gap after it.
#[derive(Clone, Copy, PartialEq)]
struct Underline {
    rgb: [u8; 3],
    run: ProjectRun,
    gap_px: i32,
}

struct Tab {
    id: NativeTabId,
    slot: gtk4::Box,
    content: TabContent,
    attention: gtk4::Box,
    icon: ProjectIconImage,
    name: gtk4::Label,
    program: gtk4::Label,
    host: HostMarker,
    close: gtk4::Button,
    underline: gtk4::DrawingArea,
    underline_shown: Rc<Cell<Option<Underline>>>,
    /// The entry and host monogram last shown.
    shown: RefCell<Option<(TabRowEntry, Option<HostMonogram>)>>,
}

impl Tab {
    fn new(id: NativeTabId) -> Self {
        let target = id.get().to_variant();
        let attention = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["attention-dot"])
            .visible(false)
            .build();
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
            attention: attention.clone().upcast(),
            icon: icon.widget().clone().upcast(),
            name: name.clone(),
            program: program.clone(),
            host: host.widget().clone().upcast(),
            close: close.clone().upcast(),
        });
        content.add_css_class("tab");
        content.add_controller(click_gesture(id));
        let underline_shown = Rc::new(Cell::new(None));
        let underline = gtk4::DrawingArea::builder()
            .content_height(UNDERLINE_HEIGHT_PX)
            .build();
        let drawn = Rc::clone(&underline_shown);
        underline.set_draw_func(move |_, context, width, height| {
            if let Some(underline) = drawn.get() {
                draw_underline(context, underline, f64::from(width), f64::from(height));
            }
        });
        let slot = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(UNDERLINE_SPACING_PX)
            .build();
        slot.append(&content);
        slot.append(&underline);
        Self {
            id,
            slot,
            content,
            attention,
            icon,
            name,
            program,
            host,
            close,
            underline,
            underline_shown,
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
        self.attention.set_visible(entry.attention);
        self.show_host(entry.host.as_ref(), monograms);
        set_class(&self.content, "selected", entry.selected);
        set_class(&self.content, "stopped", entry.stopped);
        self.content
            .set_tooltip_markup(Some(&tooltip_markup(entry)));
        self.close.set_visible(entry.selected);
        let gap_px = if entry.run.ends {
            RUN_GAP_PX
        } else {
            TAB_GAP_PX
        };
        self.content.set_margin_end(gap_px);
        let underline = entry.project.as_ref().map(|project| Underline {
            rgb: RgbColor::from(project.appearance.color()).components(),
            run: entry.run,
            gap_px,
        });
        if self.underline_shown.replace(underline) != underline {
            self.underline.queue_draw();
        }
        self.shown.replace(Some((entry.clone(), monogram)));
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
    format!(
        "<b>{}</b>{program}{stopped}{host}",
        glib::markup_escape_text(&label.primary)
    )
}

/// Rounds only the ends of a run, so neighboring tabs' shares join into one bar.
fn draw_underline(context: &cairo::Context, underline: Underline, width: f64, height: f64) {
    let run = underline.run;
    let start = if run.starts { UNDERLINE_INSET_PX } else { 0.0 };
    let end = if run.ends {
        width - f64::from(underline.gap_px) - UNDERLINE_INSET_PX
    } else {
        width
    };
    let radius = height / 2.0;
    if end - start < 2.0 * radius {
        return;
    }
    let [red, green, blue] = underline.rgb;
    context.set_source_rgba(
        f64::from(red) / 255.0,
        f64::from(green) / 255.0,
        f64::from(blue) / 255.0,
        UNDERLINE_ALPHA,
    );
    context.new_path();
    if run.starts {
        context.arc(start + radius, radius, radius, PI / 2.0, 3.0 * PI / 2.0);
    } else {
        context.move_to(start, height);
        context.line_to(start, 0.0);
    }
    if run.ends {
        context.arc(end - radius, radius, radius, -PI / 2.0, PI / 2.0);
    } else {
        context.line_to(end, 0.0);
        context.line_to(end, height);
    }
    context.close_path();
    if let Err(error) = context.fill() {
        eprintln!("drawing a tab underline: {error}");
    }
}
