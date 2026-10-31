//! The strip the sessions dashboard and the answer panel show along their top while their link
//! has lost Mimux's server, after the MUX-0327 round's Compact strip pick: mimux-gui's plug, what
//! happened, Retry now and Start server, the retry countdown with what happens meanwhile, and the
//! raw cause behind Details. What the panel showed before waits faded beneath it.

mod start;

use std::time::Instant;

use iced::{
    Alignment, Color, Element, Length, Padding, Task,
    widget::{Column, button, container, opaque, row, space, stack, text},
};

use self::start::{ServerStart, StartNotice};
use crate::{
    panel_window::{
        style::{
            ALERT, FACE, FAINT, FONT_BOLD, INK, KeyPosition, LINE_PX, MUTED, TEXT_SIZE, WARN, WELL,
            chevron, fill, key, plug,
        },
        truncated,
    },
    server_link::{LostReason, LostServer, ServerLink, ServerReach},
};

const SMALL_SIZE: f32 = 13.0;
const EDGE_PX: f32 = 4.0;
const PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 9.0,
    left: 10.0,
};
const LINE_GAP: f32 = 6.0;
const HEAD_HEIGHT: f32 = 30.0;
const DETAILS_LINE_COUNT: u16 = 3;
const DETAILS_LINE_PX: f32 = 18.0;
/// What fits the Details lines at the panels' width, wrapped at words.
const CAUSE_LENGTH_MAX: usize = 180;
/// What fits the notice's one line; the log keeps the whole message.
const NOTICE_LENGTH_MAX: usize = 68;
/// How much of the panel's face covers what waits beneath the strip.
const FADE_ALPHA: f32 = 0.68;

#[derive(Clone, Debug)]
pub enum StripMessage {
    RetryNow,
    StartServer,
    StartEnded(ServerStart),
    DetailsToggled,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum StartState {
    #[default]
    Idle,
    Starting,
    Ended(StartNotice),
}

#[derive(Debug, Default)]
pub struct LostServerStrip {
    start: StartState,
    is_details_shown: bool,
}

impl LostServerStrip {
    pub fn update(&mut self, message: StripMessage, link: &ServerLink) -> Task<StripMessage> {
        match message {
            StripMessage::RetryNow => link.retry_now(),
            StripMessage::StartServer if self.start != StartState::Starting => {
                self.start = StartState::Starting;
                return Task::perform(start::start_service(), StripMessage::StartEnded);
            }
            StripMessage::StartServer => {}
            StripMessage::StartEnded(start) => {
                eprintln!("starting the Mimux service: {start:?}");
                if start.retries() {
                    link.retry_now();
                }
                self.start = StartState::Ended(start.notice());
            }
            StripMessage::DetailsToggled => self.is_details_shown = !self.is_details_shown,
        }
        Task::none()
    }

    /// Forgets a finished start and folds Details once the server answers again.
    pub fn follow(&mut self, reach: &ServerReach) {
        if !matches!(reach, ServerReach::Lost(_)) {
            *self = Self::default();
        }
    }

    /// The strip's height, which the dashboard sizes its window by.
    pub fn height(&self) -> f32 {
        let notice = match self.start {
            StartState::Ended(_) => LINE_GAP + LINE_PX,
            StartState::Idle | StartState::Starting => 0.0,
        };
        let details = if self.is_details_shown {
            LINE_GAP + f32::from(DETAILS_LINE_COUNT) * DETAILS_LINE_PX
        } else {
            0.0
        };
        PADDING.top + HEAD_HEIGHT + LINE_GAP + LINE_PX + notice + details + PADDING.bottom
    }

    pub fn view<'a>(&'a self, lost: &'a LostServer, now: Instant) -> Element<'a, StripMessage> {
        let mut lines = Column::new()
            .spacing(LINE_GAP)
            .push(self.head(lost.reason))
            .push(self.countdown_line(lost, now));
        if let StartState::Ended(notice) = &self.start {
            let (message, color) = match notice {
                StartNotice::Waiting(message) => ((*message).to_owned(), MUTED),
                StartNotice::Failure(message) => (truncated(message, NOTICE_LENGTH_MAX), ALERT),
            };
            lines = lines.push(line(small(message, color), LINE_PX));
        }
        if self.is_details_shown {
            lines = lines.push(
                container(small(truncated(&lost.cause, CAUSE_LENGTH_MAX), INK))
                    .height(f32::from(DETAILS_LINE_COUNT) * DETAILS_LINE_PX),
            );
        }
        let edge = container(space::horizontal())
            .width(EDGE_PX)
            .height(Length::Fill)
            .style(fill(WARN));
        container(row![edge, container(lines).padding(PADDING)])
            .width(Length::Fill)
            .height(self.height())
            .style(fill(WELL))
            .into()
    }

    /// The plug and what happened, with the keys at the right.
    fn head(&self, reason: LostReason) -> Element<'_, StripMessage> {
        let title = match reason {
            LostReason::Down => "Lost the Mimux server",
            LostReason::Outdated => "Mimux's server is older than Clawd",
        };
        let retry = key(
            text("Retry now").size(TEXT_SIZE),
            KeyPosition::Down,
            Some(StripMessage::RetryNow),
        );
        let start = (reason == LostReason::Down).then(|| {
            let (label, on_press) = match self.start {
                StartState::Starting => ("Starting…", None),
                StartState::Idle | StartState::Ended(_) => {
                    ("Start server", Some(StripMessage::StartServer))
                }
            };
            key(text(label).size(TEXT_SIZE), KeyPosition::Up, on_press)
        });
        line(
            row![
                plug(),
                text(title).font(FONT_BOLD).size(TEXT_SIZE).color(INK),
                space::horizontal(),
                row![retry].push(start).spacing(6),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            HEAD_HEIGHT,
        )
    }

    /// When the link tries again and what happens meanwhile, with Details at the right.
    fn countdown_line<'a>(&self, lost: &'a LostServer, now: Instant) -> Element<'a, StripMessage> {
        let meanwhile = match lost.reason {
            LostReason::Down => " · your sessions keep running",
            LostReason::Outdated => " · update Mimux and restart its server",
        };
        let details = button(
            row![small("Details", FAINT), chevron(self.is_details_shown)]
                .spacing(6)
                .align_y(Alignment::Center),
        )
        .padding(0)
        .style(|_theme, _status| button::Style::default())
        .on_press(StripMessage::DetailsToggled);
        line(
            row![
                small(retry_countdown(lost.retry_at, now), FAINT),
                small(meanwhile, MUTED),
                space::horizontal(),
                details,
            ]
            .align_y(Alignment::Center),
            LINE_PX,
        )
    }
}

/// `content` faded under the strip, taking no pointer input until the server answers.
pub fn faded<'a, Message: 'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let cover = container(space::horizontal())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(fill(Color {
            a: FADE_ALPHA,
            ..FACE
        }));
    stack![content.into(), opaque(cover)].into()
}

/// `retrying in 4 s` until `retry_at`, rounding up, then `retrying…` while the attempt runs.
fn retry_countdown(retry_at: Instant, now: Instant) -> String {
    let remaining = retry_at.saturating_duration_since(now);
    if remaining.is_zero() {
        return "retrying…".to_owned();
    }
    let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
    format!("retrying in {seconds} s")
}

fn line<'a>(
    content: impl Into<Element<'a, StripMessage>>,
    height: f32,
) -> Element<'a, StripMessage> {
    container(content)
        .height(height)
        .width(Length::Fill)
        .align_y(Alignment::Center)
        .into()
}

fn small<'a>(content: impl text::IntoFragment<'a>, color: Color) -> text::Text<'a> {
    text(content).size(SMALL_SIZE).color(color)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_countdown_rounds_up_to_whole_seconds_then_says_it_is_retrying() {
        let now = Instant::now();

        assert_eq!(
            retry_countdown(now + Duration::from_millis(2_100), now),
            "retrying in 3 s"
        );
        assert_eq!(
            retry_countdown(now + Duration::from_secs(5), now),
            "retrying in 5 s"
        );
        assert_eq!(retry_countdown(now, now), "retrying…");
        assert_eq!(
            retry_countdown(now, now + Duration::from_secs(1)),
            "retrying…"
        );
    }
}
