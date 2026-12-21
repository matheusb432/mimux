//! The task picker over the session window's stage: the palette's card, wider, with the search
//! field, [the marked tasks](marks), the tasks beside the highlighted task's preview, the option
//! chips and the model and prompt fields, the command Enter runs, and the keys that act. Like the
//! palette's, the card is smoked glass whose [glass](StageCardGlass) the window blurs while only
//! the terminal lies beneath it.
//!
//! The widget draws a [`TaskPickerView`] and forwards typing and clicks as
//! [`TaskPickerCommand`]s; the window shell owns every decision, and the session window sends the
//! picker's keys before its keybindings. Like the palette's, the body keeps one height that only a
//! shorter window shrinks, and a narrow card gives up the preview so the list keeps its room.
//! [The New task row](new_task) draws the task the search text adds.

mod marks;
mod new_task;

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use libadwaita::prelude::BreakpointBinExt as _;
use mimux_gui::{
    file_preview::markdown::MarkdownDocument,
    window_shell::task_picker::{
        TASK_PICKER_MODEL_CHARS_MAX, TASK_PICKER_PROMPT_CHARS_MAX, TASK_PICKER_QUERY_CHARS_MAX,
        TaskPickerChip, TaskPickerCommand, TaskPickerCommandLine, TaskPickerFetchState,
        TaskPickerField, TaskPickerInput, TaskPickerPreview, TaskPickerRow, TaskPickerSnippetChip,
        TaskPickerTaskPreview, TaskPickerTaskRow, TaskPickerView,
    },
};
use mimux_models::{file_preview::syntax_tokens::SyntaxTokens, task_tracker::TrackedTaskTier};

use crate::{
    file_preview_view::{PreviewTags, fill_rendered},
    session_palette::highlight_markup,
    stage_card::{
        CARD_HINT_SPACING_PX, CardNotice, CardPlacement, CardRows, GuardedText, HintFooter,
        RowsReveal, StageCardLayer,
        body::{BodyChildren, CardBody},
    },
    stage_card_glass::{StageCard, StageCardGlass},
    widget_parts::set_class,
};

/// Receives what the user does in the picker.
pub(crate) type TaskPickerHandler = Rc<dyn Fn(TaskPickerCommand)>;

const CARD_PLACEMENT: CardPlacement = CardPlacement {
    width_max_px: 1040,
    margin_top_px: 32,
};
const BODY_HEIGHT_PX: i32 = 340;
/// Below this width the card shows the list alone.
const PREVIEW_HIDDEN_CONDITION: &str = "max-width: 720sp";
/// The least room the body asks for, which the breakpoint's container requires.
const BODY_SIZE_MIN_PX: (i32, i32) = (200, 72);
/// Bounds the rows drawn at once; the search narrows the rest.
const ROWS_SHOWN_MAX: usize = 300;
/// Local links in a task's body resolve against this path, though the preview opens none.
const BODY_DOCUMENT_PATH: &str = "/";
const MODEL_FIELD_CHARS: i32 = 10;
const PROMPT_FIELD_CHARS: i32 = 16;

pub(crate) struct TaskPickerOverlay {
    stage_card: StageCardLayer,
    search: GuardedText,
    spinner: gtk4::Spinner,
    fetch_failure: gtk4::Label,
    split: gtk4::Widget,
    rows: CardRows<gtk4::Box>,
    skipped: gtk4::Label,
    empty: gtk4::Label,
    preview: PreviewPane,
    chips: gtk4::Box,
    model: TextField,
    prompt: TextField,
    command_line: gtk4::Label,
    marks: marks::MarksStrip,
    notice: CardNotice,
    footer: HintFooter,
    handler: TaskPickerHandler,
    shown: RefCell<Option<TaskPickerView>>,
}
/// A labeled text field the picker holds, with its error.
struct TextField {
    frame: gtk4::Box,
    text: GuardedText,
}

/// The highlighted row's preview: a task's ID and metadata, its title, and its body, and above
/// them, for the New task row, the search text pwf reads.
struct PreviewPane {
    /// Shown while the card is wide enough, which the breakpoint decides.
    column: gtk4::Box,
    content: gtk4::Box,
    echo: gtk4::Label,
    id: gtk4::Label,
    meta: gtk4::Label,
    status: gtk4::Label,
    title: gtk4::Label,
    body: gtk4::TextView,
    cut: gtk4::Label,
    tags: PreviewTags,
}

impl TaskPickerOverlay {
    pub(crate) fn new(handler: TaskPickerHandler) -> Rc<Self> {
        let marks = marks::MarksStrip::new();
        let edited = |field| {
            let handler = Rc::clone(&handler);
            move |text| handler(TaskPickerCommand::SetText { field, text })
        };
        let search = gtk4::Text::builder()
            .hexpand(true)
            .max_length(char_limit(TASK_PICKER_QUERY_CHARS_MAX))
            .placeholder_text("Search tasks by ID or title")
            .css_classes(["palette-search"])
            .build();
        let search = GuardedText::new(search, edited(TaskPickerField::Search));
        let spinner = gtk4::Spinner::builder().visible(false).build();
        let fetch_failure = wrapped_label(&["palette-notice", "failure"]);
        fetch_failure.set_visible(false);
        let rows = CardRows::new("task-picker-rows", RowsReveal::AtOnce);
        let skipped = wrapped_label(&["task-picker-skipped"]);
        skipped.set_visible(false);
        let preview = PreviewPane::new();
        let split = split(rows.viewport(), &skipped, &preview.column);
        let empty = wrapped_label(&["palette-empty"]);
        empty.set_justify(gtk4::Justification::Center);
        empty.set_visible(false);
        let body = CardBody::new(
            BodyChildren {
                notice: fetch_failure.clone().upcast(),
                rows: split.clone(),
                empty: empty.clone().upcast(),
            },
            BODY_HEIGHT_PX,
        );
        let model = TextField::new(
            TASK_PICKER_MODEL_CHARS_MAX,
            MODEL_FIELD_CHARS,
            "default",
            edited(TaskPickerField::Model),
        );
        let prompt = TextField::new(
            TASK_PICKER_PROMPT_CHARS_MAX,
            PROMPT_FIELD_CHARS,
            "added to the agent's prompt",
            edited(TaskPickerField::Prompt),
        );
        prompt.frame.set_hexpand(true);
        let chips = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        let command_line = wrapped_label(&["task-picker-command"]);
        let notice = CardNotice::new("palette-notice");
        let footer = HintFooter::new("palette-footer", CARD_HINT_SPACING_PX);
        let card = card(&[
            search_entry(search.widget(), &spinner).upcast(),
            marks.widget().clone().upcast(),
            body.upcast(),
            options_row(&chips, &model).upcast(),
            field_row(&[("prompt", &prompt)]).upcast(),
            command_line.clone().upcast(),
            notice.widget().clone().upcast(),
            footer.widget().clone().upcast(),
        ]);
        let picker = Rc::new(Self {
            stage_card: StageCardLayer::new(card, StageCard::TaskPicker, CARD_PLACEMENT),
            search,
            spinner,
            fetch_failure,
            split,
            rows,
            skipped,
            empty,
            preview,
            chips,
            model,
            prompt,
            command_line,
            marks,
            notice,
            footer,
            handler,
            shown: RefCell::new(None),
        });
        picker.connect();
        picker
    }

    pub(crate) const fn widget(&self) -> &gtk4::Overlay {
        self.stage_card.widget()
    }

    /// The glass beneath the card.
    pub(crate) const fn glass(&self) -> &StageCardGlass {
        self.stage_card.glass()
    }

    pub(crate) fn is_open(&self) -> bool {
        self.shown.borrow().is_some()
    }

    /// The field that holds the keyboard while the picker shows.
    pub(crate) fn focused_field(&self) -> Option<TaskPickerField> {
        self.shown.borrow().as_ref().map(|view| view.focus)
    }

    /// Whether the keyboard is within the card, where keys the picker leaves edit a field.
    pub(crate) fn holds_keyboard(&self) -> bool {
        self.stage_card
            .widget()
            .root()
            .and_then(|root| gtk4::prelude::RootExt::focus(&root))
            .is_some_and(|focus| focus.is_ancestor(self.stage_card.card()))
    }

    /// Gives the keyboard to the field the picker focuses, without selecting its text, which
    /// typing would then replace.
    pub(crate) fn focus(&self) {
        let focus = self.focused_field().unwrap_or_default();
        self.field_text(focus)
            .widget()
            .grab_focus_without_selecting();
    }

    /// Shows `view`, dimming the content behind it when a terminal shows there; `None` hides the
    /// picker. Returns whether the picker just closed, so the caller can give the keyboard back to
    /// the terminal.
    pub(crate) fn show(
        self: &Rc<Self>,
        view: Option<&TaskPickerView>,
        terminal_behind: bool,
    ) -> bool {
        let Some(view) = view else {
            let closing = self.shown.replace(None).is_some();
            if closing {
                self.stage_card.close();
            }
            return closing;
        };
        let opening = self.stage_card.open(terminal_behind);
        let previous = self.shown.replace(Some(view.clone()));
        if previous.as_ref() == Some(view) && !opening {
            return false;
        }
        self.search.write(&view.query);
        self.model.text.write(&view.model.text);
        self.prompt.text.write(&view.prompt.text);
        let busy = view.fetch == TaskPickerFetchState::Loading || view.pending;
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
        match &view.fetch {
            TaskPickerFetchState::Failed(failure) => {
                self.fetch_failure.set_label(failure);
                self.fetch_failure.set_visible(true);
            }
            TaskPickerFetchState::Loading | TaskPickerFetchState::Loaded => {
                self.fetch_failure.set_visible(false);
            }
        }
        if previous
            .as_ref()
            .is_none_or(|shown| !same_rows(&shown.rows, &view.rows))
        {
            self.rebuild_rows(&view.rows);
        }
        if previous.as_ref().map(|shown| &shown.marks) != Some(&view.marks) {
            self.marks.show(self, &view.marks);
        }
        // With no task to mark, the strip's hint has nothing to point at.
        self.marks
            .widget()
            .set_visible(!view.marks.tasks.is_empty() || view.empty.is_none());
        self.rows.select(view.highlighted);
        self.split.set_visible(view.empty.is_none());
        self.empty
            .set_label(view.empty.as_deref().unwrap_or_default());
        self.empty.set_visible(view.empty.is_some());
        self.skipped
            .set_label(&view.skipped_tasks.map_or_else(String::new, skipped_text));
        self.skipped.set_visible(view.skipped_tasks.is_some());
        if previous.as_ref().map(|shown| &shown.preview) != Some(&view.preview) {
            self.preview.show(view.preview.as_ref());
        }
        if previous.as_ref().is_none_or(|shown| {
            (&shown.snippets, &shown.agent, &shown.effort)
                != (&view.snippets, &view.agent, &view.effort)
        }) {
            self.rebuild_chips(view);
        }
        self.model
            .show(&view.model, view.focus == TaskPickerField::Model);
        self.prompt
            .show(&view.prompt, view.focus == TaskPickerField::Prompt);
        self.show_command_line(&view.command_line);
        self.notice.show(view.notice.as_ref());
        self.footer.show(&view.hints);
        if opening || previous.as_ref().map(|shown| shown.focus) != Some(view.focus) {
            self.focus();
        }
        false
    }

    fn field_text(&self, field: TaskPickerField) -> &GuardedText {
        match field {
            TaskPickerField::Search => &self.search,
            TaskPickerField::Model => &self.model.text,
            TaskPickerField::Prompt => &self.prompt.text,
        }
    }

    fn connect(self: &Rc<Self>) {
        for field in [
            TaskPickerField::Search,
            TaskPickerField::Model,
            TaskPickerField::Prompt,
        ] {
            // A click focuses the field for typing, and the picker then walks its recent values.
            let click = gtk4::GestureClick::new();
            click.connect_pressed(glib::clone!(
                #[weak(rename_to = picker)]
                self,
                move |_, _, _, _| {
                    if picker.focused_field() != Some(field) {
                        picker.send_later(vec![TaskPickerCommand::Focus(field)]);
                    }
                }
            ));
            self.field_text(field).widget().add_controller(click);
        }
        let picker = Rc::downgrade(self);
        self.stage_card.dismiss_on_press_outside(move || {
            if let Some(picker) = picker.upgrade() {
                picker.send_later(vec![TaskPickerCommand::Close]);
            }
        });
    }

    /// Runs `commands` once the current signal returns, since they may rebuild the widget that
    /// emitted it, then gives the keyboard back to the focused field.
    fn send_later(self: &Rc<Self>, commands: Vec<TaskPickerCommand>) {
        let picker = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(picker) = picker.upgrade() else {
                return;
            };
            for command in commands {
                (picker.handler)(command);
            }
            if picker.stage_card.is_open() {
                picker.focus();
            }
        });
    }

    fn rebuild_rows(self: &Rc<Self>, rows: &[TaskPickerRow]) {
        let mut rebuild = self.rows.rebuild();
        for (index, row) in rows.iter().take(ROWS_SHOWN_MAX).enumerate() {
            rebuild.append_row(self.row(index, row));
        }
        rebuild.finish(rows.len());
    }

    fn row(self: &Rc<Self>, index: usize, row: &TaskPickerRow) -> gtk4::Box {
        let widget = match row {
            TaskPickerRow::Task(row) => task_row(row, &marks::ring(self, index, row)),
            TaskPickerRow::NewTask(row) => new_task::row(row),
        };
        let click = gtk4::GestureClick::new();
        click.connect_released(glib::clone!(
            #[weak(rename_to = picker)]
            self,
            move |gesture, _, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                picker.send_later(vec![TaskPickerCommand::Highlight(index)]);
            }
        ));
        widget.add_controller(click);
        widget
    }

    fn rebuild_chips(self: &Rc<Self>, view: &TaskPickerView) {
        while let Some(child) = self.chips.first_child() {
            self.chips.remove(&child);
        }
        for (index, snippet) in view.snippets.iter().enumerate() {
            self.add_chip(
                &snippet_chip(snippet),
                TaskPickerCommand::ToggleSnippet(index),
                None,
            );
        }
        for (name, chip, keys, forward, backward) in [
            (
                "agent",
                &view.agent,
                "Alt+A",
                TaskPickerCommand::CycleAgent { forward: true },
                TaskPickerCommand::CycleAgent { forward: false },
            ),
            (
                "effort",
                &view.effort,
                "Alt+E",
                TaskPickerCommand::CycleEffort { forward: true },
                TaskPickerCommand::CycleEffort { forward: false },
            ),
        ] {
            self.add_chip(&cycle_chip(name, chip, keys), forward, Some(backward));
        }
    }

    /// Adds `button` to the chips; a click runs `command`, and a right click `secondary`.
    fn add_chip(
        self: &Rc<Self>,
        button: &gtk4::Button,
        command: TaskPickerCommand,
        secondary: Option<TaskPickerCommand>,
    ) {
        button.connect_clicked(glib::clone!(
            #[weak(rename_to = picker)]
            self,
            move |_| picker.send_later(vec![command.clone()])
        ));
        if let Some(secondary) = secondary {
            let right = gtk4::GestureClick::builder().button(3).build();
            right.connect_pressed(glib::clone!(
                #[weak(rename_to = picker)]
                self,
                move |gesture, _, _, _| {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    picker.send_later(vec![secondary.clone()]);
                }
            ));
            button.add_controller(right);
        }
        self.chips.append(button);
    }

    fn show_command_line(&self, command_line: &TaskPickerCommandLine) {
        let (tooltip, blocked) = match command_line {
            TaskPickerCommandLine::Taskless => {
                self.command_line.set_use_markup(false);
                self.command_line.set_label("");
                (None, false)
            }
            TaskPickerCommandLine::Ready(line) => {
                self.command_line.set_use_markup(false);
                self.command_line.set_label(line);
                (Some("What Enter types into the shell"), false)
            }
            TaskPickerCommandLine::ReadyOnceAdded {
                before,
                placeholder,
                after,
            } => {
                self.command_line.set_use_markup(true);
                self.command_line
                    .set_label(&new_task::command_markup(before, placeholder, after));
                (
                    Some(
                        "What Enter types into the shell once pwf adds the task, in place of its ID",
                    ),
                    false,
                )
            }
            TaskPickerCommandLine::Blocked(reason) => {
                self.command_line.set_use_markup(false);
                self.command_line.set_label(reason);
                (Some("Why Enter runs nothing"), true)
            }
        };
        set_class(&self.command_line, "blocked", blocked);
        self.command_line.set_tooltip_text(tooltip);
    }
}

impl TextField {
    /// A field whose edits reach `edited`.
    fn new(
        chars_max: usize,
        width_chars: i32,
        placeholder: &str,
        edited: impl Fn(String) + 'static,
    ) -> Self {
        let text = gtk4::Text::builder()
            .max_length(char_limit(chars_max))
            .width_chars(width_chars)
            .hexpand(true)
            .placeholder_text(placeholder)
            .valign(gtk4::Align::Center)
            .build();
        // The frame keeps its width unless told to fill, whatever the text asks.
        let frame = gtk4::Box::builder()
            .hexpand(false)
            .css_classes(["task-picker-field"])
            .build();
        frame.append(&text);
        Self {
            frame,
            text: GuardedText::new(text, edited),
        }
    }

    fn show(&self, input: &TaskPickerInput, focused: bool) {
        set_class(&self.frame, "focused", focused);
        set_class(&self.frame, "invalid", input.error.is_some());
        self.frame.set_tooltip_text(input.error.as_deref());
    }
}

impl PreviewPane {
    fn new() -> Self {
        let id = gtk4::Label::builder()
            .xalign(0.0)
            .css_classes(["task-picker-id"])
            .build();
        let meta = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["task-picker-preview-meta"])
            .build();
        let heading = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .build();
        heading.append(&id);
        heading.append(&meta);
        let status = wrapped_label(&["task-picker-preview-status"]);
        let title = wrapped_label(&["task-picker-preview-title"]);
        let tags = PreviewTags::new();
        let body = gtk4::TextView::builder()
            .buffer(&gtk4::TextBuffer::new(Some(tags.table())))
            .editable(false)
            .cursor_visible(false)
            .can_focus(false)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .css_classes(["task-picker-body"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&body)
            .build();
        let cut = wrapped_label(&["task-picker-cut"]);
        cut.set_label("pwf's task goes on past this.");
        let echo = wrapped_label(&["task-picker-echo"]);
        echo.set_visible(false);
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .vexpand(true)
            .css_classes(["task-picker-preview-content"])
            .build();
        content.append(&echo);
        content.append(&heading);
        content.append(&status);
        content.append(&title);
        content.append(&scroller);
        content.append(&cut);
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .css_classes(["task-picker-preview"])
            .build();
        column.append(&content);
        Self {
            column,
            content,
            echo,
            id,
            meta,
            status,
            title,
            body,
            cut,
            tags,
        }
    }

    fn show(&self, preview: Option<&TaskPickerPreview>) {
        match preview {
            None => self.content.set_visible(false),
            Some(TaskPickerPreview::Task(preview)) => self.show_task(preview),
            Some(TaskPickerPreview::NewTask(preview)) => self.show_new_task(preview),
        }
    }

    fn show_task(&self, preview: &TaskPickerTaskPreview) {
        self.echo.set_visible(false);
        self.id.set_visible(true);
        self.title.set_visible(true);
        set_class(&self.status, "failure", false);
        set_class(&self.content, "reading", false);
        self.content.set_visible(true);
        self.id.set_label(preview.task.as_ref());
        let mut meta: Vec<String> = Vec::new();
        if let Some(effort) = preview.effort {
            meta.push(format!("effort {}", effort.as_str()));
        }
        if let Some(priority) = preview.priority {
            meta.push(format!("priority {}", priority.as_str()));
        }
        if let Some(group) = &preview.group {
            meta.push(format!("group {group}"));
        }
        meta.push(format!("created {}", preview.created_on));
        self.meta.set_label(&meta.join(" · "));
        let mut status: Vec<String> = Vec::new();
        if let Some(running) = &preview.running {
            status.push(format!("{running} runs it"));
        }
        if !preview.waiting_on.is_empty() {
            status.push(format!("waits on {}", ids_text(&preview.waiting_on)));
        }
        self.status.set_label(&status.join(" · "));
        self.status.set_visible(!status.is_empty());
        self.title.set_label(&preview.title);
        self.show_body(&preview.body, preview.body_cut);
    }

    /// Renders `body`, Markdown, saying when the task goes on past it.
    fn show_body(&self, body: &str, cut: bool) {
        let document = MarkdownDocument::render(body, &SyntaxTokens::default(), BODY_DOCUMENT_PATH);
        let buffer = gtk4::TextBuffer::new(Some(self.tags.table()));
        fill_rendered(&buffer, &document, &self.tags);
        // A filled buffer replaces the shown one, so the preview shows the body from its start.
        buffer.place_cursor(&buffer.start_iter());
        self.body.set_buffer(Some(&buffer));
        self.cut.set_visible(cut);
    }
}

/// The card holding `sections` in order.
fn card(sections: &[gtk4::Widget]) -> gtk4::Box {
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .build();
    for section in sections {
        content.append(section);
    }
    // A window shorter than the card's least height scrolls it, keeping the focused field in view;
    // taller ones shrink the body first.
    let scroller = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&content)
        .build();
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["palette", "task-picker"])
        .build();
    card.append(&scroller);
    card
}

/// The list beside the preview, which a narrow card shows alone.
fn split(viewport: &gtk4::Viewport, skipped: &gtk4::Label, preview: &gtk4::Box) -> gtk4::Widget {
    let scroller = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(viewport)
        .build();
    let list = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .hexpand(true)
        .css_classes(["task-picker-list"])
        .build();
    list.append(&scroller);
    list.append(skipped);
    // The list and the preview share the width, whatever the titles' lengths.
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .homogeneous(true)
        .build();
    row.append(&list);
    row.append(preview);
    let (width, height) = BODY_SIZE_MIN_PX;
    let bin = libadwaita::BreakpointBin::builder()
        .width_request(width)
        .height_request(height)
        .child(&row)
        .build();
    match libadwaita::BreakpointCondition::parse(PREVIEW_HIDDEN_CONDITION) {
        Ok(condition) => {
            let narrow = libadwaita::Breakpoint::new(condition);
            narrow.add_setter(preview, "visible", Some(&false.to_value()));
            bin.add_breakpoint(narrow);
        }
        Err(error) => eprintln!("the task picker keeps its preview at every width: {error}"),
    }
    bin.upcast()
}

/// The card's top bar: the search field between its icon and what the picker starts.
fn search_entry(search: &gtk4::Text, spinner: &gtk4::Spinner) -> gtk4::Box {
    let entry = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .css_classes(["palette-entry"])
        .build();
    entry.append(&gtk4::Image::from_icon_name("system-search-symbolic"));
    entry.append(search);
    entry.append(spinner);
    entry.append(
        &gtk4::Label::builder()
            .label("pwf session")
            .css_classes(["palette-scope"])
            .build(),
    );
    entry
}

/// The option chips, which scroll sideways on a narrow card, then the model field.
fn options_row(chips: &gtk4::Box, model: &TextField) -> gtk4::Box {
    let scroller = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .child(chips)
        .build();
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(14)
        .css_classes(["task-picker-options"])
        .build();
    row.append(&scroller);
    row.append(&field_row(&[("model", model)]));
    row
}

/// Labeled fields side by side.
fn field_row(fields: &[(&str, &TextField)]) -> gtk4::Box {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["task-picker-fields"])
        .build();
    for (label, field) in fields {
        row.append(
            &gtk4::Label::builder()
                .label(*label)
                .css_classes(["task-picker-field-label"])
                .build(),
        );
        row.append(&field.frame);
    }
    row
}

fn snippet_chip(snippet: &TaskPickerSnippetChip) -> gtk4::Button {
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(5)
        .build();
    if let Some(number) = snippet.number {
        content.append(
            &gtk4::Label::builder()
                .label(number.to_string())
                .css_classes(["task-picker-chip-key"])
                .build(),
        );
    }
    content.append(&gtk4::Label::new(Some(snippet.id.as_str())));
    let keys = snippet
        .number
        .map(|number| format!("Alt+{number} turns it on or off"));
    let tooltip = match (&snippet.tooltip, keys) {
        (Some(text), Some(keys)) => Some(format!("{text}\n{keys}")),
        (Some(text), None) => Some(text.clone()),
        (None, keys) => keys,
    };
    let button = chip_button(&content, tooltip.as_deref());
    set_class(&button, "on", snippet.on);
    button
}

fn cycle_chip(name: &str, chip: &TaskPickerChip, keys: &str) -> gtk4::Button {
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(5)
        .build();
    content.append(
        &gtk4::Label::builder()
            .label(name)
            .css_classes(["task-picker-chip-key"])
            .build(),
    );
    content.append(&gtk4::Label::new(Some(&chip.label)));
    let cycles = format!("{keys} or a click cycles it, Shift+{keys} or a right click goes back");
    let tooltip = match &chip.tooltip {
        Some(tooltip) => format!("{tooltip}\n{cycles}"),
        None => cycles,
    };
    let button = chip_button(&content, Some(&tooltip));
    set_class(&button, "on", chip.label != "default");
    button
}

fn chip_button(content: &gtk4::Box, tooltip: Option<&str>) -> gtk4::Button {
    let button = gtk4::Button::builder()
        .child(content)
        .focusable(false)
        .focus_on_click(false)
        .css_classes(["flat", "task-picker-chip"])
        .build();
    button.set_tooltip_text(tooltip);
    button
}

/// A listed task's row: its mark, ID, title, badges, and tiers.
fn task_row(row: &TaskPickerTaskRow, ring: &gtk4::Label) -> gtk4::Box {
    let widget = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["palette-row", "task-picker-row"])
        .build();
    set_class(&widget, "marked", row.marked);
    widget.append(ring);
    widget.append(
        &gtk4::Label::builder()
            .use_markup(true)
            .label(highlight_markup(&row.id))
            .xalign(0.0)
            .css_classes(["task-picker-id"])
            .build(),
    );
    widget.append(
        &gtk4::Label::builder()
            .use_markup(true)
            .label(highlight_markup(&row.title))
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .tooltip_text(&row.title.text)
            .css_classes(["task-picker-title"])
            .build(),
    );
    if let Some(running) = &row.running {
        widget.append(&badge(
            "running",
            &format!("{running} runs it"),
            "task-picker-running",
        ));
    }
    if !row.waiting_on.is_empty() {
        widget.append(&badge(
            "waiting",
            &format!("Waits on {}", ids_text(&row.waiting_on)),
            "task-picker-waiting",
        ));
    }
    if let Some((text, tooltip)) = tiers_text(row.effort, row.priority) {
        widget.append(
            &gtk4::Label::builder()
                .label(text)
                .tooltip_text(tooltip)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(["task-picker-tiers"])
                .build(),
        );
    }
    widget
}

fn badge(text: &str, tooltip: &str, class: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .tooltip_text(tooltip)
        .valign(gtk4::Align::Center)
        .css_classes(["task-picker-badge", class])
        .build()
}

fn wrapped_label(classes: &[&str]) -> gtk4::Label {
    gtk4::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .css_classes(classes.to_vec())
        .build()
}

/// A row's effort and priority, such as `high · highest`, and its tooltip spelling them out.
fn tiers_text(
    effort: Option<TrackedTaskTier>,
    priority: Option<TrackedTaskTier>,
) -> Option<(String, String)> {
    let name = |tier: Option<TrackedTaskTier>| tier.map_or("–", TrackedTaskTier::as_str);
    (effort.is_some() || priority.is_some()).then(|| {
        (
            format!("{} · {}", name(effort), name(priority)),
            format!("effort {}, priority {}", name(effort), name(priority)),
        )
    })
}

fn ids_text(ids: &[mimux_models::agents::AgentTaskId]) -> String {
    ids.iter()
        .map(AsRef::as_ref)
        .collect::<Vec<&str>>()
        .join(", ")
}

fn skipped_text(count: u32) -> String {
    if count == 1 {
        "1 task pwf listed could not be read, so it is left out.".to_owned()
    } else {
        format!("{count} tasks pwf listed could not be read, so they are left out.")
    }
}

/// Whether two lists show the same rows, whichever is highlighted.
fn same_rows(shown: &[TaskPickerRow], rows: &[TaskPickerRow]) -> bool {
    shown.len() == rows.len()
        && shown.iter().zip(rows).all(|(shown, row)| {
            let mut shown = shown.clone();
            match (&mut shown, row) {
                (TaskPickerRow::Task(shown), TaskPickerRow::Task(row)) => {
                    shown.highlighted = row.highlighted;
                }
                (TaskPickerRow::NewTask(shown), TaskPickerRow::NewTask(row)) => {
                    shown.highlighted = row.highlighted;
                }
                (TaskPickerRow::Task(_), TaskPickerRow::NewTask(_))
                | (TaskPickerRow::NewTask(_), TaskPickerRow::Task(_)) => return false,
            }
            shown == *row
        })
}

fn char_limit(chars_max: usize) -> i32 {
    i32::try_from(chars_max).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_name_the_tiers_they_have_and_spell_them_out() {
        assert_eq!(tiers_text(None, None), None);
        assert_eq!(
            tiers_text(Some(TrackedTaskTier::High), None),
            Some(("high · –".to_owned(), "effort high, priority –".to_owned()))
        );
        assert_eq!(
            tiers_text(Some(TrackedTaskTier::Low), Some(TrackedTaskTier::Highest)),
            Some((
                "low · highest".to_owned(),
                "effort low, priority highest".to_owned()
            ))
        );
    }
}
