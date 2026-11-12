//! The sidebar's foot, after the MUX-0325 and MUX-0330 picks: each Claude and Codex account's
//! lead window as its tagged share and a meter on one line, and both windows with their resets in
//! a panel beside the sidebar. Both update in place.

use std::{
    cell::{Cell, RefCell},
    f64::consts::FRAC_PI_2,
    rc::Rc,
};

use gtk4::prelude::*;
use mimux_gui::window_shell::agents::usage::{
    UsageAccountState, UsageAccountView, UsageView, UsageWindowView,
};
use mimux_models::agents::AgentHarness;

use super::beside_sidebar;
use crate::{
    harness_icon::harness_icon,
    overlay_layer::{OverlayLayer, OverlayPanel},
    widget_parts::set_class,
};

const USAGE_MARK_PX: i32 = 12;
const USAGE_COLUMNS: usize = 2;
const USAGE_PERCENT_MID: u8 = 65;
const USAGE_PERCENT_HIGH: u8 = 85;
/// The classes [`usage_class`] chooses among.
pub(super) const USAGE_CLASSES: [&str; 3] = ["usage-low", "usage-mid", "usage-high"];
const USAGE_METER_WIDTH_MIN_PX: i32 = 50;
const METER_HEIGHT_PX: i32 = 3;
const METER_TROUGH_ALPHA: f64 = 0.09;

/// The sidebar's foot: each account's lead window as its tagged share and a meter, which together
/// open both windows and their resets beside the sidebar.
pub(super) struct UsageLine {
    pub(super) root: gtk4::Button,
    accounts: gtk4::Grid,
    /// Updated in place, so a refresh keeps the tooltip under the pointer.
    items: RefCell<Vec<UsageItem>>,
    pub(super) details: UsageDetails,
    shown: RefCell<Option<UsageView>>,
}

impl UsageLine {
    pub(super) fn new(layer: &OverlayLayer) -> Self {
        let accounts = gtk4::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(14)
            .row_spacing(8)
            .hexpand(true)
            .build();
        let details = UsageDetails::new(layer);
        let root = gtk4::Button::builder()
            .child(&accounts)
            .visible(false)
            .css_classes(["usage"])
            .build();
        let panel = details.panel.clone();
        root.connect_clicked(move |root| {
            if let Some(anchor) = beside_sidebar(root) {
                panel.open(anchor.toggled_by(root));
            }
        });
        Self {
            root,
            accounts,
            items: RefCell::default(),
            details,
            shown: RefCell::default(),
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Button {
        &self.root
    }

    pub(super) fn show(&self, usage: &UsageView) {
        if self.shown.borrow().as_ref() == Some(usage) {
            return;
        }
        self.root.set_visible(!usage.accounts.is_empty());
        let mut items = self.items.borrow_mut();
        let same_accounts = items.len() == usage.accounts.len()
            && items
                .iter()
                .zip(&usage.accounts)
                .all(|(item, account)| item.harness == account.harness);
        if !same_accounts {
            while let Some(child) = self.accounts.first_child() {
                self.accounts.remove(&child);
            }
            *items = usage
                .accounts
                .iter()
                .map(|account| UsageItem::new(account.harness))
                .collect();
            for (index, item) in items.iter().enumerate() {
                let (column, row) = (index % USAGE_COLUMNS, index / USAGE_COLUMNS);
                self.accounts.attach(
                    &item.root,
                    i32::try_from(column).unwrap_or_default(),
                    i32::try_from(row).unwrap_or_default(),
                    1,
                    1,
                );
            }
        }
        for (item, account) in items.iter().zip(&usage.accounts) {
            item.show(account);
        }
        self.details.show(&usage.accounts);
        self.shown.replace(Some(usage.clone()));
    }

    pub(super) fn close_details(&self) {
        self.details.panel.close();
    }
}

/// An account on the usage line: its maker's mark, its name, the 5-hour share faint when it sits
/// beside the week, the lead window's tagged share, and that window's meter.
struct UsageItem {
    root: gtk4::Box,
    harness: AgentHarness,
    name: gtk4::Label,
    /// A dot while the account has no usage to show.
    problem: gtk4::Box,
    beside: UsageFigure,
    lead: UsageFigure,
    meter: UsageMeter,
}

impl UsageItem {
    fn new(harness: AgentHarness) -> Self {
        let name = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["usage-name"])
            .build();
        let problem = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["usage-problem"])
            .build();
        let beside = UsageFigure::new();
        beside.root.add_css_class("usage-beside");
        let lead = UsageFigure::new();
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(5)
            .build();
        top.append(&harness_icon(harness, USAGE_MARK_PX));
        top.append(&name);
        top.append(&problem);
        top.append(&beside.root);
        top.append(&lead.root);
        let meter = UsageMeter::new();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(5)
            .css_classes(["usage-item"])
            .build();
        root.append(&top);
        root.append(&meter.area);
        Self {
            root,
            harness,
            name,
            problem,
            beside,
            lead,
            meter,
        }
    }

    fn show(&self, account: &UsageAccountView) {
        let (lead, beside, tooltip, percent) = match &account.usage {
            UsageAccountState::Unavailable(reason) => {
                (UsageFigureShown::Hidden, None, (*reason).to_owned(), None)
            }
            UsageAccountState::Pending => (
                UsageFigureShown::Pending,
                None,
                "Waiting for this account's usage".to_owned(),
                None,
            ),
            UsageAccountState::Sampled {
                lead,
                beside,
                five_hour,
                seven_day,
            } => {
                let windows: Vec<String> = [("5 hours", five_hour), ("Week", seven_day)]
                    .into_iter()
                    .filter_map(|(kind, window)| Some(window_summary(kind, window.as_ref()?)))
                    .collect();
                (
                    lead.as_ref()
                        .map_or(UsageFigureShown::Hidden, UsageFigureShown::Window),
                    beside.as_ref(),
                    windows.join("\n"),
                    lead.as_ref().map(|window| window.percent),
                )
            }
        };
        self.name
            .set_label(account.name.as_deref().unwrap_or("Usage"));
        self.problem
            .set_visible(matches!(account.usage, UsageAccountState::Unavailable(_)));
        self.beside
            .show(beside.map_or(UsageFigureShown::Hidden, UsageFigureShown::Window));
        self.lead.show(lead);
        self.meter.show(percent);
        self.root.set_tooltip_text(Some(&tooltip));
    }
}

/// A window's share after its kind, such as `5h 15%`.
struct UsageFigure {
    root: gtk4::Box,
    kind: gtk4::Label,
    share: gtk4::Label,
    shown: Cell<Option<UsageFigureState>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum UsageFigureState {
    Hidden,
    Pending,
    Window { kind: &'static str, percent: u8 },
}

#[derive(Clone, Copy)]
enum UsageFigureShown<'a> {
    Hidden,
    /// An ellipsis while the first sample is on its way.
    Pending,
    Window(&'a UsageWindowView),
}

impl UsageFigure {
    fn new() -> Self {
        let kind = gtk4::Label::builder().css_classes(["usage-kind"]).build();
        let share = gtk4::Label::new(None);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(3)
            .visible(false)
            .build();
        root.append(&kind);
        root.append(&share);
        Self {
            root,
            kind,
            share,
            shown: Cell::default(),
        }
    }

    fn show(&self, shown: UsageFigureShown<'_>) {
        let state = match shown {
            UsageFigureShown::Hidden => UsageFigureState::Hidden,
            UsageFigureShown::Pending => UsageFigureState::Pending,
            UsageFigureShown::Window(window) => UsageFigureState::Window {
                kind: window.kind,
                percent: window.percent,
            },
        };
        if self.shown.replace(Some(state)) == Some(state) {
            return;
        }
        match shown {
            UsageFigureShown::Hidden => self.root.set_visible(false),
            UsageFigureShown::Pending => {
                self.kind.set_visible(false);
                self.share.set_label("…");
                self.share.set_css_classes(&["usage-reset"]);
                self.root.set_visible(true);
            }
            UsageFigureShown::Window(window) => {
                self.kind.set_label(window.kind);
                self.kind.set_visible(true);
                self.share.set_label(&format!("{}%", window.percent));
                self.share
                    .set_css_classes(&["usage-percent", usage_class(window.percent)]);
                self.root.set_visible(true);
            }
        }
    }
}

/// Such as `5 hours: 64%, resets in 1h 52m`.
fn window_summary(kind: &str, window: &UsageWindowView) -> String {
    match &window.resets_in {
        Some(resets_in) => format!("{kind}: {}%, resets in {resets_in}", window.percent),
        None => format!("{kind}: {}%", window.percent),
    }
}

pub(super) const fn usage_class(percent: u8) -> &'static str {
    if percent >= USAGE_PERCENT_HIGH {
        "usage-high"
    } else if percent >= USAGE_PERCENT_MID {
        "usage-mid"
    } else {
        "usage-low"
    }
}

/// The panel beside the sidebar with a row per account under a 5 hours and a Week column, each
/// cell a meter, the share, and when the window resets, or why the account has none. Rows update
/// in place, so a refresh keeps a selection and the tooltip under the pointer.
pub(super) struct UsageDetails {
    pub(super) panel: OverlayPanel,
    grid: gtk4::Grid,
    rows: RefCell<Vec<UsageDetailsRow>>,
}

impl UsageDetails {
    fn new(layer: &OverlayLayer) -> Self {
        let grid = gtk4::Grid::builder()
            .column_spacing(14)
            .row_spacing(8)
            .css_classes(["usage-rows"])
            .build();
        grid.attach(&details_label("5 hours", "usage-heading"), 1, 0, 1, 1);
        grid.attach(&details_label("Week", "usage-heading"), 2, 0, 1, 1);
        let panel = OverlayPanel::new(layer, &["usage-details"]);
        panel.append(&grid);
        Self {
            panel,
            grid,
            rows: RefCell::default(),
        }
    }

    fn show(&self, accounts: &[UsageAccountView]) {
        let mut rows = self.rows.borrow_mut();
        let same_shape = rows.len() == accounts.len()
            && rows
                .iter()
                .zip(accounts)
                .all(|(row, account)| row.shape == UsageDetailsShape::of(account));
        if !same_shape {
            for widget in rows.drain(..).flat_map(|row| row.attached) {
                self.grid.remove(&widget);
            }
            *rows = (1..)
                .zip(accounts)
                .map(|(line, account)| UsageDetailsRow::new(&self.grid, line, account))
                .collect();
        }
        for (row, account) in rows.iter().zip(accounts) {
            row.show(account);
        }
    }
}

/// What an account's details row holds, which its widgets keep while it stays the same.
#[derive(Clone, Copy, Eq, PartialEq)]
struct UsageDetailsShape {
    harness: AgentHarness,
    named: bool,
    usage: UsageDetailsUsage,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum UsageDetailsUsage {
    Pending,
    Unavailable,
    /// Whether the 5-hour and weekly windows report a share.
    Sampled([bool; 2]),
}

impl UsageDetailsShape {
    fn of(account: &UsageAccountView) -> Self {
        Self {
            harness: account.harness,
            named: account.name.is_some(),
            usage: match &account.usage {
                UsageAccountState::Pending => UsageDetailsUsage::Pending,
                UsageAccountState::Unavailable(_) => UsageDetailsUsage::Unavailable,
                UsageAccountState::Sampled {
                    five_hour,
                    seven_day,
                    ..
                } => UsageDetailsUsage::Sampled([five_hour.is_some(), seven_day.is_some()]),
            },
        }
    }
}

/// One account's row of the details.
struct UsageDetailsRow {
    shape: UsageDetailsShape,
    name: Option<gtk4::Label>,
    /// Why the account has no usage to show, while it has none.
    reason: Option<gtk4::Label>,
    /// The 5-hour and weekly cells that report a share.
    windows: [Option<UsageDetailsWindow>; 2],
    /// Every widget the row put on the grid.
    attached: Vec<gtk4::Widget>,
}

impl UsageDetailsRow {
    /// The row for `account`, on the grid's `line`.
    fn new(grid: &gtk4::Grid, line: i32, account: &UsageAccountView) -> Self {
        let shape = UsageDetailsShape::of(account);
        let mut attached = Vec::new();
        let mut attach = |widget: gtk4::Widget, column, width| {
            grid.attach(&widget, column, line, width, 1);
            attached.push(widget);
        };
        let name_line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .valign(gtk4::Align::Start)
            .build();
        name_line.append(&harness_icon(account.harness, USAGE_MARK_PX));
        let name = shape.named.then(|| details_label("", "usage-name"));
        if let Some(name) = &name {
            name_line.append(name);
        }
        attach(name_line.upcast(), 0, 1);
        let mut reason = None;
        let mut windows = [None, None];
        match shape.usage {
            UsageDetailsUsage::Pending => {
                attach(
                    details_label("Waiting for usage", "usage-reason").upcast(),
                    1,
                    2,
                );
            }
            UsageDetailsUsage::Unavailable => {
                let reason_line = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Horizontal)
                    .spacing(6)
                    .build();
                reason_line.append(
                    &gtk4::Box::builder()
                        .valign(gtk4::Align::Center)
                        .css_classes(["usage-problem"])
                        .build(),
                );
                let label = details_label("", "usage-reason");
                label.set_wrap(true);
                reason_line.append(&label);
                reason = Some(label);
                attach(reason_line.upcast(), 1, 2);
            }
            UsageDetailsUsage::Sampled(reported) => {
                windows = reported.map(|reported| reported.then(UsageDetailsWindow::new));
                for (column, window) in (1..).zip(&windows) {
                    let cell = window.as_ref().map_or_else(
                        || details_label("No limit", "usage-reset").upcast(),
                        |window| window.root.clone().upcast(),
                    );
                    attach(cell, column, 1);
                }
            }
        }
        Self {
            shape,
            name,
            reason,
            windows,
            attached,
        }
    }

    /// Shows `account`, whose shape the row has.
    fn show(&self, account: &UsageAccountView) {
        if let (Some(label), Some(name)) = (&self.name, &account.name) {
            label.set_label(name);
        }
        match &account.usage {
            UsageAccountState::Unavailable(reason) => {
                if let Some(label) = &self.reason {
                    label.set_label(reason);
                }
            }
            UsageAccountState::Sampled {
                five_hour,
                seven_day,
                ..
            } => {
                let shown = self.windows.iter().zip([five_hour, seven_day]);
                for (cell, window) in
                    shown.filter_map(|(cell, window)| Some((cell.as_ref()?, window.as_ref()?)))
                {
                    cell.show(window);
                }
            }
            UsageAccountState::Pending => {}
        }
    }
}

/// A window's meter and share above when it resets.
struct UsageDetailsWindow {
    root: gtk4::Box,
    meter: UsageMeter,
    percent: gtk4::Label,
    reset: gtk4::Label,
}

impl UsageDetailsWindow {
    fn new() -> Self {
        let meter = UsageMeter::new();
        let percent = gtk4::Label::builder()
            .selectable(true)
            .css_classes(["usage-percent"])
            .build();
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(7)
            .build();
        top.append(&meter.area);
        top.append(&percent);
        let reset = details_label("", "usage-reset");
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .build();
        root.append(&top);
        root.append(&reset);
        Self {
            root,
            meter,
            percent,
            reset,
        }
    }

    fn show(&self, window: &UsageWindowView) {
        self.meter.show(Some(window.percent));
        self.percent.set_label(&format!("{}%", window.percent));
        let shown_class = usage_class(window.percent);
        for class in USAGE_CLASSES {
            set_class(&self.percent, class, class == shown_class);
        }
        self.reset.set_label(
            &window
                .resets_in
                .as_ref()
                .map(|resets_in| format!("resets in {resets_in}"))
                .unwrap_or_default(),
        );
        self.reset.set_visible(window.resets_in.is_some());
    }
}

/// A line of the details, which the owner can select to copy.
fn details_label(text: &str, class: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .selectable(true)
        .css_classes([class])
        .build()
}

/// A rounded bar filled to a window's share in its usage color; empty without a share.
struct UsageMeter {
    area: gtk4::DrawingArea,
    share: Rc<Cell<f64>>,
    percent: Cell<Option<u8>>,
}

impl UsageMeter {
    fn new() -> Self {
        let area = gtk4::DrawingArea::builder()
            .content_width(USAGE_METER_WIDTH_MIN_PX)
            .content_height(METER_HEIGHT_PX)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .css_classes(["usage-meter"])
            .build();
        let share: Rc<Cell<f64>> = Rc::default();
        let drawn = Rc::clone(&share);
        area.set_draw_func(move |area, context, width, height| {
            let (width, height) = (f64::from(width), f64::from(height));
            let color = area.color();
            context.set_source_rgba(1.0, 1.0, 1.0, METER_TROUGH_ALPHA);
            rounded_bar(context, width, height);
            report_draw(context.fill());
            let share = drawn.get();
            if share > 0.0 {
                context.set_source_rgba(
                    f64::from(color.red()),
                    f64::from(color.green()),
                    f64::from(color.blue()),
                    f64::from(color.alpha()),
                );
                rounded_bar(context, (width * share).max(height), height);
                report_draw(context.fill());
            }
        });
        Self {
            area,
            share,
            percent: Cell::default(),
        }
    }

    fn show(&self, percent: Option<u8>) {
        if self.percent.replace(percent) == percent {
            return;
        }
        for class in USAGE_CLASSES {
            self.area.remove_css_class(class);
        }
        if let Some(percent) = percent {
            self.area.add_css_class(usage_class(percent));
        }
        self.share
            .set(f64::from(percent.unwrap_or_default().min(100)) / 100.0);
        self.area.queue_draw();
    }
}

fn rounded_bar(context: &gtk4::cairo::Context, width: f64, height: f64) {
    let radius = height / 2.0;
    context.new_sub_path();
    context.arc(width - radius, radius, radius, -FRAC_PI_2, FRAC_PI_2);
    context.arc(radius, radius, radius, FRAC_PI_2, 3.0 * FRAC_PI_2);
    context.close_path();
}

fn report_draw(result: Result<(), gtk4::cairo::Error>) {
    if let Err(error) = result {
        eprintln!("drawing the Agents sidebar: {error}");
    }
}
