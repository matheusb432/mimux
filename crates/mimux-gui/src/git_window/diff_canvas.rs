//! Draws the diff document's visible rows: file headers with their fold caret, counts and review
//! mark, and source rows with line numbers, syntax colors and changed text, in the unified or
//! split layout the view's identity names. Scrolls with its own scrollbars, folds files, selects
//! whole rows, and copies the selected source.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use gtk4::{gdk, glib, graphene, pango, prelude::*};
use gtl_wire::viewer::{
    ViewerCodeLine, ViewerCodeSpan, ViewerDiffLayout, ViewerFileStatus, ViewerSplitCell,
    ViewerSplitRow, ViewerSyntaxClass, ViewerUnifiedRow,
};
use mimux_gui::git_viewer::{
    document::{DiffDocument, DocumentRow, WindowDemand},
    labels::file_status_letter,
};

use super::on;

const FONT: &str = "Monospace 10";
/// Extra rows of space below the last file.
const BOTTOM_PADDING_ROWS: u64 = 4;
const GUTTER_PADDING_PX: f64 = 8.0;
const CODE_PADDING_PX: f64 = 8.0;
/// How far from the right edge a click on a file header marks the file reviewed.
const REVIEW_HIT_PX: f64 = 160.0;
/// Rows a wheel step scrolls.
const WHEEL_ROWS: f64 = 3.0;

mod palette {
    pub(super) const BACKGROUND: (f32, f32, f32) = (0.051, 0.067, 0.090);
    pub(super) const HEADER: (f32, f32, f32) = (0.086, 0.106, 0.133);
    pub(super) const HUNK: (f32, f32, f32) = (0.031, 0.039, 0.063);
    pub(super) const ADD_BACKGROUND: (f32, f32, f32, f32) = (0.180, 0.627, 0.263, 0.15);
    #[expect(clippy::approx_constant, reason = "a color channel, not 1/π")]
    pub(super) const DELETE_BACKGROUND: (f32, f32, f32, f32) = (0.973, 0.318, 0.286, 0.15);
    pub(super) const ADD_CHANGED: (f32, f32, f32, f32) = (0.180, 0.627, 0.263, 0.40);
    #[expect(clippy::approx_constant, reason = "a color channel, not 1/π")]
    pub(super) const DELETE_CHANGED: (f32, f32, f32, f32) = (0.973, 0.318, 0.286, 0.40);
    pub(super) const SELECTION: (f32, f32, f32, f32) = (0.345, 0.651, 1.0, 0.22);
    pub(super) const MATCH: (f32, f32, f32, f32) = (0.890, 0.702, 0.255, 0.30);
    pub(super) const TEXT: &str = "#adbac7";
    pub(super) const FAINT: &str = "#768390";
    pub(super) const ADD: &str = "#3fb950";
    pub(super) const DELETE: &str = "#f85149";
    pub(super) const ACCENT: &str = "#58a6ff";
}

fn syntax_color(class: ViewerSyntaxClass) -> &'static str {
    match class {
        ViewerSyntaxClass::Keyword | ViewerSyntaxClass::Operator => "#ff7b72",
        ViewerSyntaxClass::String => "#a5d6ff",
        ViewerSyntaxClass::Comment => "#8b949e",
        ViewerSyntaxClass::Type | ViewerSyntaxClass::Variable => "#ffa657",
        ViewerSyntaxClass::Function => "#d2a8ff",
        ViewerSyntaxClass::Number | ViewerSyntaxClass::Constant => "#79c0ff",
        ViewerSyntaxClass::Tag => "#7ee787",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Context,
    Added,
    Removed,
}

/// What the canvas tells its owner.
pub(super) struct CanvasEvents {
    /// The visible rows need windows the document does not hold.
    pub rows_needed: Box<dyn Fn()>,
    /// The review mark of the file at this index was clicked.
    pub review_clicked: Box<dyn Fn(usize)>,
    /// The file shown at the top of the canvas changed.
    pub top_file_changed: Box<dyn Fn(Option<usize>)>,
}

pub(super) struct DiffCanvas {
    root: gtk4::Grid,
    area: imp_widget::CanvasArea,
    vertical: gtk4::Adjustment,
    horizontal: gtk4::Adjustment,
    horizontal_bar: gtk4::Scrollbar,
    document: RefCell<DiffDocument>,
    layout: Cell<ViewerDiffLayout>,
    row_height: Cell<f64>,
    char_width: Cell<f64>,
    /// The widest line drawn so far in this view, in characters.
    columns_max: Cell<usize>,
    /// The selected rows, from the row the selection started at to the row it reached.
    selection: Cell<Option<(u64, u64)>>,
    /// The document row of the find bar's current match.
    found_row: Cell<Option<u64>>,
    top_file: Cell<Option<usize>>,
    /// A drawn line was wider than any before, so the horizontal extent grows after the frame.
    extent_stale: Cell<bool>,
    events: RefCell<Option<CanvasEvents>>,
}

impl DiffCanvas {
    pub(super) fn new() -> Rc<Self> {
        let area: imp_widget::CanvasArea = glib::Object::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        area.set_focusable(true);
        area.set_can_focus(true);
        area.add_css_class("git-diff-canvas");
        let vertical = gtk4::Adjustment::new(0.0, 0.0, 0.0, 1.0, 1.0, 0.0);
        let horizontal = gtk4::Adjustment::new(0.0, 0.0, 0.0, 1.0, 1.0, 0.0);
        let vscroll = gtk4::Scrollbar::new(gtk4::Orientation::Vertical, Some(&vertical));
        let hscroll = gtk4::Scrollbar::new(gtk4::Orientation::Horizontal, Some(&horizontal));
        let root = gtk4::Grid::new();
        root.attach(&area, 0, 0, 1, 1);
        root.attach(&vscroll, 1, 0, 1, 1);
        root.attach(&hscroll, 0, 1, 1, 1);
        let canvas = Rc::new(Self {
            root,
            area,
            vertical,
            horizontal,
            horizontal_bar: hscroll.clone(),
            document: RefCell::default(),
            layout: Cell::new(ViewerDiffLayout::Unified),
            row_height: Cell::new(18.0),
            char_width: Cell::new(8.0),
            columns_max: Cell::new(0),
            selection: Cell::new(None),
            found_row: Cell::new(None),
            top_file: Cell::new(None),
            extent_stale: Cell::new(false),
            events: RefCell::default(),
        });
        canvas.measure_font();
        canvas.connect();
        canvas
    }

    pub(super) fn widget(&self) -> &gtk4::Grid {
        &self.root
    }

    pub(super) fn set_events(&self, events: CanvasEvents) {
        self.events.replace(Some(events));
    }

    pub(super) fn document(&self) -> std::cell::Ref<'_, DiffDocument> {
        self.document.borrow()
    }

    pub(super) fn document_mut(&self) -> std::cell::RefMut<'_, DiffDocument> {
        self.document.borrow_mut()
    }

    fn measure_font(&self) {
        let context = self.area.pango_context();
        let font = pango::FontDescription::from_string(FONT);
        let metrics = context.metrics(Some(&font), None);
        let scale = f64::from(pango::SCALE);
        let height = f64::from(metrics.height()) / scale;
        self.row_height.set((height + 4.0).round().max(12.0));
        self.char_width
            .set((f64::from(metrics.approximate_digit_width()) / scale).max(4.0));
    }

    fn update_extent_when_idle(self: &Rc<Self>) {
        glib::idle_add_local_once(on(Rc::downgrade(self), |canvas| canvas.update_extent()));
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.area.set_draw(Box::new(move |snapshot, width, height| {
            let Some(canvas) = weak.upgrade() else {
                return;
            };
            canvas.draw(snapshot, width, height);
            if canvas.extent_stale.replace(false) {
                canvas.update_extent_when_idle();
            }
        }));
        let weak = Rc::downgrade(self);
        self.area.set_resized(Box::new(move |_, height| {
            if let Some(canvas) = weak.upgrade() {
                canvas.vertical.set_page_size(f64::from(height));
                canvas.update_extent();
                canvas.scrolled();
            }
        }));
        for adjustment in [&self.vertical, &self.horizontal] {
            let scrolled = on(Rc::downgrade(self), |canvas| canvas.scrolled());
            adjustment.connect_value_changed(move |_| scrolled());
        }
        let scroll = gtk4::EventControllerScroll::new(
            gtk4::EventControllerScrollFlags::BOTH_AXES | gtk4::EventControllerScrollFlags::KINETIC,
        );
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |controller, dx, dy| {
            let Some(canvas) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let step = if controller.unit() == gdk::ScrollUnit::Wheel {
                canvas.row_height.get() * WHEEL_ROWS
            } else {
                1.0
            };
            let shift = controller
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            let (dx, dy) = if shift { (dy, dx) } else { (dx, dy) };
            scroll_by(&canvas.vertical, dy * step);
            scroll_by(&canvas.horizontal, dx * step);
            glib::Propagation::Stop
        });
        self.area.add_controller(scroll);
        let click = gtk4::GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |gesture, _, x, y| {
            if let Some(canvas) = weak.upgrade() {
                let extend = gesture
                    .current_event_state()
                    .contains(gdk::ModifierType::SHIFT_MASK);
                canvas.area.grab_focus();
                canvas.pressed(x, y, extend);
            }
        });
        self.area.add_controller(click);
        let drag = gtk4::GestureDrag::new();
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |gesture, dx, dy| {
            if let Some(canvas) = weak.upgrade()
                && let Some((x, y)) = gesture.start_point()
            {
                canvas.dragged(x + dx, y + dy);
            }
        });
        self.area.add_controller(drag);
        let keys = gtk4::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            weak.upgrade().map_or(glib::Propagation::Proceed, |canvas| {
                canvas.key(key, modifiers)
            })
        });
        self.area.add_controller(keys);
    }

    // View

    /// Shows the document's current view drawn in `layout`, keeping the scroll position when the
    /// view's rows stay.
    pub(super) fn view_changed(&self, layout: ViewerDiffLayout, same_view: bool) {
        self.layout.set(layout);
        if !same_view {
            self.columns_max.set(0);
            self.selection.set(None);
            self.found_row.set(None);
            self.vertical.set_value(0.0);
            self.horizontal.set_value(0.0);
        }
        self.update_extent();
        self.area.queue_draw();
    }

    /// Lays the document out again after a fold or rows arrived.
    pub(super) fn refresh(&self) {
        self.update_extent();
        self.area.queue_draw();
    }

    fn update_extent(&self) {
        let rows = self.document.borrow().row_count() + BOTTOM_PADDING_ROWS;
        #[expect(clippy::cast_precision_loss, reason = "row counts stay far below 2^52")]
        let height = rows as f64 * self.row_height.get();
        self.vertical.set_upper(height);
        self.vertical.set_step_increment(self.row_height.get());
        self.vertical
            .set_page_increment((self.vertical.page_size() - self.row_height.get()).max(1.0));
        let width = f64::from(self.area.width());
        self.horizontal.set_page_size(width);
        #[expect(
            clippy::cast_precision_loss,
            reason = "line widths stay far below 2^52"
        )]
        let content = self.code_start(1) + self.columns_max.get() as f64 * self.char_width.get();
        let content = if self.layout.get() == ViewerDiffLayout::Split {
            content * 2.0
        } else {
            content
        };
        self.horizontal.set_upper(content.max(width));
        self.horizontal_bar.set_visible(content > width);
        if self.vertical.value() > self.vertical.upper() - self.vertical.page_size() {
            self.vertical
                .set_value((self.vertical.upper() - self.vertical.page_size()).max(0.0));
        }
    }

    fn scrolled(&self) {
        self.area.queue_draw();
        let top = self
            .document
            .borrow()
            .locate(self.first_visible_row())
            .map(|(file, _)| file);
        if self.top_file.replace(top) != top
            && let Some(events) = self.events.borrow().as_ref()
        {
            (events.top_file_changed)(top);
        }
        if let Some(events) = self.events.borrow().as_ref() {
            (events.rows_needed)();
        }
    }

    fn first_visible_row(&self) -> u64 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "scroll offsets are positive and bounded"
        )]
        let row = (self.vertical.value() / self.row_height.get()) as u64;
        row
    }

    fn last_visible_row(&self) -> u64 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "scroll offsets are positive and bounded"
        )]
        let row =
            ((self.vertical.value() + self.vertical.page_size()) / self.row_height.get()) as u64;
        row
    }

    /// The windows the visible rows, and a screen beyond them, still need.
    pub(super) fn take_demands(&self) -> Vec<WindowDemand> {
        let first = self.first_visible_row();
        let last = self.last_visible_row();
        let ahead = last.saturating_sub(first);
        self.document
            .borrow_mut()
            .take_demands(first, last + ahead, Instant::now())
    }

    /// Scrolls so `row` sits below the top, as when a file or a match is chosen.
    pub(super) fn scroll_to_row(&self, row: u64, margin_rows: u64) {
        #[expect(clippy::cast_precision_loss, reason = "row counts stay far below 2^52")]
        let y = row.saturating_sub(margin_rows) as f64 * self.row_height.get();
        self.vertical
            .set_value(y.min((self.vertical.upper() - self.vertical.page_size()).max(0.0)));
    }

    pub(super) fn show_file(&self, file: usize) {
        let row = {
            let mut document = self.document.borrow_mut();
            if !document.file_expanded(file) {
                document.set_expanded(file, true);
            }
            document.header_row(file)
        };
        self.refresh();
        if let Some(row) = row {
            self.scroll_to_row(row, 0);
        }
    }

    pub(super) fn show_match(&self, file: usize, row_index: u32) {
        let row = {
            let mut document = self.document.borrow_mut();
            if !document.file_expanded(file) {
                document.set_expanded(file, true);
            }
            document
                .header_row(file)
                .map(|header| header + 1 + u64::from(row_index))
        };
        self.refresh();
        self.found_row.set(row);
        if let Some(row) = row {
            self.scroll_to_row(row, 3);
        }
    }

    pub(super) fn clear_match(&self) {
        self.found_row.set(None);
        self.area.queue_draw();
    }

    pub(super) fn top_file(&self) -> Option<usize> {
        self.top_file.get()
    }

    pub(super) fn focus(&self) {
        self.area.grab_focus();
    }

    // Input

    fn row_at(&self, y: f64) -> u64 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "pointer offsets are positive and bounded"
        )]
        let row = ((y.max(0.0) + self.vertical.value()) / self.row_height.get()) as u64;
        row
    }

    fn pressed(&self, x: f64, y: f64, extend: bool) {
        let row = self.row_at(y);
        let located = self.document.borrow().locate(row);
        match located {
            Some((file, None)) => self.file_header_pressed(file, x),
            Some((_, Some(_))) => {
                let anchor = match (extend, self.selection.get()) {
                    (true, Some((anchor, _))) => anchor,
                    _ => row,
                };
                self.selection.set(Some((anchor, row)));
                self.area.queue_draw();
            }
            None => {
                self.selection.set(None);
                self.area.queue_draw();
            }
        }
    }

    fn dragged(&self, _x: f64, y: f64) {
        if let Some((anchor, _)) = self.selection.get() {
            let row = self
                .row_at(y)
                .min(self.document.borrow().row_count().saturating_sub(1));
            self.selection.set(Some((anchor, row)));
            self.area.queue_draw();
        }
    }

    fn key(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        match key {
            gdk::Key::c | gdk::Key::C if control => {
                self.copy_selection();
                glib::Propagation::Stop
            }
            gdk::Key::a if control => {
                let rows = self.document.borrow().row_count();
                self.selection.set((rows > 0).then(|| (0, rows - 1)));
                self.area.queue_draw();
                glib::Propagation::Stop
            }
            gdk::Key::Up => {
                scroll_by(&self.vertical, -self.row_height.get());
                glib::Propagation::Stop
            }
            gdk::Key::Down => {
                scroll_by(&self.vertical, self.row_height.get());
                glib::Propagation::Stop
            }
            gdk::Key::Page_Up => {
                scroll_by(&self.vertical, -self.vertical.page_increment());
                glib::Propagation::Stop
            }
            gdk::Key::Page_Down | gdk::Key::space => {
                scroll_by(&self.vertical, self.vertical.page_increment());
                glib::Propagation::Stop
            }
            gdk::Key::Home => {
                self.vertical.set_value(0.0);
                glib::Propagation::Stop
            }
            gdk::Key::End => {
                self.vertical.set_value(self.vertical.upper());
                glib::Propagation::Stop
            }
            gdk::Key::Escape if self.selection.get().is_some() => {
                self.selection.set(None);
                self.area.queue_draw();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    }

    fn file_header_pressed(&self, file: usize, x: f64) {
        if x > f64::from(self.area.width()) - REVIEW_HIT_PX {
            if let Some(events) = self.events.borrow().as_ref() {
                (events.review_clicked)(file);
            }
            return;
        }
        let expanded = self.document.borrow().file_expanded(file);
        self.document.borrow_mut().set_expanded(file, !expanded);
        self.refresh();
        self.scrolled();
    }

    /// Copies the selected rows' source text: in the split layout, the newer side of each row,
    /// else its older side.
    fn copy_selection(&self) {
        let Some((anchor, focus)) = self.selection.get() else {
            return;
        };
        let document = self.document.borrow();
        let mut lines = Vec::new();
        for row in anchor.min(focus)..=anchor.max(focus) {
            let text = match document.row(row) {
                Some(DocumentRow::Unified {
                    row:
                        ViewerUnifiedRow::Context(source)
                        | ViewerUnifiedRow::Added(source)
                        | ViewerUnifiedRow::Removed(source),
                    ..
                }) => Some(&source.code.text),
                Some(DocumentRow::Split {
                    row: ViewerSplitRow::Context { code, .. },
                    ..
                }) => Some(&code.text),
                Some(DocumentRow::Split {
                    row: ViewerSplitRow::Pair { old, new },
                    ..
                }) => new.as_ref().or(old.as_ref()).map(|cell| &cell.code.text),
                _ => None,
            };
            lines.extend(text.cloned());
        }
        if lines.is_empty() {
            return;
        }
        let mut text = lines.join("\n");
        text.push('\n');
        self.area.clipboard().set_text(&text);
    }

    // Drawing

    fn gutter_width(&self, digits: u32) -> f64 {
        f64::from(digits.max(3)) * self.char_width.get() + GUTTER_PADDING_PX * 2.0
    }

    fn code_start(&self, digits: u32) -> f64 {
        self.gutter_width(digits) + CODE_PADDING_PX
    }

    fn draw(&self, snapshot: &gtk4::Snapshot, width: i32, height: i32) {
        let (width, height) = (f64::from(width), f64::from(height));
        fill(
            snapshot,
            0.0,
            0.0,
            width,
            height,
            rgba3(palette::BACKGROUND),
        );
        let row_height = self.row_height.get();
        let offset = self.vertical.value();
        let first = self.first_visible_row();
        let last = self.last_visible_row();
        let selection = self
            .selection
            .get()
            .map(|(anchor, focus)| anchor.min(focus)..=anchor.max(focus));
        let document = self.document.borrow();
        #[expect(clippy::cast_precision_loss, reason = "row counts stay far below 2^52")]
        for row in first..=last {
            let Some(item) = document.row(row) else {
                break;
            };
            let y = row as f64 * row_height - offset;
            self.draw_row(snapshot, &document, item, y, width);
            if selection
                .as_ref()
                .is_some_and(|selected| selected.contains(&row))
            {
                fill(
                    snapshot,
                    0.0,
                    y,
                    width,
                    row_height,
                    rgba4(palette::SELECTION),
                );
            }
            if self.found_row.get() == Some(row) {
                fill(snapshot, 0.0, y, width, row_height, rgba4(palette::MATCH));
            }
        }
        // The header of the file at the top stays drawn while its rows scroll beneath it.
        if let Some((file, Some(_))) = document.locate(first)
            && let Some(header) = document.header_row(file)
            && let Some(item) = document.row(header)
        {
            self.draw_row(snapshot, &document, item, 0.0, width);
        }
    }

    fn draw_row(
        &self,
        snapshot: &gtk4::Snapshot,
        document: &DiffDocument,
        row: DocumentRow<'_>,
        y: f64,
        width: f64,
    ) {
        let row_height = self.row_height.get();
        match row {
            DocumentRow::FileHeader {
                summary, expanded, ..
            } => {
                fill(snapshot, 0.0, y, width, row_height, rgba3(palette::HEADER));
                fill(
                    snapshot,
                    0.0,
                    y + row_height - 1.0,
                    width,
                    1.0,
                    rgba4((1.0, 1.0, 1.0, 0.08)),
                );
                let path = summary.path.to_string_lossy();
                let name_color = match summary.status {
                    ViewerFileStatus::Added => palette::ADD,
                    ViewerFileStatus::Deleted => palette::DELETE,
                    ViewerFileStatus::Renamed => palette::ACCENT,
                    ViewerFileStatus::Modified => palette::TEXT,
                };
                let caret = if expanded { "▾" } else { "▸" };
                let markup = format!(
                    "<span foreground='{}'>{caret} {}</span>  <span foreground='{name_color}' weight='bold'>{}</span>  <span foreground='{}'>+{}</span> <span foreground='{}'>−{}</span>",
                    palette::FAINT,
                    file_status_letter(summary.status),
                    glib::markup_escape_text(&path),
                    palette::ADD,
                    summary.added.value(),
                    palette::DELETE,
                    summary.removed.value(),
                );
                self.text_markup(snapshot, &markup, 8.0, y, None);
                if let Some(review) = &summary.review {
                    self.draw_review_mark(snapshot, review.reviewed, y, width);
                }
            }
            DocumentRow::Placeholder { failure, .. } => {
                let text = failure.unwrap_or("Loading diff rows…");
                let markup = format!(
                    "<span foreground='{}'>{}</span>",
                    palette::FAINT,
                    glib::markup_escape_text(text)
                );
                self.text_markup(snapshot, &markup, CODE_PADDING_PX * 2.0, y, None);
            }
            DocumentRow::Unified { file, row } => {
                let digits = document.line_number_digits(file);
                self.draw_unified(snapshot, row, digits, y, width);
            }
            DocumentRow::Split { file, row } => {
                let digits = document.line_number_digits(file);
                self.draw_split(snapshot, row, digits, y, width);
            }
        }
    }

    fn draw_unified(
        &self,
        snapshot: &gtk4::Snapshot,
        row: &ViewerUnifiedRow,
        digits: u32,
        y: f64,
        width: f64,
    ) {
        let row_height = self.row_height.get();
        let (source, tone) = match row {
            ViewerUnifiedRow::Meta(text) => {
                self.plain_row(snapshot, text, y, None);
                return;
            }
            ViewerUnifiedRow::Hunk(text) => {
                fill(snapshot, 0.0, y, width, row_height, rgba3(palette::HUNK));
                self.plain_row(snapshot, text, y, None);
                return;
            }
            ViewerUnifiedRow::Context(source) => (source, Tone::Context),
            ViewerUnifiedRow::Added(source) => (source, Tone::Added),
            ViewerUnifiedRow::Removed(source) => (source, Tone::Removed),
        };
        tone_background(snapshot, tone, 0.0, y, width, row_height);
        let number = match tone {
            Tone::Removed => source.old_line_number,
            Tone::Context | Tone::Added => source.new_line_number,
        };
        self.line_number(snapshot, number, tone, digits, 0.0, y);
        let start = self.code_start(digits);
        self.code(snapshot, &source.code, start, y, width, false, tone);
    }

    fn draw_review_mark(&self, snapshot: &gtk4::Snapshot, reviewed: bool, y: f64, width: f64) {
        let (mark, color) = if reviewed {
            ("✓ Reviewed", palette::ADD)
        } else {
            ("○ Mark reviewed", palette::FAINT)
        };
        let markup = format!("<span foreground='{color}'>{mark}</span>");
        #[expect(clippy::cast_precision_loss, reason = "a label's width in characters")]
        let text_width = mark.chars().count() as f64 * self.char_width.get();
        self.text_markup(
            snapshot,
            &markup,
            width - text_width - CODE_PADDING_PX * 2.0,
            y,
            None,
        );
    }

    fn draw_split(
        &self,
        snapshot: &gtk4::Snapshot,
        row: &ViewerSplitRow,
        digits: u32,
        y: f64,
        width: f64,
    ) {
        let row_height = self.row_height.get();
        let half = (width / 2.0).floor();
        match row {
            ViewerSplitRow::Meta(text) => self.plain_row(snapshot, text, y, None),
            ViewerSplitRow::Hunk(text) => {
                fill(snapshot, 0.0, y, width, row_height, rgba3(palette::HUNK));
                self.plain_row(snapshot, text, y, None);
            }
            ViewerSplitRow::Context {
                old_line_number,
                new_line_number,
                code,
            } => {
                for (x, number) in [(0.0, *old_line_number), (half, *new_line_number)] {
                    self.line_number(snapshot, Some(number), Tone::Context, digits, x, y);
                    self.code(
                        snapshot,
                        code,
                        x + self.code_start(digits),
                        y,
                        x + half,
                        true,
                        Tone::Context,
                    );
                }
            }
            ViewerSplitRow::Pair { old, new } => {
                self.draw_split_pair(snapshot, old.as_ref(), new.as_ref(), digits, y, half);
            }
        }
        fill(
            snapshot,
            half,
            y,
            1.0,
            row_height,
            rgba4((1.0, 1.0, 1.0, 0.08)),
        );
    }

    fn draw_split_pair(
        &self,
        snapshot: &gtk4::Snapshot,
        old: Option<&ViewerSplitCell>,
        new: Option<&ViewerSplitCell>,
        digits: u32,
        y: f64,
        half: f64,
    ) {
        let row_height = self.row_height.get();
        for (x, cell, tone) in [(0.0, old, Tone::Removed), (half, new, Tone::Added)] {
            let Some(cell) = cell else {
                fill(snapshot, x, y, half, row_height, rgba3(palette::HUNK));
                continue;
            };
            tone_background(snapshot, tone, x, y, half, row_height);
            self.line_number(snapshot, Some(cell.line_number), tone, digits, x, y);
            self.code(
                snapshot,
                &cell.code,
                x + self.code_start(digits),
                y,
                x + half,
                true,
                tone,
            );
        }
    }

    fn line_number(
        &self,
        snapshot: &gtk4::Snapshot,
        number: Option<u32>,
        tone: Tone,
        digits: u32,
        x: f64,
        y: f64,
    ) {
        let Some(number) = number else {
            return;
        };
        let color = match tone {
            Tone::Context => palette::FAINT,
            Tone::Added => palette::ADD,
            Tone::Removed => palette::DELETE,
        };
        let text = format!("{number:>width$}", width = digits.max(3) as usize);
        let markup = format!("<span foreground='{color}'>{text}</span>");
        self.text_markup(snapshot, &markup, x + GUTTER_PADDING_PX, y, None);
    }

    fn plain_row(&self, snapshot: &gtk4::Snapshot, text: &str, y: f64, clip_end: Option<f64>) {
        let markup = format!(
            "<span foreground='{}'>{}</span>",
            palette::FAINT,
            glib::markup_escape_text(text)
        );
        self.text_markup(
            snapshot,
            &markup,
            CODE_PADDING_PX - self.horizontal.value(),
            y,
            clip_end,
        );
    }

    /// Draws a line of source at `x`, scrolled with the horizontal adjustment and clipped
    /// between `x` and `clip_end`, colored by its syntax spans, with changed text marked in the
    /// split layout.
    #[expect(clippy::too_many_arguments, reason = "a row's geometry and tone")]
    fn code(
        &self,
        snapshot: &gtk4::Snapshot,
        code: &ViewerCodeLine,
        x: f64,
        y: f64,
        clip_end: f64,
        mark_changes: bool,
        tone: Tone,
    ) {
        let columns = code.text.chars().count();
        if columns > self.columns_max.get() {
            self.columns_max.set(columns);
            self.extent_stale.set(true);
        }
        let layout = self.area.create_pango_layout(Some(&code.text));
        layout.set_font_description(Some(&pango::FontDescription::from_string(FONT)));
        let attributes = pango::AttrList::new();
        if code.omitted_character_count.is_none() {
            for span in &code.spans {
                insert_span_attributes(&attributes, span, mark_changes, tone);
            }
        }
        layout.set_attributes(Some(&attributes));
        let left = x - self.horizontal.value();
        snapshot.save();
        snapshot.push_clip(&rect(x, y, (clip_end - x).max(0.0), self.row_height.get()));
        snapshot.translate(&point(left, y + 2.0));
        let color = gdk::RGBA::parse(palette::TEXT).unwrap_or(gdk::RGBA::WHITE);
        snapshot.append_layout(&layout, &color);
        snapshot.pop();
        snapshot.restore();
        if let Some(omitted) = code.omitted_character_count {
            #[expect(
                clippy::cast_precision_loss,
                reason = "line widths stay far below 2^52"
            )]
            let after = left + columns as f64 * self.char_width.get() + self.char_width.get();
            let markup = format!(
                "<span foreground='{}'>… (+{omitted} characters omitted)</span>",
                palette::FAINT
            );
            self.text_markup(snapshot, &markup, after, y, Some(clip_end));
        }
    }

    fn text_markup(
        &self,
        snapshot: &gtk4::Snapshot,
        markup: &str,
        x: f64,
        y: f64,
        clip_end: Option<f64>,
    ) {
        let layout = self.area.create_pango_layout(None);
        layout.set_font_description(Some(&pango::FontDescription::from_string(FONT)));
        layout.set_markup(markup);
        snapshot.save();
        if let Some(end) = clip_end {
            snapshot.push_clip(&rect(
                x.min(end),
                y,
                (end - x).max(0.0),
                self.row_height.get(),
            ));
        }
        snapshot.translate(&point(x, y + 2.0));
        let color = gdk::RGBA::parse(palette::TEXT).unwrap_or(gdk::RGBA::WHITE);
        snapshot.append_layout(&layout, &color);
        if clip_end.is_some() {
            snapshot.pop();
        }
        snapshot.restore();
    }
}

fn insert_span_attributes(
    attributes: &pango::AttrList,
    span: &ViewerCodeSpan,
    mark_changes: bool,
    tone: Tone,
) {
    let (Ok(start), Ok(end)) = (u32::try_from(span.byte_start), u32::try_from(span.byte_end))
    else {
        return;
    };
    if let Some(class) = span.syntax_class
        && let Ok(color) = pango::Color::parse(syntax_color(class))
    {
        let mut attribute =
            pango::AttrColor::new_foreground(color.red(), color.green(), color.blue());
        attribute.set_start_index(start);
        attribute.set_end_index(end);
        attributes.insert(attribute);
    }
    if mark_changes && span.changed && tone != Tone::Context {
        let (red, green, blue, _) = match tone {
            Tone::Added => palette::ADD_CHANGED,
            _ => palette::DELETE_CHANGED,
        };
        let to16 = |value: f32| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a color channel within 0..=1"
            )]
            let channel = (value * 65535.0) as u16;
            channel
        };
        let mut attribute = pango::AttrColor::new_background(to16(red), to16(green), to16(blue));
        attribute.set_start_index(start);
        attribute.set_end_index(end);
        attributes.insert(attribute);
    }
}

fn scroll_by(adjustment: &gtk4::Adjustment, delta: f64) {
    let maximum = (adjustment.upper() - adjustment.page_size()).max(0.0);
    adjustment.set_value((adjustment.value() + delta).clamp(0.0, maximum));
}

fn tone_background(snapshot: &gtk4::Snapshot, tone: Tone, x: f64, y: f64, width: f64, height: f64) {
    match tone {
        Tone::Added => fill(
            snapshot,
            x,
            y,
            width,
            height,
            rgba4(palette::ADD_BACKGROUND),
        ),
        Tone::Removed => fill(
            snapshot,
            x,
            y,
            width,
            height,
            rgba4(palette::DELETE_BACKGROUND),
        ),
        Tone::Context => {}
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "widget coordinates fit in f32"
)]
fn rect(x: f64, y: f64, width: f64, height: f64) -> graphene::Rect {
    graphene::Rect::new(x as f32, y as f32, width as f32, height as f32)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "widget coordinates fit in f32"
)]
fn point(x: f64, y: f64) -> graphene::Point {
    graphene::Point::new(x as f32, y as f32)
}

fn fill(snapshot: &gtk4::Snapshot, x: f64, y: f64, width: f64, height: f64, color: gdk::RGBA) {
    snapshot.append_color(&color, &rect(x, y, width, height));
}

fn rgba3((red, green, blue): (f32, f32, f32)) -> gdk::RGBA {
    gdk::RGBA::new(red, green, blue, 1.0)
}

fn rgba4((red, green, blue, alpha): (f32, f32, f32, f32)) -> gdk::RGBA {
    gdk::RGBA::new(red, green, blue, alpha)
}

mod imp_widget {
    use std::cell::RefCell;

    use gtk4::{glib, prelude::*, subclass::prelude::*};

    type Draw = Box<dyn Fn(&gtk4::Snapshot, i32, i32)>;
    type Resized = Box<dyn Fn(i32, i32)>;

    glib::wrapper! {
        /// A widget that hands its snapshots and sizes to closures.
        pub(super) struct CanvasArea(ObjectSubclass<imp::CanvasArea>)
            @extends gtk4::Widget,
            @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl CanvasArea {
        pub(super) fn set_draw(&self, draw: Draw) {
            self.imp().draw.replace(Some(draw));
        }

        pub(super) fn set_resized(&self, resized: Resized) {
            self.imp().resized.replace(Some(resized));
        }

        fn draw_clipped(&self, snapshot: &gtk4::Snapshot) {
            if let Some(draw) = self.imp().draw.borrow().as_ref() {
                snapshot.push_clip(&super::rect(
                    0.0,
                    0.0,
                    f64::from(self.width()),
                    f64::from(self.height()),
                ));
                draw(snapshot, self.width(), self.height());
                snapshot.pop();
            }
        }

        fn report_size(&self, width: i32, height: i32) {
            if let Some(resized) = self.imp().resized.borrow().as_ref() {
                resized(width, height);
            }
        }
    }

    mod imp {
        use gtk4::{glib, subclass::prelude::*};

        use super::{Draw, RefCell, Resized};

        #[derive(Default)]
        pub(in super::super) struct CanvasArea {
            pub(super) draw: RefCell<Option<Draw>>,
            pub(super) resized: RefCell<Option<Resized>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for CanvasArea {
            const NAME: &'static str = "MimuxGitDiffCanvas";
            type Type = super::CanvasArea;
            type ParentType = gtk4::Widget;
        }

        impl ObjectImpl for CanvasArea {}

        impl WidgetImpl for CanvasArea {
            fn snapshot(&self, snapshot: &gtk4::Snapshot) {
                self.obj().draw_clipped(snapshot);
            }

            fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
                self.parent_size_allocate(width, height, baseline);
                self.obj().report_size(width, height);
            }
        }
    }
}
