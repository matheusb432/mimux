//! The Mimux-owned tab row: one tab per session tab, a project-colored underline running beneath
//! each run of one project's neighboring tabs, then the new-tab button.
//!
//! Every tab draws its own share of its run's underline, including the gap to a neighbor in the
//! same run, so runs join without a widget spanning them. Tabs share the row's width equally down
//! to their minimum, then scroll instead of widening the window. Tabs are reused by id and update
//! only when their entry changed.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    f64::consts::PI,
    rc::Rc,
};

use gtk4::{cairo, prelude::*};
use mimux_gui::window_shell::{
    row::{HostBadge, ProjectRun, TabRowEntry},
    tabs::NativeTabId,
};
use mimux_models::rgb_color::RgbColor;

use crate::{
    tab_actions::TabAction,
    widget_parts::{BadgeMachine, MachineBadge, set_class},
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
const CONTENT_SPACING_PX: i32 = 7;
const PRIMARY_BUTTON: u32 = 1;
const MIDDLE_BUTTON: u32 = 2;

pub(crate) struct TabRow {
    row: gtk4::Box,
    viewport: gtk4::Viewport,
    tabs: gtk4::Box,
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
        row.append(&new_tab);
        Self {
            row,
            viewport,
            tabs,
            shown: RefCell::default(),
            selected_shown: Cell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.row
    }

    /// Shows `entries` in order, reusing the tabs of ids already shown, and scrolls a newly
    /// selected tab into view.
    pub(crate) fn show(&self, entries: &[TabRowEntry]) {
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
            tab.show(entry);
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
    content: gtk4::Box,
    attention: gtk4::Box,
    name: gtk4::Label,
    program: gtk4::Label,
    host: MachineBadge,
    close: gtk4::Button,
    underline: gtk4::DrawingArea,
    underline_shown: Rc<Cell<Option<Underline>>>,
    entry: RefCell<Option<TabRowEntry>>,
}

impl Tab {
    fn new(id: NativeTabId) -> Self {
        let target = id.get().to_variant();
        let attention = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["attention-dot"])
            .visible(false)
            .build();
        let name = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["tab-name"])
            .build();
        let program = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["tab-program"])
            .build();
        let host = MachineBadge::new();
        host.widget().set_visible(false);
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close tab")
            .valign(gtk4::Align::Center)
            .action_name(TabAction::Close.detailed())
            .css_classes(["flat", "circular", "tab-close"])
            .visible(false)
            .build();
        close.set_action_target_value(Some(&target));
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(CONTENT_SPACING_PX)
            .css_classes(["tab"])
            .build();
        for child in [
            attention.upcast_ref::<gtk4::Widget>(),
            name.upcast_ref(),
            program.upcast_ref(),
            host.widget().upcast_ref(),
            close.upcast_ref(),
        ] {
            content.append(child);
        }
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
            name,
            program,
            host,
            close,
            underline,
            underline_shown,
            entry: RefCell::new(None),
        }
    }

    fn show(&self, entry: &TabRowEntry) {
        if self.entry.borrow().as_ref() == Some(entry) {
            return;
        }
        self.name.set_label(&entry.label.primary);
        self.program
            .set_label(entry.label.program.as_deref().unwrap_or_default());
        self.attention.set_visible(entry.attention);
        self.show_host(entry.host.as_ref());
        set_class(&self.content, "selected", entry.selected);
        set_class(&self.content, "stopped", entry.stopped);
        self.content.set_tooltip_text(Some(&tooltip(entry)));
        self.close.set_visible(entry.selected);
        let gap_px = if entry.run.ends {
            RUN_GAP_PX
        } else {
            TAB_GAP_PX
        };
        self.content.set_margin_end(gap_px);
        let underline = entry.project.as_ref().map(|project| Underline {
            rgb: RgbColor::from(project.color).components(),
            run: entry.run,
            gap_px,
        });
        if self.underline_shown.replace(underline) != underline {
            self.underline.queue_draw();
        }
        self.entry.replace(Some(entry.clone()));
    }

    fn show_host(&self, badge: Option<&HostBadge>) {
        let Some(badge) = badge else {
            self.host.widget().set_visible(false);
            return;
        };
        self.host.show(BadgeMachine::Remote {
            host: badge.host.as_ref(),
            offline: badge.offline,
        });
        self.host.widget().set_visible(true);
    }
}

/// A primary press selects the tab and a middle press closes it.
fn click_gesture(id: NativeTabId) -> gtk4::GestureClick {
    let gesture = gtk4::GestureClick::builder().button(0).build();
    gesture.connect_pressed(move |gesture, _, _, _| {
        let action = match gesture.current_button() {
            PRIMARY_BUTTON => TabAction::Select,
            MIDDLE_BUTTON => TabAction::Close,
            _ => return,
        };
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let Some(widget) = gesture.widget()
            && let Err(error) =
                widget.activate_action(action.detailed(), Some(&id.get().to_variant()))
        {
            eprintln!("activating {}: {error}", action.detailed());
        }
    });
    gesture
}

fn tooltip(entry: &TabRowEntry) -> String {
    let label = &entry.label;
    let mut tooltip = match &label.program {
        Some(program) => format!("{} — {program}", label.primary),
        None => label.primary.clone(),
    };
    if entry.stopped {
        tooltip.push_str(" (stopped)");
    }
    tooltip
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
