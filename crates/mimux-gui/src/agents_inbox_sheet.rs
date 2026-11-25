//! The needs-you inbox of a window that offers it: a pill at the tab row's end that counts what
//! needs the owner, amber while anything waits and coral once only failed turns remain, and the
//! sheet it opens across the window over the bottom of the terminal. The sheet leads with the
//! selected agent's last screen lines, framed, then holds one full-width row per waiting agent,
//! failed turn, and app's item in the needs-you zone's order, each agent's with what it asks and
//! its answers, whose keys show on the selected row, above a footer of the sheet's keys.
//!
//! The widgets draw an [`InboxView`] and report the pointer and keys as [`InboxCommand`]s; the
//! window shell owns every decision. Their look lives under the `inbox-` classes in the
//! stylesheet, apart from the Agents sidebar's.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::{
    agents::{
        ANSWER_TYPED_NOTE, AgentAskView, AgentRowView, AgentState, PeekScreen,
        app_items::{AppItemRowView, NeedsYouRow},
        inbox::{InboxCommand, InboxStripView, InboxView},
    },
    host_monogram::HostMonograms,
};
use mimux_models::agents::{AgentAnswer, SessionMark};

use crate::{
    agents_panel::context_ring::ContextRing,
    appearance_icon::project_icon,
    harness_icon::harness_icon,
    inbox_keys::{self, SheetKey},
    input_activation,
    motion::Motion,
    session_mark::SessionMarkView,
    stage_card::{
        CardRows, HintFooter, OutsidePress, RowsReveal, hint_wrap::HintWrap, on_press_outside,
    },
    widget_parts::{HostMarker, MarkedMachine, keycap, set_class},
};

/// Receives what the owner does in the strip and the sheet.
pub(crate) type InboxHandler = Rc<dyn Fn(InboxCommand)>;

/// The terminal left showing above a sheet that fills the rest of the window's height.
const TERMINAL_STRIP_PX: i32 = 96;
/// The rows' height before they scroll, so the peek keeps its room above them.
const ROWS_HEIGHT_MAX_PX: i32 = 340;
/// The peek's last lines that show; the newest are the last.
const PEEK_LINES_SHOWN: usize = 7;
/// The lit square behind a row's icon.
const LIT_MARK_PX: i32 = 30;
const HINT_SPACING_PX: i32 = 14;
const PROJECT_ICON_PX: i32 = 15;
const CAPTION_ICON_PX: i32 = 13;
const ANSWER_SPACING_PX: i32 = 6;
const MAKER_MARK_PX: i32 = 12;
/// The most lines a row shows of what it asks; its tooltip holds the rest.
const ASK_LINES_MAX: i32 = 4;

/// The strip at the tab row's end: what needs the owner, counted, which opens the sheet.
pub(crate) struct InboxStrip {
    button: gtk4::Button,
    mark: SessionMarkView,
    count: gtk4::Label,
    shown: RefCell<Option<InboxStripView>>,
}

impl InboxStrip {
    pub(crate) fn new(handler: InboxHandler) -> Self {
        let mark = SessionMarkView::new();
        let count = gtk4::Label::builder()
            .use_markup(true)
            .css_classes(["inbox-strip-count"])
            .build();
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(5)
            .build();
        content.append(mark.widget());
        content.append(&count);
        let button = gtk4::Button::builder()
            .child(&content)
            .visible(false)
            .css_classes(["flat", "inbox-strip"])
            .build();
        button.connect_clicked(move |_| handler(InboxCommand::Toggle));
        Self {
            button,
            mark,
            count,
            shown: RefCell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Button {
        &self.button
    }

    /// Shows `strip`, or hides the strip while nothing needs the owner.
    pub(crate) fn show(&self, strip: Option<&InboxStripView>) {
        if self.shown.borrow().as_ref() == strip {
            return;
        }
        self.shown.replace(strip.copied());
        let Some(strip) = strip else {
            self.button.set_visible(false);
            return;
        };
        self.mark.show(Some(strip.mark));
        self.count.set_markup(&count_markup(strip.count));
        self.button.set_tooltip_text(Some(&format!(
            "{} — open to answer; Ctrl+Shift+Space jumps to the one waiting longest",
            strip_label(strip.count)
        )));
        set_class(
            &self.button,
            "needs-owner",
            strip.mark == SessionMark::NeedsOwner,
        );
        set_class(&self.button, "failed", strip.mark == SessionMark::Failed);
        set_class(&self.button, "open", strip.open);
        self.button.set_visible(true);
    }
}

/// The count in bold, as the pill reads it.
fn count_markup(count: usize) -> String {
    format!(
        "<b>{count}</b> {}",
        if count == 1 { "needs you" } else { "need you" }
    )
}

fn strip_label(count: usize) -> String {
    if count == 1 {
        "1 needs you".to_owned()
    } else {
        format!("{count} need you")
    }
}

/// The sheet across the window over the bottom of the terminal.
pub(crate) struct InboxSheet {
    layer: gtk4::Box,
    card: gtk4::Box,
    motion: Motion,
    title: gtk4::Label,
    peek: InboxPeek,
    rows: CardRows<gtk4::Box>,
    handler: InboxHandler,
    shown: RefCell<Option<InboxView>>,
    monograms: RefCell<HostMonograms>,
}

impl InboxSheet {
    pub(crate) fn new(handler: InboxHandler) -> Rc<Self> {
        let title = gtk4::Label::builder()
            .xalign(0.0)
            .use_markup(true)
            .css_classes(["inbox-title"])
            .build();
        let spark = SessionMarkView::new();
        spark.show(Some(SessionMark::NeedsOwner));
        let head = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["inbox-head"])
            .build();
        head.append(spark.widget());
        head.append(&title);
        let peek = InboxPeek::new();
        let rows = CardRows::new("inbox-rows", RowsReveal::AfterLayout);
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(ROWS_HEIGHT_MAX_PX)
            .child(rows.viewport())
            .build();
        let footer = HintFooter::new("inbox-footer", HINT_SPACING_PX);
        footer.show(&sheet_hints());
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .focusable(true)
            .css_classes(["inbox-sheet"])
            .build();
        card.append(&head);
        card.append(&peek.root);
        card.append(&scroller);
        card.append(footer.widget());
        let layer = gtk4::Box::builder()
            .valign(gtk4::Align::End)
            .margin_top(TERMINAL_STRIP_PX)
            .build();
        card.set_hexpand(true);
        let motion = Motion::rising_within(&layer, &card);
        layer.append(motion.widget());
        let sheet = Rc::new(Self {
            layer,
            card,
            motion,
            title,
            peek,
            rows,
            handler,
            shown: RefCell::new(None),
            monograms: RefCell::default(),
        });
        sheet.connect();
        sheet
    }

    /// The sheet, for an overlay above the terminal.
    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.layer
    }

    /// Whether the sheet shows, which then holds the keyboard.
    pub(crate) fn holds_keyboard(&self) -> bool {
        self.motion.is_open()
    }

    /// Gives the keyboard back to the shown sheet.
    pub(crate) fn focus(&self) {
        self.card.grab_focus();
    }

    /// Closes the sheet on a press in `area` outside its card, which still reaches what it
    /// pressed.
    pub(crate) fn close_on_press_outside(self: &Rc<Self>, area: &gtk4::Overlay) {
        let sheet = Rc::downgrade(self);
        on_press_outside(area, &self.card, OutsidePress::PassedOn, move || {
            if let Some(sheet) = sheet.upgrade()
                && sheet.holds_keyboard()
            {
                sheet.send_later(InboxCommand::Close);
            }
        });
    }

    /// Shows `view` with hosts named in `monograms`, or closes the sheet without a view. Returns
    /// whether the sheet just let the keyboard go, so the caller can give it back to the
    /// terminal.
    pub(crate) fn show(
        self: &Rc<Self>,
        view: Option<&InboxView>,
        monograms: &HostMonograms,
    ) -> bool {
        let had_keyboard = self.holds_keyboard();
        let Some(view) = view else {
            self.shown.replace(None);
            self.motion.close();
            return had_keyboard;
        };
        if *self.monograms.borrow() != *monograms {
            self.monograms.replace(monograms.clone());
            self.shown.replace(None);
        }
        if self.shown.borrow().as_ref() != Some(view) {
            self.show_view(view);
            self.shown.replace(Some(view.clone()));
        }
        if !self.motion.is_open() {
            self.motion.open();
            self.card.grab_focus();
        }
        false
    }

    fn connect(self: &Rc<Self>) {
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = sheet)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| match inbox_keys::sheet_key(key, modifiers) {
                SheetKey::Command(command) => {
                    let command = sheet.with_activation_token(command, None);
                    sheet.send_later(command);
                    glib::Propagation::Stop
                }
                SheetKey::Held => glib::Propagation::Stop,
                SheetKey::PassedOn => glib::Propagation::Proceed,
            }
        ));
        self.card.add_controller(keys);
    }

    /// `command`, carrying the activation token for the input being handled when it activates an
    /// app's item, whose window the app then raises: the row at `index`, else the selected row.
    fn with_activation_token(&self, command: InboxCommand, index: Option<usize>) -> InboxCommand {
        let InboxCommand::Activate { .. } = command else {
            return command;
        };
        let reveals_item = self.shown.borrow().as_ref().is_some_and(|view| {
            let row = index.map_or_else(|| view.selected_row(), |index| view.rows.get(index));
            matches!(row, Some(NeedsYouRow::Item(_)))
        });
        InboxCommand::Activate {
            activation_token: reveals_item
                .then(|| input_activation::app_activation_token(&self.card.display()))
                .flatten(),
        }
    }

    /// Runs `commands` in order once the current signal returns, since they may rebuild the
    /// widget that emitted it.
    fn send_later(self: &Rc<Self>, command: InboxCommand) {
        self.send_all_later(vec![command]);
    }

    fn send_all_later(self: &Rc<Self>, commands: Vec<InboxCommand>) {
        let sheet = Rc::downgrade(self);
        glib::idle_add_local_once(move || run_commands(&sheet, commands));
    }

    fn show_view(self: &Rc<Self>, view: &InboxView) {
        self.title.set_markup(&format!(
            "{}  <span alpha=\"60%\" weight=\"normal\">oldest first</span>",
            glib::markup_escape_text(&strip_label(view.rows.len()))
        ));
        let rebuild = self
            .shown
            .borrow()
            .as_ref()
            .is_none_or(|shown| shown.rows != view.rows || shown.selected != view.selected);
        if rebuild {
            self.rebuild_rows(view);
        }
        self.rows.select(view.selected);
        self.peek.show(view.selected_row(), view.peek.as_ref());
    }

    /// Builds the rows again, a hairline between each two.
    fn rebuild_rows(self: &Rc<Self>, view: &InboxView) {
        let mut rebuild = self.rows.rebuild();
        for (index, row) in view.rows.iter().enumerate() {
            if index > 0 {
                rebuild.append(&separator());
            }
            rebuild.append_row(self.row(index, row, view.selected == Some(index)));
        }
        rebuild.finish(view.rows.len());
    }

    fn row(self: &Rc<Self>, index: usize, row: &NeedsYouRow, selected: bool) -> gtk4::Box {
        let widget = match row {
            NeedsYouRow::Agent(agent) => self.agent_row(index, agent, selected),
            NeedsYouRow::Item(item) => item_row(item),
        };
        let click = gtk4::GestureClick::new();
        click.connect_released(glib::clone!(
            #[weak(rename_to = sheet)]
            self,
            move |gesture, presses, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                let mut commands = vec![InboxCommand::Select(index)];
                if presses > 1 {
                    let activate = InboxCommand::Activate {
                        activation_token: None,
                    };
                    commands.push(sheet.with_activation_token(activate, Some(index)));
                }
                sheet.send_all_later(commands);
            }
        ));
        widget.add_controller(click);
        widget
    }

    /// An agent's row: its lit project icon, its session, maker, title, host, and time, then what
    /// it asks and its answers, which show their keys while the row is selected.
    fn agent_row(self: &Rc<Self>, index: usize, agent: &AgentRowView, selected: bool) -> gtk4::Box {
        let errored = agent.state == AgentState::Errored;
        let ring = ContextRing::new();
        ring.show(
            agent.project.icon(),
            agent.project.color(),
            agent.context_percent,
        );
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(7)
            .build();
        top.append(&line_label(
            agent.session.name().as_ref(),
            "inbox-row-session",
        ));
        top.append(&harness_icon(agent.harness, MAKER_MARK_PX));
        let title = line_label(&agent.title, "inbox-row-title");
        title.set_hexpand(true);
        top.append(&title);
        if let Some(host) = agent.session.host() {
            let marker = HostMarker::named();
            marker.show(
                MarkedMachine::Remote {
                    host: host.as_ref(),
                    offline: false,
                },
                &self.monograms.borrow(),
            );
            top.append(marker.widget());
        }
        top.append(&elapsed_pill(&agent.elapsed, errored));
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .build();
        column.append(&top);
        if let Some(ask) = &agent.ask {
            let detail = gtk4::Label::builder()
                .label(&ask.detail)
                .tooltip_text(&ask.detail)
                .xalign(0.0)
                .css_classes(["inbox-ask"])
                .build();
            set_class(&detail, "errored", errored);
            let answers = self.answers(index, ask, selected);
            if ask.detail_is_command {
                detail.add_css_class("command");
                detail.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                detail.set_hexpand(true);
                answers.set_hexpand(false);
                let line = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Horizontal)
                    .spacing(8)
                    .build();
                line.append(&detail);
                line.append(&answers);
                column.append(&line);
            } else {
                detail.set_wrap(true);
                detail.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                detail.set_lines(ASK_LINES_MAX);
                detail.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                column.append(&detail);
                column.append(&answers);
            }
            if let Some(notice) = &ask.notice {
                column.append(
                    &gtk4::Label::builder()
                        .label(notice)
                        .wrap(true)
                        .xalign(0.0)
                        .css_classes(["inbox-notice"])
                        .build(),
                );
            }
            set_class(&answers, "answering", ask.answering);
        }
        row_frame(&lit_mark(ring.widget(), errored), &column, errored)
    }

    /// One pill per answer, wrapping onto more lines in a narrow window, each with the key that
    /// answers it while its row is selected; an agent that only its session can answer says so,
    /// and one whose answer was typed into its still open dialog says that instead.
    fn answers(self: &Rc<Self>, index: usize, ask: &AgentAskView, selected: bool) -> HintWrap {
        let answers = HintWrap::new(ANSWER_SPACING_PX, ANSWER_SPACING_PX);
        answers.set_valign(gtk4::Align::Center);
        answers.add_css_class("inbox-answers");
        if ask.answers.is_empty() {
            let label = if ask.answer_typed {
                format!("{ANSWER_TYPED_NOTE}; Enter opens its terminal to finish it")
            } else {
                "Only its session can answer; Enter opens it".to_owned()
            };
            answers.append(
                &gtk4::Label::builder()
                    .label(label)
                    .css_classes(["inbox-in-session"])
                    .build(),
            );
            return answers;
        }
        for choice in &ask.answers {
            let (key, command) = match choice.answer {
                AgentAnswer::AllowOnce => ("A".to_owned(), InboxCommand::Allow),
                AgentAnswer::Deny => ("D".to_owned(), InboxCommand::Deny),
                AgentAnswer::Retry => ("R".to_owned(), InboxCommand::Retry),
                AgentAnswer::Option(option) => (
                    (u16::from(option) + 1).to_string(),
                    InboxCommand::Choose(option),
                ),
                // A row offers no answer to several questions at once.
                AgentAnswer::Questions(_) => continue,
            };
            let option = matches!(choice.answer, AgentAnswer::Option(_));
            let content = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(7)
                .build();
            if option {
                content.append(
                    &gtk4::Label::builder()
                        .label(&key)
                        .css_classes(["inbox-option-number"])
                        .build(),
                );
            }
            content.append(&gtk4::Label::builder().label(&choice.label).build());
            if selected && !option {
                content.append(&keycap(&key));
            }
            let button = gtk4::Button::builder()
                .child(&content)
                .css_classes(["inbox-answer"])
                .build();
            set_class(&button, "primary", choice.suggested);
            set_class(&button, "option", option);
            run_on_click(
                &button,
                Rc::downgrade(self),
                [InboxCommand::Select(index), command],
            );
            answers.append(&button);
        }
        answers
    }
}

/// Runs `commands` in order on `sheet` while it lives.
fn run_commands(sheet: &std::rc::Weak<InboxSheet>, commands: Vec<InboxCommand>) {
    let Some(sheet) = sheet.upgrade() else {
        return;
    };
    for command in commands {
        (sheet.handler)(command);
    }
}

/// Runs `commands` on `sheet` once a click on `button` returns, since they can rebuild it.
fn run_on_click(
    button: &gtk4::Button,
    sheet: std::rc::Weak<InboxSheet>,
    commands: [InboxCommand; 2],
) {
    button.connect_clicked(move |_| {
        let (sheet, commands) = (sheet.clone(), commands.to_vec());
        glib::idle_add_local_once(move || run_commands(&sheet, commands));
    });
}

/// The hairline between two rows.
fn separator() -> gtk4::Box {
    gtk4::Box::builder()
        .css_classes(["inbox-separator"])
        .build()
}

/// An app's waiting item: its project's icon, its title, app, and time, and its detail.
fn item_row(item: &AppItemRowView) -> gtk4::Box {
    let icon = project_icon(
        item.appearance.icon(),
        item.appearance.color(),
        PROJECT_ICON_PX,
    );
    let top = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(7)
        .build();
    let title = line_label(&item.title, "inbox-row-session");
    title.set_hexpand(true);
    top.append(&title);
    top.append(&line_label(&item.app_name, "inbox-row-title"));
    if !item.elapsed.is_empty() {
        top.append(&elapsed_pill(&item.elapsed, false));
    }
    let column = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .hexpand(true)
        .build();
    column.append(&top);
    if !item.detail.is_empty() {
        column.append(&line_label(&item.detail, "inbox-ask"));
    }
    if let Some(notice) = &item.notice {
        column.append(&line_label(notice, "inbox-notice"));
    }
    row_frame(&lit_mark(icon.upcast_ref(), false), &column, false)
}

/// `mark` lit amber behind, or coral when `errored`.
fn lit_mark(mark: &gtk4::Widget, errored: bool) -> gtk4::Box {
    mark.set_halign(gtk4::Align::Center);
    mark.set_valign(gtk4::Align::Center);
    let lit = gtk4::Box::builder()
        .valign(gtk4::Align::Start)
        .halign(gtk4::Align::Start)
        .hexpand(false)
        .width_request(LIT_MARK_PX)
        .height_request(LIT_MARK_PX)
        .css_classes([
            "inbox-row-mark",
            if errored { "errored" } else { "waiting" },
        ])
        .build();
    mark.set_hexpand(true);
    mark.set_vexpand(true);
    lit.append(mark);
    lit
}

fn row_frame(mark: &gtk4::Box, column: &gtk4::Box, errored: bool) -> gtk4::Box {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .css_classes(["inbox-row", if errored { "errored" } else { "waiting" }])
        .build();
    row.append(mark);
    row.append(column);
    row.set_cursor_from_name(Some("pointer"));
    row
}

fn elapsed_pill(elapsed: &str, errored: bool) -> gtk4::Label {
    let pill = gtk4::Label::builder()
        .label(elapsed)
        .valign(gtk4::Align::Center)
        .css_classes(["inbox-elapsed"])
        .build();
    set_class(&pill, "errored", errored);
    pill
}

fn line_label(text: &str, class: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes([class])
        .build()
}

/// The sheet's keys, which its footer lists whichever row is selected.
fn sheet_hints() -> Vec<mimux_gui::window_shell::palette::FooterHint> {
    mimux_gui::window_shell::agents::inbox::sheet_keys()
}

/// The last [`PEEK_LINES_SHOWN`] lines of `text`, without its trailing blank ones.
fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    lines[lines.len().saturating_sub(PEEK_LINES_SHOWN)..].join("\n")
}

/// The selected agent's last screen lines, framed above the rows, under a caption naming its
/// session.
struct InboxPeek {
    root: gtk4::Box,
    icon: gtk4::Box,
    session: gtk4::Label,
    lines: gtk4::Label,
}

impl InboxPeek {
    fn new() -> Self {
        let icon = gtk4::Box::builder().valign(gtk4::Align::Center).build();
        let session = gtk4::Label::builder()
            .css_classes(["inbox-peek-session"])
            .build();
        let caption = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(7)
            .css_classes(["inbox-peek-caption"])
            .build();
        caption.append(&icon);
        caption.append(&session);
        caption.append(&gtk4::Label::new(Some("last lines")));
        let lines = gtk4::Label::builder()
            .xalign(0.0)
            .yalign(1.0)
            .valign(gtk4::Align::End)
            .css_classes(["inbox-peek"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&lines)
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .css_classes(["inbox-peek-frame"])
            .build();
        root.append(&caption);
        root.append(&scroller);
        Self {
            root,
            icon,
            session,
            lines,
        }
    }

    fn show(&self, row: Option<&NeedsYouRow>, peek: Option<&PeekScreen>) {
        let Some(NeedsYouRow::Agent(agent)) = row else {
            self.root.set_visible(false);
            return;
        };
        self.root.set_visible(true);
        while let Some(child) = self.icon.first_child() {
            self.icon.remove(&child);
        }
        self.icon.append(&project_icon(
            agent.project.icon(),
            agent.project.color(),
            CAPTION_ICON_PX,
        ));
        self.session.set_label(agent.session.name().as_ref());
        let (lines, quiet) = match peek {
            Some(PeekScreen::Read(lines)) if lines.trim().is_empty() => {
                ("Its screen is empty".to_owned(), true)
            }
            Some(PeekScreen::Read(lines)) => (last_lines(lines), false),
            Some(PeekScreen::Failed(reason)) => {
                (format!("Couldn't read its screen: {reason}"), true)
            }
            Some(PeekScreen::Reading) | None => ("Reading its screen…".to_owned(), true),
        };
        self.lines.set_label(&lines);
        set_class(&self.lines, "quiet", quiet);
    }
}
