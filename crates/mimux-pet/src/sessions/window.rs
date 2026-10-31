//! The dashboard's Iced window. It rereads the server's agents and usage every second, grows or
//! shrinks with the sessions it lists, and closes on Esc or as soon as it loses focus. Sessions
//! sit in groups by what they need from the user, each a line ending in a key that opens it in
//! mimux-gui; a card per tracked account shows its weekly and 5-hour windows below them. While the
//! server is lost, the lost-server strip heads the last board it read, faded.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use iced::{
    Alignment, Color, Element, Event, Length, Padding, Subscription, Task, event, keyboard,
    keyboard::key::Named,
    widget::{Column, Row, column, container, row, scrollable, space, text},
    window,
};
use mimux_models::{
    HostSession,
    agents::{AgentActivityRevision, RemoteHostAgentsObservation},
};

use super::{
    answer::{AnswerOutcome, open_answer_panel},
    board::{Board, CacheState, RowActivity, SessionGroup, SessionRow, UnreachableHost},
};
use crate::{
    accounts::home_directory,
    desk::{
        self, AccountUsage, DeskRequest, SendRequestError, TrackedUsage, UsageView, WindowView,
    },
    lost_server::{LostServerStrip, StripMessage, faded},
    panel_window::{
        self, FocusLoss, Panel, PanelWindow, WindowMessage,
        place::Placement,
        style::{
            ALERT, CLAWD, DONE, FAINT, FONT_BOLD, FRAME_HEIGHT_PX, INK, KeyPosition, LIP, MUTED,
            TEXT_SIZE, WARN, WELL, fill, hourglass, key, meter, open_outward,
        },
    },
    report::{Report, SessionId},
    server_link::{LinkState, LostServer, ServerLink, ServerReach, sessions::SessionReports},
};

const PANEL_NAME: &str = "the sessions dashboard";
const PADDING_X: f32 = 18.0;
const TITLE_HEIGHT: f32 = 44.0;
const TITLE_SIZE: f32 = 17.0;
const SMALL_SIZE: f32 = 13.0;
const ROW_HEIGHT: f32 = 30.0;
const HEADING_HEIGHT: f32 = 26.0;
/// The sessions' share of the window; more scroll.
const SESSIONS_HEIGHT_MAX: f32 = 8.0 * ROW_HEIGHT + 3.0 * HEADING_HEIGHT;
const COLUMN_GAP: f32 = 10.0;
const ACCOUNT_WIDTH: f32 = 50.0;
const CACHE_WIDTH: f32 = 130.0;
const USAGE_PADDING_TOP: f32 = 12.0;
const USAGE_PADDING_BOTTOM: f32 = 16.0;
const CARDS_PER_ROW: usize = 2;
const CARD_GAP: f32 = 10.0;
const CARD_PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const CARD_TOP_HEIGHT: f32 = 28.0;
const CARD_PERCENT_SIZE: f32 = 20.0;
const CARD_BAR_HEIGHT: f32 = 14.0;
const CARD_BAR_CELL_HEIGHT: f32 = 8.0;
const CARD_LINE_HEIGHT: f32 = 19.0;
const CARD_HEIGHT: f32 = CARD_PADDING.top
    + CARD_TOP_HEIGHT
    + CARD_BAR_HEIGHT
    + 2.0 * CARD_LINE_HEIGHT
    + CARD_PADDING.bottom;
const CARD_BAR_CELL_COUNT: u8 = 10;
const FIVE_HOUR_CELL_COUNT: u8 = 6;
const FIVE_HOUR_CELL_WIDTH: f32 = 4.0;
const CELL_GAP: f32 = 2.0;
/// What heads a lone account's card, which goes unnamed as everywhere.
const LONE_ACCOUNT_LABEL: &str = "This week";
const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// Rereads the link often enough that the strip's countdown changes on time.
const LOST_REFRESH_INTERVAL: Duration = Duration::from_millis(250);
const STRIP_GAP: f32 = 10.0;

/// Everything the dashboard needs, found before the window opens.
#[derive(Clone)]
pub struct DashboardSetup {
    pub link: Arc<ServerLink>,
    /// Where the running pet takes the requests that open sessions.
    pub runtime_directory: PathBuf,
    /// Clawd's window and monitor, where the dashboard and the answer panels it opens go.
    pub placement: Option<Placement>,
    /// The sessions the pet counted on its done badge when it opened the dashboard.
    pub done_session_ids: BTreeSet<SessionId>,
    pub scale_factor: f32,
}

struct Dashboard {
    setup: DashboardSetup,
    mapper: SessionReports,
    reports: BTreeMap<SessionId, Report>,
    board: Board,
    window: PanelWindow,
    height: f32,
    status: Option<&'static str>,
    /// Whether the board came from a server that answered, and so shows faded while it is lost.
    is_board_served: bool,
    lost: Option<LostServer>,
    strip: LostServerStrip,
    refreshed_at: Instant,
}

#[derive(Clone, Debug)]
enum Message {
    Window(WindowMessage),
    CloseRequested,
    Refreshed,
    AnswerPressed {
        session_id: SessionId,
        revision: AgentActivityRevision,
    },
    OpenPressed(HostSession),
    Strip(StripMessage),
}

pub fn run(setup: DashboardSetup) -> anyhow::Result<()> {
    let scale_factor = setup.scale_factor;
    panel_window::run(move || Dashboard::boot(setup.clone()), scale_factor)
}

/// The sessions' height before it scrolls: a heading per group and a line per session, or one
/// line for the empty note.
#[expect(
    clippy::cast_precision_loss,
    reason = "a board holds a handful of groups and sessions"
)]
fn sessions_height(group_count: usize, row_count: usize) -> f32 {
    if row_count == 0 {
        return ROW_HEIGHT;
    }
    group_count as f32 * HEADING_HEIGHT + row_count as f32 * ROW_HEIGHT
}

/// How many rows of cards the usage takes: a card per account, or one for why there is none.
fn card_row_count(usage: &TrackedUsage) -> usize {
    match usage {
        TrackedUsage::Unavailable(_) => 1,
        TrackedUsage::Accounts(accounts) => accounts.len().div_ceil(CARDS_PER_ROW).max(1),
    }
}

/// The window height that fits the title, the sessions (scrolling past a limit), and the usage
/// cards, so the panel never shows empty space.
#[expect(
    clippy::cast_precision_loss,
    reason = "the usage holds a few rows of cards"
)]
fn window_height(sessions_height: f32, card_row_count: usize) -> f32 {
    let card_row_count = card_row_count as f32;
    TITLE_HEIGHT
        + sessions_height.min(SESSIONS_HEIGHT_MAX)
        + USAGE_PADDING_TOP
        + card_row_count * CARD_HEIGHT
        + (card_row_count - 1.0) * CARD_GAP
        + USAGE_PADDING_BOTTOM
        + FRAME_HEIGHT_PX
}

fn board_sessions_height(board: &Board) -> f32 {
    sessions_height(board.groups().count(), board.rows.len())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a server watches a handful of hosts"
)]
fn board_height(board: &Board) -> f32 {
    // Host lines sit below the sessions, outside their scrolling.
    let unreachable_height = board.unreachable_hosts.len() as f32 * ROW_HEIGHT;
    window_height(board_sessions_height(board), card_row_count(&board.usage)) + unreachable_height
}

impl Dashboard {
    fn boot(setup: DashboardSetup) -> (Self, Task<Message>) {
        let mut mapper = SessionReports::default();
        let state = setup.link.state();
        let (reports, board) = Self::read_board(&mut mapper, &setup, &state);
        let is_board_served = state.reach == ServerReach::Reached;
        let lost = lost_server(&state.reach);
        let strip = LostServerStrip::default();
        let height = content_height(&board, lost.is_some().then_some(&strip), is_board_served);
        let (window, open) = PanelWindow::open(
            PANEL_NAME,
            panel_window::WIDTH,
            height,
            setup.placement,
            FocusLoss::Closes,
        );
        let dashboard = Self {
            setup,
            mapper,
            reports,
            board,
            window,
            height,
            status: None,
            is_board_served,
            lost,
            strip,
            refreshed_at: Instant::now(),
        };
        (dashboard, open.map(Message::Window))
    }

    /// The agents in `state` as reports, and the board they and its usage make. A lost server
    /// shows no sessions and says so for usage.
    fn read_board(
        mapper: &mut SessionReports,
        setup: &DashboardSetup,
        state: &LinkState,
    ) -> (BTreeMap<SessionId, Report>, Board) {
        let now = SystemTime::now();
        let reports = mapper.reports(&state.agents);
        let usage = match &state.reach {
            ServerReach::Lost(_) => TrackedUsage::LOST,
            ServerReach::Connecting | ServerReach::Reached => {
                TrackedUsage::from_server(state.usage.as_ref(), now)
            }
        };
        let mut board = Board::new(
            &reports,
            &setup.done_session_ids,
            usage,
            home_directory().as_deref(),
            now,
        );
        board.unreachable_hosts = state
            .agents
            .remote_hosts
            .iter()
            .filter_map(|remote| match &remote.observation {
                RemoteHostAgentsObservation::Unreachable(reason) => Some(UnreachableHost {
                    host: remote.host.to_string(),
                    reason: reason.clone(),
                }),
                RemoteHostAgentsObservation::Pending | RemoteHostAgentsObservation::Observed(_) => {
                    None
                }
            })
            .collect();
        (reports, board)
    }

    /// Rereads the link; while it has lost the server, the last board stays as it was.
    fn refresh(&mut self) {
        let state = self.setup.link.state();
        self.refreshed_at = Instant::now();
        self.strip.follow(&state.reach);
        self.lost = lost_server(&state.reach);
        if self.lost.is_some() {
            return;
        }
        (self.reports, self.board) = Self::read_board(&mut self.mapper, &self.setup, &state);
        self.is_board_served = state.reach == ServerReach::Reached;
    }

    fn content_height(&self) -> f32 {
        content_height(
            &self.board,
            self.lost.is_some().then_some(&self.strip),
            self.is_board_served,
        )
    }

    /// Asks the running pet to open `session` in mimux-gui, stamped with the X server's time so
    /// mimux-gui's window may take the focus, and closes the dashboard, its job done.
    fn open(&mut self, session: HostSession) -> Task<Message> {
        let request = DeskRequest::OpenSession {
            session,
            time_ms: self.window.server_time(),
        };
        match desk::send_request(&self.setup.runtime_directory, &request) {
            Ok(()) => iced::exit(),
            Err(error) => {
                eprintln!("could not ask Clawd to open a session: {error:#}");
                self.status = Some(match error {
                    SendRequestError::NotRunning => "Clawd is not running",
                    SendRequestError::Unreachable(_) => "Could not reach Clawd",
                });
                Task::none()
            }
        }
    }

    /// Opens the answer panel beside Clawd and closes the dashboard, its job done.
    fn answer(&mut self, session_id: &SessionId, revision: AgentActivityRevision) -> Task<Message> {
        match open_answer_panel(&self.reports, session_id, revision, self.setup.placement) {
            Ok(AnswerOutcome::Opened) => iced::exit(),
            Ok(AnswerOutcome::Gone) => {
                self.status = Some("That question is no longer waiting");
                self.refresh();
                Task::none()
            }
            Err(error) => {
                eprintln!("{error:#}");
                self.status = Some("Could not open the answer panel");
                Task::none()
            }
        }
    }

    /// The title, with why the last answer failed or else how many sessions are open at its right.
    fn title_bar(&self) -> Element<'_, Message> {
        let aside = match (self.status, &self.lost) {
            (Some(status), _) => word(status, ALERT),
            (None, Some(_)) => word("", FAINT),
            (None, None) => word_owned(format!("{} open", self.board.rows.len()), FAINT),
        };
        container(
            row![
                text("Sessions").font(FONT_BOLD).size(TITLE_SIZE),
                space::horizontal(),
                aside,
            ]
            .align_y(Alignment::Center),
        )
        .height(TITLE_HEIGHT)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
    }

    /// Each host whose sessions are unknown, with why.
    fn unreachable_hosts(&self) -> Element<'_, Message> {
        Column::with_children(self.board.unreachable_hosts.iter().map(|unreachable| {
            line(
                row![
                    word(&unreachable.host, INK).font(FONT_BOLD),
                    small(&unreachable.reason, ALERT)
                ]
                .spacing(COLUMN_GAP)
                .align_y(Alignment::Center),
                ROW_HEIGHT,
            )
        }))
        .into()
    }

    fn sessions(&self) -> Element<'_, Message> {
        if self.board.rows.is_empty() {
            return line(word("No Claude Code sessions are open", FAINT), ROW_HEIGHT);
        }
        let groups = Column::with_children(self.board.groups().flat_map(|(group, rows)| {
            std::iter::once(group_heading(group)).chain(rows.iter().map(session_line))
        }));
        let height = board_sessions_height(&self.board);
        if height > SESSIONS_HEIGHT_MAX {
            scrollable(groups).height(SESSIONS_HEIGHT_MAX).into()
        } else {
            groups.into()
        }
    }
}

impl Panel for Dashboard {
    type Message = Message;

    fn title(&self) -> String {
        "Sessions".to_owned()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Window(message) => self.window.update(message).map(Message::Window),
            Message::CloseRequested => iced::exit(),
            Message::Refreshed => {
                self.window.request_focus();
                self.refresh();
                let height = self.content_height();
                if (height - self.height).abs() < f32::EPSILON {
                    return Task::none();
                }
                self.height = height;
                self.window.resize(height)
            }
            Message::AnswerPressed {
                session_id,
                revision,
            } => self.answer(&session_id, revision),
            Message::OpenPressed(session) => self.open(session),
            Message::Strip(message) => {
                let task = self
                    .strip
                    .update(message, &self.setup.link)
                    .map(Message::Strip);
                let height = self.content_height();
                if (height - self.height).abs() < f32::EPSILON {
                    return task;
                }
                self.height = height;
                Task::batch([task, self.window.resize(height)])
            }
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let board = column![
            self.sessions(),
            self.unreachable_hosts(),
            container(usage_view(&self.board.usage)).padding(
                Padding::ZERO
                    .top(USAGE_PADDING_TOP)
                    .bottom(USAGE_PADDING_BOTTOM)
            ),
        ];
        let content = match &self.lost {
            None => column![self.title_bar(), board],
            Some(lost) => {
                let strip = container(self.strip.view(lost, self.refreshed_at).map(Message::Strip))
                    .padding(Padding::ZERO.bottom(STRIP_GAP));
                let content = column![self.title_bar(), strip];
                if self.is_board_served {
                    content.push(faded(board))
                } else {
                    content
                }
            }
        };
        content.padding(Padding::from([0.0, PADDING_X])).into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let refresh_interval = if self.lost.is_some() {
            LOST_REFRESH_INTERVAL
        } else {
            REFRESH_INTERVAL
        };
        Subscription::batch([
            PanelWindow::subscription().map(Message::Window),
            iced::time::every(refresh_interval).map(|_| Message::Refreshed),
            event::listen_with(key_message),
        ])
    }
}

fn line<'a>(content: impl Into<Element<'a, Message>>, height: f32) -> Element<'a, Message> {
    container(content)
        .height(height)
        .width(Length::Fill)
        .align_y(Alignment::Center)
        .into()
}

fn word(content: &str, color: Color) -> iced::widget::Text<'_> {
    text(content).size(TEXT_SIZE).color(color)
}

fn word_owned<'a>(content: String, color: Color) -> iced::widget::Text<'a> {
    text(content).size(TEXT_SIZE).color(color)
}

fn small<'a>(content: impl text::IntoFragment<'a>, color: Color) -> iced::widget::Text<'a> {
    text(content).size(SMALL_SIZE).color(color)
}

/// A group's heading in its color; the cooling group's wears Clawd's hourglass.
fn group_heading<'a>(group: SessionGroup) -> Element<'a, Message> {
    let (label, color) = match group {
        SessionGroup::Asking => ("Asking you", CLAWD),
        SessionGroup::Done => ("Done while you were away", DONE),
        SessionGroup::Cooling => ("Cache cooling", WARN),
        SessionGroup::Rest => ("Working and idle", MUTED),
    };
    let mark = (group == SessionGroup::Cooling).then(hourglass);
    container(
        Row::new()
            .push(mark)
            .push(small(label, color).font(FONT_BOLD))
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .height(HEADING_HEIGHT)
    .align_y(Alignment::End)
    .into()
}

/// The window height that fits what the dashboard shows: the board, under the `lost` strip while
/// the server is lost, or the strip alone when no server answered since the dashboard opened.
fn content_height(board: &Board, lost: Option<&LostServerStrip>, is_board_served: bool) -> f32 {
    let Some(strip) = lost else {
        return board_height(board);
    };
    let strip = strip.height() + STRIP_GAP;
    if is_board_served {
        board_height(board) + strip
    } else {
        TITLE_HEIGHT + strip + FRAME_HEIGHT_PX
    }
}

fn lost_server(reach: &ServerReach) -> Option<LostServer> {
    match reach {
        ServerReach::Lost(lost) => Some(lost.clone()),
        ServerReach::Connecting | ServerReach::Reached => None,
    }
}

/// One session on one line: its label, its title, its account, its cache or its Answer key, and
/// the key that opens it in mimux-gui.
fn session_line(session: &SessionRow) -> Element<'_, Message> {
    let title = match (session.group, &session.title) {
        (SessionGroup::Rest, Some(title)) => format!("{}: {title}", session.activity.label()),
        (SessionGroup::Rest, None) => session.activity.label().to_owned(),
        (_, title) => title.clone().unwrap_or_default(),
    };
    let account = session.account.as_deref().unwrap_or_default();
    let cache: Element<'_, Message> = match &session.activity {
        RowActivity::Asking {
            answer: Some(revision),
        } => key(
            text("Answer").size(TEXT_SIZE),
            KeyPosition::Down,
            Some(Message::AnswerPressed {
                session_id: session.session_id.clone(),
                revision: *revision,
            }),
        ),
        _ => cache_view(&session.cache),
    };
    line(
        row![
            row![
                word(&session.label, INK).font(FONT_BOLD),
                small(title, MUTED)
            ]
            .spacing(COLUMN_GAP)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            word(account, MUTED).width(ACCOUNT_WIDTH),
            container(cache).width(CACHE_WIDTH).align_x(Alignment::End),
            key(
                open_outward(),
                KeyPosition::Up,
                Some(Message::OpenPressed(session.session.clone())),
            ),
        ]
        .spacing(COLUMN_GAP)
        .align_y(Alignment::Center),
        ROW_HEIGHT,
    )
}

/// How long a session's prompt cache stays warm, in `WARN` while it cools.
fn cache_view(cache: &CacheState) -> Element<'_, Message> {
    match cache {
        CacheState::Cold => small("cold", FAINT).into(),
        CacheState::Warm {
            cells_filled,
            remaining,
            is_cooling,
        } => {
            let (fill_color, remaining) = if *is_cooling {
                (WARN, small(remaining, WARN).font(FONT_BOLD))
            } else {
                (CLAWD, small(remaining, MUTED))
            };
            row![meter(*cells_filled, fill_color), remaining]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
        }
    }
}

/// Each tracked account's card, two to a row; an odd last card takes its row.
fn usage_view(usage: &TrackedUsage) -> Element<'_, Message> {
    let accounts = match usage {
        TrackedUsage::Unavailable(message) => return unavailable_card("Usage", message),
        TrackedUsage::Accounts(accounts) => accounts,
    };
    let is_named = usage.is_named();
    let rows = accounts.chunks(CARDS_PER_ROW).map(|pair| {
        Row::with_children(pair.iter().map(|account| account_card(account, is_named)))
            .spacing(CARD_GAP)
            .into()
    });
    Column::with_children(rows).spacing(CARD_GAP).into()
}

fn account_card(account: &AccountUsage, is_named: bool) -> Element<'_, Message> {
    let name = if is_named {
        account.account.name.as_str()
    } else {
        LONE_ACCOUNT_LABEL
    };
    match &account.view {
        UsageView::Unavailable(message) => unavailable_card(name, message),
        UsageView::Windows {
            five_hour,
            seven_day,
        } => card(column![
            card_top(name, seven_day),
            card_bar(seven_day),
            card_week_line(seven_day),
            card_five_hour_line(five_hour),
        ]),
    }
}

fn card<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding(CARD_PADDING)
        .width(Length::Fill)
        .height(CARD_HEIGHT)
        .style(fill(WELL))
        .into()
}

fn unavailable_card<'a>(name: &'a str, message: &'a str) -> Element<'a, Message> {
    card(column![
        line(word(name, INK).font(FONT_BOLD), CARD_TOP_HEIGHT),
        small(message, MUTED),
    ])
}

/// The card's name, with the weekly percentage large at its right.
fn card_top<'a>(name: &'a str, seven_day: &WindowView) -> Element<'a, Message> {
    let percent = match seven_day {
        WindowView::Sampled { used, .. } => text(used.label())
            .font(FONT_BOLD)
            .size(CARD_PERCENT_SIZE)
            .color(usage_color(used.is_nearly_spent(), INK)),
        WindowView::Updating => small("updating", FAINT),
        WindowView::Unknown => small("not reported", FAINT),
    };
    line(
        row![
            word(name, INK).font(FONT_BOLD),
            space::horizontal(),
            percent
        ]
        .align_y(Alignment::Center),
        CARD_TOP_HEIGHT,
    )
}

/// The weekly window as ten cells across the card.
fn card_bar<'a>(seven_day: &WindowView) -> Element<'a, Message> {
    let (filled_cell_count, fill_color) = match seven_day {
        WindowView::Sampled { used, .. } => (
            cells_filled(used.share(), CARD_BAR_CELL_COUNT),
            usage_color(used.is_nearly_spent(), CLAWD),
        ),
        WindowView::Updating | WindowView::Unknown => (0, CLAWD),
    };
    let cells = (0..CARD_BAR_CELL_COUNT).map(|index| {
        container(space::horizontal())
            .width(Length::Fill)
            .height(CARD_BAR_CELL_HEIGHT)
            .style(fill(if index < filled_cell_count {
                fill_color
            } else {
                LIP
            }))
            .into()
    });
    line(Row::with_children(cells).spacing(CELL_GAP), CARD_BAR_HEIGHT)
}

fn card_week_line<'a>(seven_day: &WindowView) -> Element<'a, Message> {
    let resets_in = match seven_day {
        WindowView::Sampled {
            resets_in: Some(resets_in),
            ..
        } => Some(small(format!("resets in {resets_in}"), FAINT)),
        WindowView::Sampled {
            resets_in: None, ..
        }
        | WindowView::Updating
        | WindowView::Unknown => None,
    };
    line(
        row![small("of the week", FAINT), space::horizontal()].push(resets_in),
        CARD_LINE_HEIGHT,
    )
}

/// The 5-hour window: a small meter, its percentage, and when it resets.
fn card_five_hour_line<'a>(five_hour: &WindowView) -> Element<'a, Message> {
    let content = match five_hour {
        WindowView::Sampled { used, resets_in } => row![
            small("5h", MUTED),
            five_hour_meter(used.share(), used.is_nearly_spent()),
            small(used.label(), usage_color(used.is_nearly_spent(), INK)).font(FONT_BOLD),
            space::horizontal(),
        ]
        .push(
            resets_in
                .as_ref()
                .map(|resets_in| small(format!("resets in {resets_in}"), FAINT)),
        ),
        WindowView::Updating => row![small("5h", MUTED), small("updating", FAINT)],
        WindowView::Unknown => row![small("5h", MUTED), small("not reported", FAINT)],
    };
    line(
        content.spacing(6).align_y(Alignment::Center),
        CARD_LINE_HEIGHT,
    )
}

fn five_hour_meter<'a>(share: f32, is_nearly_spent: bool) -> Element<'a, Message> {
    let filled_cell_count = cells_filled(share, FIVE_HOUR_CELL_COUNT);
    let fill_color = usage_color(is_nearly_spent, CLAWD);
    Row::with_children((0..FIVE_HOUR_CELL_COUNT).map(|index| {
        container(space::horizontal())
            .width(FIVE_HOUR_CELL_WIDTH)
            .height(CARD_BAR_CELL_HEIGHT)
            .style(fill(if index < filled_cell_count {
                fill_color
            } else {
                LIP
            }))
            .into()
    }))
    .spacing(CELL_GAP)
    .into()
}

/// How many of `cell_count` cells a share used, from 0 to 1, fills to the nearest cell.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the share is clamped to 0..=1, so the count stays within the cells"
)]
fn cells_filled(share: f32, cell_count: u8) -> u8 {
    let share = if share.is_nan() {
        0.0
    } else {
        share.clamp(0.0, 1.0)
    };
    (share * f32::from(cell_count)).round() as u8
}

/// `ALERT` once the window is nearly spent, else `color`.
fn usage_color(is_nearly_spent: bool, color: Color) -> Color {
    if is_nearly_spent { ALERT } else { color }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "event::listen_with hands each event over by value"
)]
fn key_message(event: Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Escape),
            ..
        }) => Some(Message::CloseRequested),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_grows_with_sessions_and_groups_up_to_the_scrolling_limit() {
        let one = window_height(sessions_height(1, 1), 1);
        let two = window_height(sessions_height(1, 2), 1);
        let two_groups = window_height(sessions_height(2, 2), 1);

        assert!((two - one - ROW_HEIGHT).abs() < f32::EPSILON);
        assert!((two_groups - two - HEADING_HEIGHT).abs() < f32::EPSILON);
        assert!(
            (window_height(sessions_height(4, 40), 1) - window_height(SESSIONS_HEIGHT_MAX, 1))
                .abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn no_sessions_keeps_one_line_for_the_empty_note() {
        assert!((sessions_height(0, 0) - ROW_HEIGHT).abs() < f32::EPSILON);
    }

    #[test]
    fn accounts_take_a_row_of_cards_for_every_two() {
        let unavailable = TrackedUsage::Unavailable("Loading usage");
        let heights: Vec<f32> = [1, 2, 3]
            .map(|card_rows| window_height(ROW_HEIGHT, card_rows))
            .into();

        assert_eq!(card_row_count(&unavailable), 1);
        assert!((heights[1] - heights[0] - CARD_HEIGHT - CARD_GAP).abs() < f32::EPSILON);
        assert!((heights[2] - heights[1] - CARD_HEIGHT - CARD_GAP).abs() < f32::EPSILON);
    }

    #[test]
    fn a_meter_fills_cells_to_the_nearest_share() {
        assert_eq!(cells_filled(0.41, FIVE_HOUR_CELL_COUNT), 2);
        assert_eq!(cells_filled(0.93, CARD_BAR_CELL_COUNT), 9);
        assert_eq!(cells_filled(1.0, FIVE_HOUR_CELL_COUNT), 6);
        assert_eq!(cells_filled(-0.5, CARD_BAR_CELL_COUNT), 0);
        assert_eq!(cells_filled(f32::NAN, CARD_BAR_CELL_COUNT), 0);
    }
}
