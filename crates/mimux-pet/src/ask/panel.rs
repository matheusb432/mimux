//! The Iced window around the answer form. Once the server takes the answers it waits for the agent
//! to move on, closing then, and shows the server's reason when it refuses them instead.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use iced::{
    Alignment, Color, Element, Event, Length, Padding, Subscription, Task,
    advanced::widget::{operate, operation::focusable},
    event, keyboard,
    keyboard::key::Named,
    widget::{
        Column, Row, button, column, container, mouse_area, operation, row, scrollable, space,
        text, text_input,
    },
    window,
};
use mimux_wire::agents::AgentAnswerRequest;

use super::{
    form::{Form, Input, OpenTab, Outcome, QuestionDraft, QuestionRow, ReviewRow, Tab},
    style,
};
use crate::{
    desk,
    lost_server::{LostServerStrip, StripMessage, faded},
    panel_window::{
        self, FocusLoss, Panel, PanelWindow, WindowMessage,
        place::Placement,
        style::{
            ALERT, CLAWD, DONE, FAINT, FONT, FONT_BOLD, INK, KeyPosition, MUTED, TEXT_SIZE, WELL,
            fill, key, rule,
        },
        truncated,
    },
    question::{Answer, PendingQuestion},
    report::SessionId,
    server_link::{AnswerReply, LostServer, ServerLink, ServerReach},
};

const PANEL_NAME: &str = "the answer panel";
const HEIGHT: f32 = 480.0;
const OTHER_INPUT_ID: &str = "other-text";
const NUMBER_WIDTH: f32 = 14.0;
const CHECK_PX: f32 = 16.0;
const CHOICE_SPACING: f32 = 10.0;
const RAIL_WIDTH: f32 = 172.0;
const RAIL_EDGE_PX: f32 = 4.0;
/// The room around a cursor-lit key, so lighting it moves nothing.
const CURSOR_INSET_PX: f32 = 4.0;
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Leaves the title bar room for its question count and close button.
const SESSION_LABEL_LENGTH_MAX: usize = 36;
/// A header that fits the rail beside its state.
const HEADER_LENGTH_MAX: usize = 12;

/// Everything the panel needs, read and checked before the window opens.
#[derive(Clone)]
pub struct PanelSetup {
    pub question: PendingQuestion,
    pub session_id: SessionId,
    pub link: Arc<ServerLink>,
    pub placement: Option<Placement>,
}

/// Where the answers stand once the form submits them.
enum Sending {
    /// The server has them and is typing them; the form waits meanwhile.
    Sent(AnswerReply),
    /// The server typed them; the panel closes once the agent moves on.
    Taken,
}

struct AnswerPanel {
    form: Form,
    question: PendingQuestion,
    session_id: SessionId,
    link: Arc<ServerLink>,
    window: PanelWindow,
    sending: Option<Sending>,
    /// Why the server's answer failed.
    status: Option<String>,
    /// Why the agent cannot be followed now: the server cannot reach its host.
    unobserved: Option<String>,
    /// While the link has lost the server, the form waits faded under the strip.
    lost: Option<LostServer>,
    strip: LostServerStrip,
    polled_at: Instant,
}

#[derive(Clone, Debug)]
enum Message {
    Window(WindowMessage),
    DragStarted,
    Form(Input),
    Polled,
    Strip(StripMessage),
}

pub fn run(setup: PanelSetup) -> anyhow::Result<()> {
    panel_window::run(
        move || AnswerPanel::boot(setup.clone()),
        desk::panel_scale_factor(),
    )
}

impl AnswerPanel {
    fn boot(setup: PanelSetup) -> (Self, Task<Message>) {
        let (window, open) = PanelWindow::open(
            PANEL_NAME,
            panel_window::WIDTH,
            HEIGHT,
            setup.placement,
            FocusLoss::Stays,
        );
        let panel = Self {
            form: Form::new(setup.question.clone()),
            question: setup.question,
            session_id: setup.session_id,
            link: setup.link,
            window,
            sending: None,
            status: None,
            unobserved: None,
            lost: None,
            strip: LostServerStrip::default(),
            polled_at: Instant::now(),
        };
        (panel, open.map(Message::Window))
    }

    /// Learns how a sent answer fared, and closes once the agent is seen to move on from the
    /// question; while it cannot be seen, the panel keeps the draft and says why.
    fn poll(&mut self) -> Task<Message> {
        self.window.request_focus();
        self.take_reply();
        self.polled_at = Instant::now();
        let state = self.link.state();
        self.strip.follow(&state.reach);
        (self.lost, self.unobserved) = match state.reach {
            ServerReach::Lost(lost) => (Some(lost), None),
            ServerReach::Connecting | ServerReach::Reached => (
                None,
                crate::ask::unobserved_host(&state.agents, &self.session_id),
            ),
        };
        if self.lost.is_none()
            && self.unobserved.is_none()
            && crate::ask::pending_question(&state.agents, &self.session_id, self.question.revision)
                .is_none()
        {
            return iced::exit();
        }
        Task::none()
    }

    fn take_reply(&mut self) {
        if let Some(Sending::Sent(reply)) = &mut self.sending
            && let Some(outcome) = reply.try_take()
        {
            match outcome {
                Ok(()) => self.sending = Some(Sending::Taken),
                Err(reason) => {
                    self.sending = None;
                    self.status = Some(reason);
                }
            }
        }
    }

    fn apply(&mut self, input: Input) -> Task<Message> {
        if (self.sending.is_some() || self.lost.is_some()) && input != Input::Cancel {
            return Task::none();
        }
        let was_other_text_focused = self.form.is_other_text_focused();
        match self.form.apply(input) {
            Outcome::Continue => {}
            Outcome::Submit(answers) => return self.submit(&answers),
            Outcome::Cancel => return iced::exit(),
        }
        match (was_other_text_focused, self.form.is_other_text_focused()) {
            (false, true) => operation::focus(OTHER_INPUT_ID),
            (true, false) => operate(focusable::unfocus()),
            _ => Task::none(),
        }
    }

    /// Sends the answers; the server types them only while the agent still asks this question.
    fn submit(&mut self, answers: &[Answer]) -> Task<Message> {
        let (Some(answer), Some(agent)) =
            (self.question.agent_answer(answers), self.session_id.agent())
        else {
            self.status =
                Some("These answers do not fit the question; answer in the terminal.".to_owned());
            return Task::none();
        };
        let reply = self.link.answer(AgentAnswerRequest {
            host: agent.host,
            conversation: agent.conversation,
            revision: self.question.revision,
            answer,
        });
        self.sending = Some(Sending::Sent(reply));
        self.status = None;
        Task::none()
    }

    fn title_bar(&self) -> Element<'_, Message> {
        let close = button(text("✕").size(TEXT_SIZE))
            .padding(Padding::from([2, 8]))
            .style(panel_window::style::close_button)
            .on_press(Message::Form(Input::Cancel));
        let title = container(
            row![
                text("?").font(FONT_BOLD).size(TEXT_SIZE).color(CLAWD),
                text(truncated(
                    self.form.session_label(),
                    SESSION_LABEL_LENGTH_MAX
                ))
                .font(FONT_BOLD)
                .size(TEXT_SIZE),
                text(asks(self.form.drafts().len()))
                    .size(TEXT_SIZE)
                    .color(MUTED),
                space::horizontal(),
                close,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([8, 10]).left(18))
        .width(Length::Fill);
        mouse_area(title).on_press(Message::DragStarted).into()
    }

    /// The session's questions down the left, each with whether it has an answer, then the
    /// review that submits them.
    fn rail(&self) -> Element<'_, Message> {
        let open_tab = self.form.tab();
        let questions = self.form.drafts().iter().enumerate().map(|(index, draft)| {
            let state = if draft.is_answered() {
                ("✓".to_owned(), DONE)
            } else {
                ("open".to_owned(), FAINT)
            };
            let tab = Tab::Question(index);
            rail_item(
                truncated(&draft.question().header, HEADER_LENGTH_MAX),
                state,
                open_tab == tab,
                tab,
            )
        });
        let unanswered_count = self
            .form
            .drafts()
            .iter()
            .filter(|draft| !draft.is_answered())
            .count();
        let submit_state = match unanswered_count {
            0 => ("ready".to_owned(), DONE),
            count => (format!("{count} left"), FAINT),
        };
        let submit = rail_item(
            "Submit".to_owned(),
            submit_state,
            open_tab == Tab::Review,
            Tab::Review,
        );
        container(Column::with_children(questions.chain([submit])).spacing(2))
            .padding(Padding::from([8, 0]))
            .width(RAIL_WIDTH)
            .height(Length::Fill)
            .style(fill(WELL))
            .into()
    }

    fn question_view<'a>(
        &self,
        index: usize,
        draft: &'a QuestionDraft,
        cursor: QuestionRow,
    ) -> Element<'a, Message> {
        let question = draft.question();
        let mut heading = Column::new()
            .spacing(2)
            .push(text(&question.question).font(FONT_BOLD).size(TEXT_SIZE));
        if question.multi_select {
            heading = heading.push(text("Pick any").size(TEXT_SIZE).color(FAINT));
        }
        let body = Column::new()
            .spacing(2)
            .push(container(heading).padding(Padding::default().bottom(10)));
        let is_last = index + 1 == self.form.drafts().len();
        let rows = draft
            .rows()
            .into_iter()
            .enumerate()
            .filter_map(|(row_index, row_kind)| {
                let is_cursor = row_kind == cursor;
                let on_press = Message::Form(Input::PickQuestionRow(row_kind));
                if row_kind == QuestionRow::Next {
                    return Some(next_row(is_last, is_cursor, on_press));
                }
                let content = question_row(draft, row_index, row_kind)?;
                Some(row_button(is_cursor, on_press, content))
            });
        body.extend(rows).into()
    }

    fn review_view(&self, cursor: ReviewRow) -> Element<'_, Message> {
        let mut body = Column::new()
            .spacing(12)
            .push(text("Review your answers").font(FONT_BOLD).size(TEXT_SIZE));
        for draft in self.form.drafts() {
            let answer = match draft.answer_summary() {
                Some(summary) => text(summary).size(TEXT_SIZE).color(INK),
                None => text("Not answered yet").size(TEXT_SIZE).color(FAINT),
            };
            body = body.push(
                column![
                    text(&draft.question().question)
                        .size(TEXT_SIZE)
                        .color(MUTED),
                    container(answer).padding(Padding::default().left(16)),
                ]
                .spacing(2),
            );
        }
        let is_complete = self.form.is_complete();
        let prompt = if is_complete {
            text("Ready to submit your answers?").color(INK)
        } else {
            text("Answer every question before submitting.").color(MUTED)
        };
        body = body.push(container(prompt.size(TEXT_SIZE)).padding(Padding::default().top(6)));
        let keys = ReviewRow::ALL.into_iter().map(|row_kind| {
            let position = match row_kind {
                ReviewRow::SubmitAnswers if is_complete => KeyPosition::Down,
                ReviewRow::SubmitAnswers | ReviewRow::Cancel => KeyPosition::Up,
            };
            let choice = key(
                text(row_kind.label()).size(TEXT_SIZE),
                position,
                Some(Message::Form(Input::PickReviewRow(row_kind))),
            );
            container(choice)
                .padding(CURSOR_INSET_PX)
                .style(style::lit(row_kind == cursor))
                .into()
        });
        body.push(Row::with_children(keys).spacing(4)).into()
    }

    fn key_hints(&self) -> &'static str {
        let is_multi_select = match self.form.open_tab() {
            OpenTab::Question { draft, .. } => draft.question().multi_select,
            OpenTab::Review { .. } => false,
        };
        if is_multi_select {
            "Enter or space toggles   ↑↓ move   Tab switches   Esc cancels"
        } else {
            "Enter selects   ↑↓ move   Tab switches   Esc cancels"
        }
    }

    fn footer(&self) -> Element<'_, Message> {
        let alert = self.unobserved.as_ref().or(self.status.as_ref());
        let line = match (alert, &self.sending) {
            (Some(alert), _) => text(alert.as_str()).color(ALERT),
            (None, Some(_)) => text("Typing your answers into the session…").color(MUTED),
            (None, None) => text(self.key_hints()).color(FAINT),
        };
        container(line.size(TEXT_SIZE))
            .padding(Padding::from([7, 18]))
            .width(Length::Fill)
            .into()
    }
}

impl Panel for AnswerPanel {
    type Message = Message;

    fn title(&self) -> String {
        format!("Question from {}", self.form.session_label())
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Window(message) => self.window.update(message).map(Message::Window),
            Message::DragStarted => self.window.drag(),
            Message::Polled => self.poll(),
            Message::Form(input) => self.apply(input),
            Message::Strip(message) => self.strip.update(message, &self.link).map(Message::Strip),
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let body = match self.form.open_tab() {
            OpenTab::Question {
                index,
                draft,
                cursor,
            } => self.question_view(index, draft, cursor),
            OpenTab::Review { cursor } => self.review_view(cursor),
        };
        let body = scrollable(container(body).padding(Padding::from([14, 18])))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::body_scroll);
        let form = row![self.rail(), body].height(Length::Fill);
        let Some(lost) = &self.lost else {
            return column![self.title_bar(), rule(), form, rule(), self.footer()].into();
        };
        let strip = container(self.strip.view(lost, self.polled_at).map(Message::Strip))
            .padding(Padding::from([10, 18]));
        column![
            self.title_bar(),
            rule(),
            strip,
            faded(column![form, rule(), self.footer()]),
        ]
        .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            PanelWindow::subscription().map(Message::Window),
            iced::time::every(POLL_INTERVAL).map(|_| Message::Polled),
            event::listen_with(key_message),
        ])
    }
}

fn asks(question_count: usize) -> String {
    match question_count {
        1 => "asks a question".to_owned(),
        count => format!("asks {count} questions"),
    }
}

/// One stop on the rail: its label and state, open on the face with a clay edge.
fn rail_item<'a>(
    label: String,
    (state, state_color): (String, Color),
    is_open: bool,
    tab: Tab,
) -> Element<'a, Message> {
    let edge = container(space::horizontal())
        .width(RAIL_EDGE_PX)
        .height(Length::Fill)
        .style(style::rail_edge(is_open));
    let label = text(label)
        .size(TEXT_SIZE)
        .font(if is_open { FONT_BOLD } else { FONT });
    let content = row![
        label,
        space::horizontal(),
        text(state).size(TEXT_SIZE).color(state_color),
    ]
    .align_y(Alignment::Center);
    button(
        row![
            edge,
            container(content)
                .padding(Padding::from([5, 14]).left(10))
                .width(Length::Fill),
        ]
        .height(Length::Shrink),
    )
    .padding(0)
    .width(Length::Fill)
    .style(style::rail_item(is_open))
    .on_press(Message::Form(Input::PickTab(tab)))
    .into()
}

/// An option or the typed answer: its number, its box, and its label over its detail.
fn question_row(
    draft: &QuestionDraft,
    row_index: usize,
    row_kind: QuestionRow,
) -> Option<Element<'_, Message>> {
    let question = draft.question();
    let (label, detail): (&str, Option<Element<'_, Message>>) = match row_kind {
        QuestionRow::Option(option_index) => {
            let option = question.options.get(option_index)?;
            let description = (!option.description.is_empty()).then(|| {
                text(&option.description)
                    .size(TEXT_SIZE)
                    .color(MUTED)
                    .into()
            });
            (&option.label, description)
        }
        QuestionRow::Other => {
            let input = text_input("Type an answer", draft.other_text())
                .id(OTHER_INPUT_ID)
                .on_input(|text| Message::Form(Input::OtherTextChanged(text)))
                .on_submit(Message::Form(Input::OtherTextSubmitted))
                .size(TEXT_SIZE)
                .padding(Padding::from([4, 8]))
                .style(style::other_input);
            let field = container(input).padding(Padding::default().top(4));
            ("Other", Some(field.into()))
        }
        QuestionRow::Next => return None,
    };
    let number = text((row_index + 1).to_string())
        .size(TEXT_SIZE)
        .color(FAINT)
        .width(NUMBER_WIDTH);
    let check = container(space::horizontal())
        .width(CHECK_PX)
        .height(CHECK_PX)
        .style(style::check(draft.is_picked(row_kind)));
    let lines = column![text(label).size(TEXT_SIZE)].push(detail).spacing(2);
    Some(
        row![
            number,
            container(check).padding(Padding::default().top(3)),
            lines
        ]
        .spacing(CHOICE_SPACING)
        .into(),
    )
}

/// The multi-select question's way on: a clay key at the right of its own row.
fn next_row<'a>(
    is_last_question: bool,
    is_cursor: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let label = if is_last_question {
        "Review answers"
    } else {
        "Next question"
    };
    let next = key(
        text(label).size(TEXT_SIZE),
        KeyPosition::Down,
        Some(on_press),
    );
    container(row![space::horizontal(), next])
        .padding(Padding::from([CURSOR_INSET_PX, 10.0]))
        .width(Length::Fill)
        .style(style::lit(is_cursor))
        .into()
}

fn row_button(
    is_cursor: bool,
    on_press: Message,
    content: Element<'_, Message>,
) -> Element<'_, Message> {
    button(container(content).padding(Padding::from([5, 0])))
        .padding(Padding::from([0, 10]))
        .width(Length::Fill)
        .style(style::row(is_cursor))
        .on_press(on_press)
        .into()
}

fn key_message(event: Event, status: event::Status, _window: window::Id) -> Option<Message> {
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    if key == keyboard::Key::Named(Named::Escape) {
        return Some(Message::Form(Input::Cancel));
    }
    if status == event::Status::Captured {
        return None;
    }
    let input = match key.as_ref() {
        keyboard::Key::Named(Named::ArrowUp) => Input::Up,
        keyboard::Key::Named(Named::ArrowDown) => Input::Down,
        keyboard::Key::Named(Named::ArrowLeft) => Input::PreviousTab,
        keyboard::Key::Named(Named::Tab) if modifiers.shift() => Input::PreviousTab,
        keyboard::Key::Named(Named::ArrowRight | Named::Tab) => Input::NextTab,
        keyboard::Key::Named(Named::Enter) => Input::Confirm,
        keyboard::Key::Named(Named::Space) => Input::Toggle,
        keyboard::Key::Character(character) => Input::Digit(character.parse().ok()?),
        _ => return None,
    };
    Some(Message::Form(input))
}
