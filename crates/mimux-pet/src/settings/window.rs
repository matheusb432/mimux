//! The settings window's Iced view: a rail of sections beside the open one, which shows over a
//! preview of what it changes. It rereads the pet's published settings and the shared usage a few
//! times a second, sends each pick to the pet, and shows the pick at once until the pet publishes
//! it. It stays open while another window has the focus; Esc or its close button closes it.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use iced::{
    Alignment, Background, Color, Element, Event, Length, Padding, Shadow, Subscription, Task,
    Theme, event, keyboard,
    keyboard::key::Named,
    widget::{
        Column, Row, button, column, container, image, mouse_area, row, scrollable, space, text,
    },
    window,
};
use mimux_client::local_server;
use mimux_models::agents::{RemoteHostAgents, RemoteHostAgentsObservation};

use super::preview::{self, Picture};
use crate::{
    accounts::{AccountName, display_home, display_under_home, home_directory},
    desk::{
        self, AccountUsage, AccountVisibility, AccountsShown, Attachment, DeskRequest,
        DeskSettings, FloorChoice, Scale, SendRequestError, TrackedUsage, UsageView, WalkingChoice,
        WidgetPreview, WidgetScale, WidgetStyle, WindowView,
    },
    panel_window::{
        self, FocusLoss, Panel, PanelWindow, WindowMessage,
        place::Placement,
        style::{
            ALERT, CLAWD, FACE, FAINT, FONT_BOLD, FRAME_HEIGHT_PX, INK, KeyPosition, LIP, LIP_PX,
            MUTED, TEXT_SIZE, WELL, close_button, fill, filled, key, meter, rule, square, switch,
        },
        truncated,
    },
    server_link::{ServerLink, ServerReach},
};

const PANEL_NAME: &str = "the settings window";
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);
/// The width the window lays out in: the rail and a pane wide enough for a row of keys.
const WIDTH: f32 = 760.0;
const TITLE_HEIGHT: f32 = 38.0;
const FOOTER_HEIGHT: f32 = 36.0;
const PADDING_X: f32 = 18.0;
const RAIL_WIDTH: f32 = 184.0;
const RAIL_ITEM_HEIGHT: f32 = 40.0;
const RAIL_EDGE_WIDTH: f32 = 4.0;
const RAIL_ITEM_PADDING_X: f32 = 14.0;
const PANE_PADDING_X: f32 = 20.0;
const PANE_PADDING_Y: f32 = 12.0;
const ROW_HEIGHT: f32 = 40.0;
const LABEL_WIDTH: f32 = 140.0;
const KEY_GAP: f32 = 4.0;
const COLUMN_GAP: f32 = 10.0;
const LINE_GAP: f32 = 4.0;
const STAGE_GAP: f32 = 12.0;
/// The stage Clawd's preview stands on, and the one the widget's stands on at its smallest.
const CLAWD_STAGE_HEIGHT: f32 = 96.0;
const WIDGET_STAGE_HEIGHT_MIN: f32 = 216.0;
/// How far above the stage's bottom edge its floor runs.
const FLOOR_INSET: f32 = 14.0;
const STAGE_INSET_X: f32 = 40.0;
const WIDGET_GAP: f32 = 8.0;
const ACCOUNT_NAME_WIDTH: f32 = 90.0;
const ACCOUNT_GAP: f32 = 12.0;
/// The rows of each pane that steers the pet, which show only while he runs.
const PET_ROW_COUNT: u16 = 5;
const WIDGET_ROW_COUNT: u16 = 7;
/// Room for the widest size between its keys, `300%`.
const SIZE_LABEL_WIDTH: f32 = 48.0;
const HOME_LENGTH_MAX: usize = 32;
const PEER_LENGTH_MAX: usize = 40;
const NOT_RUNNING: &str = "Clawd is not running; start him with mimux-pet show";
const UNREACHABLE: &str = "Could not reach Clawd; try again";
const APPLIES_AT_ONCE: &str = "Every change applies at once";
const ESC_HINT: &str = "Esc closes";

/// Everything the window needs, found before it opens.
#[derive(Clone)]
pub struct SettingsSetup {
    pub runtime_directory: PathBuf,
    pub link: std::sync::Arc<ServerLink>,
    /// Clawd's window and monitor, where the settings window goes.
    pub placement: Option<Placement>,
    pub scale_factor: f32,
}

/// One of the rail's sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Clawd,
    UsageWidget,
    Accounts,
    Boxes,
}

impl Section {
    const ALL: [Self; 4] = [Self::Clawd, Self::UsageWidget, Self::Accounts, Self::Boxes];

    fn label(self) -> &'static str {
        match self {
            Self::Clawd => "Clawd",
            Self::UsageWidget => "Usage widget",
            Self::Accounts => "Accounts",
            Self::Boxes => "Boxes",
        }
    }
}

/// What the usage widget's preview shows, so it redraws only once that changes.
#[derive(Clone, Debug, PartialEq)]
struct WidgetPreviewKey {
    usage: TrackedUsage,
    style: WidgetStyle,
    is_five_hour_shown: bool,
    scale: WidgetScale,
    accounts_shown: AccountsShown,
}

impl WidgetPreviewKey {
    fn new(desk: &DeskSettings, usage: &TrackedUsage) -> Self {
        Self {
            usage: usage.clone(),
            style: desk.usage_style,
            is_five_hour_shown: desk.is_usage_five_hour_shown,
            scale: desk.usage_scale,
            accounts_shown: desk.usage_accounts.clone(),
        }
    }

    fn draw(self) -> Option<(Self, Picture)> {
        let preview = WidgetPreview {
            style: self.style,
            is_five_hour_shown: self.is_five_hour_shown,
            scale: self.scale,
            accounts_shown: &self.accounts_shown,
        };
        match preview::usage_widget(&self.usage, &preview) {
            Ok(picture) => picture.map(|picture| (self, picture)),
            Err(error) => {
                eprintln!("could not draw the usage widget's preview: {error:#}");
                None
            }
        }
    }
}

struct SettingsWindow {
    setup: SettingsSetup,
    window: PanelWindow,
    height: f32,
    section: Section,
    /// The running pet's settings, or `None` while no pet publishes any.
    desk: Option<DeskSettings>,
    usage: TrackedUsage,
    home_directory: Option<PathBuf>,
    /// The files that list the accounts and the boxes, as the panes name them.
    /// Mimux's `config.toml`, which lists the accounts and hosts the server follows.
    config_shown: String,
    /// The server's hosts, and why it cannot observe one, while it answers.
    hosts: Vec<RemoteHostAgents>,
    clawd: Option<Picture>,
    widget_preview: Option<(WidgetPreviewKey, Picture)>,
    status: Option<&'static str>,
    settings_error_last_logged: Option<String>,
}

#[derive(Clone, Debug)]
enum Message {
    Window(WindowMessage),
    DragStarted,
    CloseRequested,
    Refreshed,
    SectionPicked(Section),
    Requested(DeskRequest),
}

pub fn run(setup: SettingsSetup) -> anyhow::Result<()> {
    let scale_factor = setup.scale_factor;
    panel_window::run(move || SettingsWindow::boot(setup.clone()), scale_factor)
}

/// The window height that fits its tallest pane: the usage widget's, whose stage grows with the
/// widget it previews.
fn window_height(widget_preview_height: f32) -> f32 {
    let clawd_pane = CLAWD_STAGE_HEIGHT + STAGE_GAP + f32::from(PET_ROW_COUNT) * ROW_HEIGHT;
    let widget_pane = widget_stage_height(widget_preview_height)
        + STAGE_GAP
        + f32::from(WIDGET_ROW_COUNT) * ROW_HEIGHT;
    let body = clawd_pane.max(widget_pane) + 2.0 * PANE_PADDING_Y;
    TITLE_HEIGHT + LIP_PX + body + LIP_PX + FOOTER_HEIGHT + FRAME_HEIGHT_PX
}

fn widget_stage_height(widget_preview_height: f32) -> f32 {
    (widget_preview_height + 2.0 * FLOOR_INSET).max(WIDGET_STAGE_HEIGHT_MIN)
}

impl SettingsWindow {
    fn boot(setup: SettingsSetup) -> (Self, Task<Message>) {
        let mut settings_error_last_logged = None;
        let desk = match read_desk(&setup.runtime_directory, &mut settings_error_last_logged) {
            DeskReading::Running(desk) => Some(desk),
            DeskReading::NotRunning | DeskReading::Unreadable => None,
        };
        let (usage, hosts) = server_view(&setup.link);
        let widget_preview = desk
            .as_ref()
            .and_then(|desk| WidgetPreviewKey::new(desk, &usage).draw());
        let height = window_height(preview_height(
            widget_preview.as_ref().map(|(_, picture)| picture),
            setup.scale_factor,
        ));
        let (window, open) =
            PanelWindow::open(PANEL_NAME, WIDTH, height, setup.placement, FocusLoss::Stays);
        let settings = Self {
            clawd: preview::clawd(setup.scale_factor),
            setup,
            window,
            height,
            section: Section::default(),
            desk,
            usage,
            config_shown: shown_under_home(local_server::configuration_path().ok()),
            hosts,
            home_directory: home_directory(),
            widget_preview,
            status: None,
            settings_error_last_logged,
        };
        (settings, open.map(Message::Window))
    }

    fn widget_preview_height(&self) -> f32 {
        preview_height(
            self.widget_preview.as_ref().map(|(_, picture)| picture),
            self.setup.scale_factor,
        )
    }

    fn redraw_widget_preview(&mut self) {
        let Some(desk) = &self.desk else {
            self.widget_preview = None;
            return;
        };
        let key = WidgetPreviewKey::new(desk, &self.usage);
        if self
            .widget_preview
            .as_ref()
            .is_none_or(|(drawn, _)| *drawn != key)
        {
            self.widget_preview = key.draw();
        }
    }

    fn refresh(&mut self) {
        match read_desk(
            &self.setup.runtime_directory,
            &mut self.settings_error_last_logged,
        ) {
            DeskReading::Running(desk) => self.desk = Some(desk),
            DeskReading::NotRunning => self.desk = None,
            DeskReading::Unreadable => {}
        }
        (self.usage, self.hosts) = server_view(&self.setup.link);
        if self.desk.is_some() && self.status == Some(NOT_RUNNING) {
            self.status = None;
        }
        self.redraw_widget_preview();
    }

    /// Resizes the window when what it shows needs another height.
    fn fit(&mut self) -> Task<Message> {
        let height = window_height(self.widget_preview_height());
        if (height - self.height).abs() < f32::EPSILON {
            return Task::none();
        }
        self.height = height;
        self.window.resize(height)
    }

    fn request(&mut self, request: DeskRequest) -> Task<Message> {
        match desk::send_request(&self.setup.runtime_directory, &request) {
            Ok(()) => {
                self.desk = self.desk.take().map(|desk| desk.after(request));
                self.status = None;
            }
            Err(SendRequestError::NotRunning) => {
                self.desk = None;
                self.status = Some(NOT_RUNNING);
            }
            Err(error) => {
                eprintln!("{:#}", anyhow::Error::from(error));
                self.status = Some(UNREACHABLE);
            }
        }
        self.redraw_widget_preview();
        self.fit()
    }

    fn title_bar() -> Element<'static, Message> {
        let close = button(text("✕").size(TEXT_SIZE))
            .padding(Padding::from([2, 8]))
            .style(close_button)
            .on_press(Message::CloseRequested);
        let title = container(
            row![
                text("Settings").font(FONT_BOLD).size(TEXT_SIZE),
                space::horizontal(),
                close
            ]
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([0, 10]).left(PADDING_X))
        .height(TITLE_HEIGHT)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        mouse_area(title).on_press(Message::DragStarted).into()
    }

    fn rail(&self) -> Element<'_, Message> {
        let items = Section::ALL.into_iter().map(|section| {
            let flag = match section {
                Section::Clawd | Section::UsageWidget => None,
                Section::Accounts => nearly_spent_flag(&self.usage),
                Section::Boxes => Some((self.hosts.len().to_string(), FAINT)),
            };
            rail_item(section, section == self.section, flag)
        });
        container(Column::with_children(items).padding(Padding::ZERO.top(PANE_PADDING_Y)))
            .width(RAIL_WIDTH)
            .height(Length::Fill)
            .style(fill(WELL))
            .into()
    }

    fn pane(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = match (self.section, &self.desk) {
            (Section::Clawd, Some(desk)) => self.clawd_pane(desk),
            (Section::UsageWidget, Some(desk)) => self.widget_pane(desk),
            (Section::Clawd | Section::UsageWidget, None) => word(NOT_RUNNING, MUTED).into(),
            (Section::Accounts, _) => self.accounts_pane(),
            (Section::Boxes, _) => self.boxes_pane(),
        };
        container(content)
            .padding(Padding::from([PANE_PADDING_Y, PANE_PADDING_X]))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn clawd_pane<'a>(&'a self, desk: &'a DeskSettings) -> Element<'a, Message> {
        let staged = row![
            space::horizontal().width(STAGE_INSET_X),
            self.picture(self.clawd.as_ref())
        ]
        .align_y(Alignment::End);
        let sizes = Scale::ALL.map(|scale| {
            choice(
                scale.label(),
                scale == desk.scale,
                DeskRequest::SetScale { scale },
            )
        });
        let floor = [
            choice(
                "Screen bottom",
                desk.floor == FloorChoice::ScreenBottom,
                DeskRequest::FloorBottom,
            ),
            choice(
                "Pick a height…",
                desk.floor == FloorChoice::Picked,
                DeskRequest::ChooseFloor,
            ),
        ];
        let walking = [
            choice(
                "His width",
                desk.walking == WalkingChoice::DefaultWidth,
                DeskRequest::WalkDefaultWidth,
            ),
            choice(
                "Whole screen",
                desk.walking == WalkingChoice::WholeScreen,
                DeskRequest::WalkScreen,
            ),
            choice(
                "Pick a range…",
                desk.walking == WalkingChoice::Picked,
                DeskRequest::ChooseWalkRange,
            ),
        ];
        column![
            stage(CLAWD_STAGE_HEIGHT, staged),
            space::vertical().height(STAGE_GAP),
            setting_row(
                "On screen",
                visibility_switch(desk.is_pet_visible, |is_visible| {
                    DeskRequest::SetPetVisible { is_visible }
                })
            ),
            setting_row("Size", keys(sizes)),
            setting_row("Floor", keys(floor)),
            setting_row("Walks across", keys(walking)),
            setting_row(
                "Lost him?",
                action(
                    "Bring him to the main screen",
                    DeskRequest::ResetPetPosition
                )
            ),
        ]
        .into()
    }

    fn widget_pane<'a>(&'a self, desk: &'a DeskSettings) -> Element<'a, Message> {
        let widget = self.picture(self.widget_preview.as_ref().map(|(_, picture)| picture));
        let clawd = self.picture(self.clawd.as_ref());
        let staged = match desk.usage_attachment {
            Attachment::PetFeet => row![
                space::horizontal().width(STAGE_INSET_X),
                clawd,
                space::horizontal().width(WIDGET_GAP),
                widget,
            ],
            Attachment::Free => row![
                space::horizontal().width(STAGE_INSET_X),
                clawd,
                space::horizontal(),
                widget,
                space::horizontal().width(STAGE_INSET_X),
            ],
        };
        let looks = WidgetStyle::ALL.map(|style| {
            choice(
                style.label(),
                style == desk.usage_style,
                DeskRequest::SetUsageStyle { style },
            )
        });
        let attachments = [
            (Attachment::Free, "Where I drop it"),
            (Attachment::PetFeet, "At Clawd's feet"),
        ]
        .map(|(attachment, label)| {
            choice(
                label,
                attachment == desk.usage_attachment,
                DeskRequest::SetUsageAttachment { attachment },
            )
        });
        let five_hour = row![
            switch(
                desk.is_usage_five_hour_shown,
                Message::Requested(DeskRequest::SetUsageFiveHourShown {
                    is_shown: !desk.is_usage_five_hour_shown,
                }),
            ),
            word("beside each weekly figure", FAINT),
        ]
        .spacing(COLUMN_GAP)
        .align_y(Alignment::Center);
        let size = row![
            size_key("−", desk.usage_scale.smaller()),
            word_owned(desk.usage_scale.label(), INK)
                .width(SIZE_LABEL_WIDTH)
                .align_x(Alignment::Center),
            size_key("+", desk.usage_scale.larger()),
        ]
        .spacing(KEY_GAP)
        .align_y(Alignment::Center);
        let listed: Vec<&AccountName> = self
            .usage
            .accounts()
            .iter()
            .map(|account| &account.account.name)
            .collect();
        let controls = column![
            stage(
                widget_stage_height(self.widget_preview_height()),
                staged.align_y(Alignment::End)
            ),
            space::vertical().height(STAGE_GAP),
            setting_row(
                "On screen",
                visibility_switch(desk.is_usage_visible, |is_visible| {
                    DeskRequest::SetUsageVisible { is_visible }
                })
            ),
            setting_row("Look", keys(looks)),
            setting_row("Size", size),
            setting_row("5-hour window", five_hour),
        ]
        .extend(
            listed
                .iter()
                .map(|name| setting_row(name.as_str(), account_keys(desk, name))),
        )
        .push(setting_row("Sits", keys(attachments)))
        .push(setting_row(
            "Dragged away?",
            action("Put it back in the corner", DeskRequest::ResetUsagePosition),
        ));
        scrollable(controls).height(Length::Fill).into()
    }

    fn accounts_pane(&self) -> Element<'_, Message> {
        let accounts: Vec<Element<'_, Message>> = match &self.usage {
            TrackedUsage::Unavailable(message) => vec![word(message, MUTED).into()],
            TrackedUsage::Accounts(accounts) => accounts
                .iter()
                .map(|account| account_block(account, self.home_directory.as_deref()))
                .collect(),
        };
        column![
            Column::with_children(accounts).spacing(ACCOUNT_GAP),
            space::vertical(),
            word_owned(format!("Listed in {}", self.config_shown), FAINT),
        ]
        .into()
    }

    fn boxes_pane(&self) -> Element<'_, Message> {
        let listed: Vec<Element<'_, Message>> = if self.hosts.is_empty() {
            vec![word("No other boxes", MUTED).into()]
        } else {
            std::iter::once(word("Clawd also watches the sessions on", MUTED).into())
                .chain(self.hosts.iter().map(host_line))
                .collect()
        };
        column![
            Column::with_children(listed).spacing(LINE_GAP),
            space::vertical(),
            word_owned(format!("Listed in {}", self.config_shown), FAINT),
        ]
        .into()
    }

    /// `picture` pixel for pixel, or nothing while there is none.
    fn picture(&self, picture: Option<&Picture>) -> Element<'_, Message> {
        let Some(picture) = picture else {
            return space::horizontal().width(0).into();
        };
        let scale_factor = self.setup.scale_factor;
        image(picture.handle.clone())
            .filter_method(image::FilterMethod::Nearest)
            .width(layout_px(picture.width_px, scale_factor))
            .height(layout_px(picture.height_px, scale_factor))
            .into()
    }

    fn footer(&self) -> Element<'_, Message> {
        let line: Element<'_, Message> = match self.status {
            Some(status) => word(status, ALERT).into(),
            None => row![
                word(APPLIES_AT_ONCE, FAINT),
                space::horizontal(),
                word(ESC_HINT, FAINT),
            ]
            .into(),
        };
        container(line)
            .padding(Padding::from([0.0, PADDING_X]))
            .height(FOOTER_HEIGHT)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into()
    }
}

impl Panel for SettingsWindow {
    type Message = Message;

    fn title(&self) -> String {
        "Clawd settings".to_owned()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Window(message) => self.window.update(message).map(Message::Window),
            Message::DragStarted => self.window.drag(),
            Message::CloseRequested => iced::exit(),
            Message::Refreshed => {
                self.window.request_focus();
                self.refresh();
                self.fit()
            }
            Message::SectionPicked(section) => {
                self.section = section;
                Task::none()
            }
            Message::Requested(request) => self.request(request),
        }
    }

    fn view(&self) -> Element<'_, Message> {
        column![
            Self::title_bar(),
            rule(),
            row![self.rail(), self.pane()].height(Length::Fill),
            rule(),
            self.footer(),
        ]
        .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            PanelWindow::subscription().map(Message::Window),
            iced::time::every(REFRESH_INTERVAL).map(|_| Message::Refreshed),
            event::listen_with(key_message),
        ])
    }
}

/// A host's name, and why the server cannot observe it while it cannot.
fn host_line(remote: &RemoteHostAgents) -> Element<'_, Message> {
    let name = word_owned(truncated(remote.host.as_ref(), PEER_LENGTH_MAX), INK).font(FONT_BOLD);
    match &remote.observation {
        RemoteHostAgentsObservation::Unreachable(reason) => {
            column![name, word_owned(truncated(reason, PEER_LENGTH_MAX), ALERT)].into()
        }
        RemoteHostAgentsObservation::Pending | RemoteHostAgentsObservation::Observed(_) => {
            name.into()
        }
    }
}

/// The server's usage and hosts; usage says the server is down while it is.
fn server_view(link: &ServerLink) -> (TrackedUsage, Vec<RemoteHostAgents>) {
    let state = link.state();
    match state.reach {
        ServerReach::Lost(_) => (TrackedUsage::LOST, Vec::new()),
        ServerReach::Connecting | ServerReach::Reached => (
            TrackedUsage::from_server(state.usage.as_ref(), std::time::SystemTime::now()),
            state.agents.remote_hosts,
        ),
    }
}

/// What a read of the pet's published settings found.
enum DeskReading {
    Running(DeskSettings),
    NotRunning,
    /// The settings could not be read, which is logged once until they read again.
    Unreadable,
}

/// `path` as the user would type it, or nothing when no home or configuration directory is known.
fn shown_under_home(path: Option<PathBuf>) -> String {
    path.map_or_else(String::new, |path| {
        display_under_home(&path, home_directory().as_deref())
    })
}

fn read_desk(runtime_directory: &Path, error_last_logged: &mut Option<String>) -> DeskReading {
    match desk::read_settings(runtime_directory) {
        Ok(desk) => {
            *error_last_logged = None;
            desk.map_or(DeskReading::NotRunning, DeskReading::Running)
        }
        Err(error) => {
            let error = format!("{error:#}");
            if error_last_logged.as_ref() != Some(&error) {
                eprintln!("{error}");
                *error_last_logged = Some(error);
            }
            DeskReading::Unreadable
        }
    }
}

/// A picture's height in layout pixels, none while there is no picture.
fn preview_height(picture: Option<&Picture>, scale_factor: f32) -> f32 {
    picture.map_or(0.0, |picture| layout_px(picture.height_px, scale_factor))
}

/// A length in window pixels as the layout measures it before the desk's scale.
#[expect(
    clippy::cast_precision_loss,
    reason = "a picture is a few hundred pixels"
)]
fn layout_px(window_px: u32, scale_factor: f32) -> f32 {
    window_px as f32 / scale_factor
}

/// The highest weekly percentage of a nearly spent account, which the rail flags.
fn nearly_spent_flag(usage: &TrackedUsage) -> Option<(String, Color)> {
    usage
        .accounts()
        .iter()
        .filter_map(|account| match &account.view {
            UsageView::Windows {
                seven_day: WindowView::Sampled { used, .. },
                ..
            } if used.is_nearly_spent() => Some(*used),
            _ => None,
        })
        .max_by(|left, right| left.share().total_cmp(&right.share()))
        .map(|used| (used.label(), ALERT))
}

fn rail_item(
    section: Section,
    is_open: bool,
    flag: Option<(String, Color)>,
) -> Element<'static, Message> {
    let label = text(section.label()).size(TEXT_SIZE);
    let label = if is_open {
        label.font(FONT_BOLD).color(INK)
    } else {
        label.color(MUTED)
    };
    let flag = flag.map(|(flag, color)| text(flag).size(TEXT_SIZE).color(color));
    let edge = container(space::horizontal())
        .width(RAIL_EDGE_WIDTH)
        .height(Length::Fill)
        .style(fill(if is_open { CLAWD } else { WELL }));
    let content = row![
        edge,
        container(
            row![label, space::horizontal()]
                .push(flag)
                .align_y(Alignment::Center)
        )
        .padding(Padding::from([0.0, RAIL_ITEM_PADDING_X]))
        .height(Length::Fill)
        .align_y(Alignment::Center),
    ];
    button(content)
        .width(Length::Fill)
        .height(RAIL_ITEM_HEIGHT)
        .padding(0)
        .style(move |_theme: &Theme, status| rail_style(is_open, status))
        .on_press(Message::SectionPicked(section))
        .into()
}

fn rail_style(is_open: bool, status: button::Status) -> button::Style {
    let is_hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = match (is_open, is_hovered) {
        (true, _) => FACE,
        (false, true) => LIP,
        (false, false) => WELL,
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: INK,
        border: square(0.0, background),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A sunk `WELL` of `height` with a floor along its bottom, `content` standing on the floor.
fn stage<'a>(height: f32, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let floor = container(space::horizontal())
        .width(Length::Fill)
        .height(LIP_PX)
        .style(fill(LIP));
    container(column![
        space::vertical(),
        content.into(),
        floor,
        space::vertical().height(FLOOR_INSET - LIP_PX),
    ])
    .width(Length::Fill)
    .height(height)
    .clip(true)
    .style(|_theme| filled(WELL, square(0.0, WELL)))
    .into()
}

fn word(content: &str, color: Color) -> iced::widget::Text<'_> {
    text(content).size(TEXT_SIZE).color(color)
}

fn word_owned<'a>(content: String, color: Color) -> iced::widget::Text<'a> {
    text(content).size(TEXT_SIZE).color(color)
}

fn setting_row<'a>(
    label: &'a str,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    container(
        row![word(label, MUTED).width(LABEL_WIDTH), content.into()]
            .spacing(COLUMN_GAP)
            .align_y(Alignment::Center),
    )
    .height(ROW_HEIGHT)
    .align_y(Alignment::Center)
    .into()
}

/// A key among the others of one setting, pressed down while it is the setting's choice.
fn choice(label: &str, is_picked: bool, request: DeskRequest) -> Element<'_, Message> {
    let position = if is_picked {
        KeyPosition::Down
    } else {
        KeyPosition::Up
    };
    key(
        text(label).size(TEXT_SIZE),
        position,
        Some(Message::Requested(request)),
    )
}

fn action(label: &str, request: DeskRequest) -> Element<'_, Message> {
    key(
        text(label).size(TEXT_SIZE).color(INK),
        KeyPosition::Up,
        Some(Message::Requested(request)),
    )
}

/// A key that steps the widget's size to `scale`, faint at either end of its sizes.
fn size_key(label: &str, scale: Option<WidgetScale>) -> Element<'_, Message> {
    key(
        text(label).size(TEXT_SIZE),
        KeyPosition::Up,
        scale.map(|scale| Message::Requested(DeskRequest::SetUsageScale { scale })),
    )
}

/// Each account keeps its own choice, including when it is the only tracked account.
fn account_keys<'a>(desk: &DeskSettings, name: &AccountName) -> Element<'a, Message> {
    keys(AccountVisibility::ALL.map(|visibility| {
        choice(
            visibility.label(),
            desk.usage_accounts.visibility(name) == visibility,
            DeskRequest::SetUsageAccounts {
                accounts: desk
                    .usage_accounts
                    .with_visibility(name.clone(), visibility),
            },
        )
    }))
}

fn keys<'a>(keys: impl IntoIterator<Item = Element<'a, Message>>) -> Element<'a, Message> {
    Row::with_children(keys)
        .spacing(KEY_GAP)
        .align_y(Alignment::End)
        .into()
}

fn visibility_switch<'a>(
    is_visible: bool,
    request: impl Fn(bool) -> DeskRequest,
) -> Element<'a, Message> {
    switch(is_visible, Message::Requested(request(!is_visible)))
}

/// An account's name and Claude home, then its weekly meter and both windows' readings, or why it
/// has none.
fn account_block<'a>(
    account: &'a AccountUsage,
    home_directory: Option<&Path>,
) -> Element<'a, Message> {
    let home = truncated(
        &display_home(&account.account.home, home_directory),
        HOME_LENGTH_MAX,
    );
    let heading = row![
        text(account.account.name.as_str())
            .font(FONT_BOLD)
            .size(TEXT_SIZE)
            .width(ACCOUNT_NAME_WIDTH),
        word_owned(home, MUTED),
    ];
    let usage: Element<'a, Message> = match &account.view {
        UsageView::Unavailable(message) => row![
            space::horizontal().width(ACCOUNT_NAME_WIDTH),
            word(message, FAINT)
        ]
        .into(),
        UsageView::Windows {
            five_hour,
            seven_day,
        } => {
            let (weekly, weekly_color) = window_reading(seven_day, WindowWords::WEEKLY);
            let (five_hour, five_hour_color) = window_reading(five_hour, WindowWords::FIVE_HOUR);
            let cells = match seven_day {
                WindowView::Sampled { used, .. } => meter(
                    used.meter_cells_filled(),
                    if used.is_nearly_spent() { ALERT } else { CLAWD },
                ),
                WindowView::Updating | WindowView::Unknown => meter(0, CLAWD),
            };
            row![
                space::horizontal().width(ACCOUNT_NAME_WIDTH),
                cells,
                word_owned(weekly, weekly_color),
                word_owned(five_hour, five_hour_color),
            ]
            .spacing(COLUMN_GAP)
            .align_y(Alignment::Center)
            .into()
        }
    };
    column![heading, usage].spacing(LINE_GAP).into()
}

/// How a usage window's reading is worded: its share used, or the window by name when it has none.
#[derive(Clone, Copy)]
struct WindowWords {
    share_of: &'static str,
    name: &'static str,
}

impl WindowWords {
    const WEEKLY: Self = Self {
        share_of: "of the week",
        name: "Week",
    };
    const FIVE_HOUR: Self = Self {
        share_of: "of 5 hours",
        name: "5-hour window",
    };
}

fn window_reading(window: &WindowView, words: WindowWords) -> (String, Color) {
    match window {
        WindowView::Sampled { used, .. } => (
            format!("{} {}", used.label(), words.share_of),
            if used.is_nearly_spent() { ALERT } else { INK },
        ),
        WindowView::Updating => (format!("{} updating", words.name), FAINT),
        WindowView::Unknown => (format!("{} not reported", words.name), FAINT),
    }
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
    use crate::{
        accounts::{Account, AccountName, ClaudeHome},
        desk::Utilization,
    };

    fn account(name: &str, view: UsageView) -> AccountUsage {
        AccountUsage {
            account: Account {
                name: AccountName::parse(name).unwrap(),
                home: ClaudeHome::try_new(String::from("/home/ana/.claude")).unwrap(),
                harness: mimux_models::agents::AgentHarness::ClaudeCode,
            },
            view,
        }
    }

    fn weekly(percent: f32) -> UsageView {
        UsageView::Windows {
            five_hour: WindowView::Unknown,
            seven_day: WindowView::Sampled {
                used: Utilization::try_from(percent).unwrap(),
                resets_in: None,
            },
        }
    }

    #[test]
    fn the_window_grows_only_once_the_widget_outgrows_its_stage() {
        let smallest = window_height(0.0);
        let filling = WIDGET_STAGE_HEIGHT_MIN - 2.0 * FLOOR_INSET;

        assert!((window_height(filling) - smallest).abs() < f32::EPSILON);
        assert!((window_height(filling + 30.0) - smallest - 30.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_widget_preview_applies_account_choices_before_the_pet_publishes_them() {
        let desk: DeskSettings = serde_json::from_value(serde_json::json!({
            "isPetVisible": true,
            "isUsageVisible": true,
            "scale": 1.0,
            "usageStyle": "card",
            "usageAttachment": "free",
            "floor": "screen-bottom",
            "walking": "default-width",
            "usageAccountsDrawn": ["main"],
        }))
        .unwrap();
        let usage = TrackedUsage::Accounts(vec![account("main", weekly(37.0))]);
        let hidden = desk.after(DeskRequest::SetUsageAccounts {
            accounts: AccountsShown::default()
                .with_visibility(AccountName::parse("main").unwrap(), AccountVisibility::Hide),
        });

        assert!(WidgetPreviewKey::new(&hidden, &usage).draw().is_none());
    }

    #[test]
    fn the_rail_flags_the_most_spent_account_only_once_one_is_nearly_spent() {
        let usage = |views: Vec<UsageView>| {
            TrackedUsage::Accounts(
                views
                    .into_iter()
                    .enumerate()
                    .map(|(index, view)| account(&format!("a{index}"), view))
                    .collect(),
            )
        };

        assert_eq!(
            nearly_spent_flag(&usage(vec![weekly(89.0), weekly(15.0)])),
            None
        );
        assert_eq!(
            nearly_spent_flag(&usage(vec![weekly(91.0), weekly(97.0), weekly(5.0)])),
            Some(("97%".to_owned(), ALERT))
        );
        assert_eq!(
            nearly_spent_flag(&usage(vec![UsageView::Unavailable("Loading usage")])),
            None
        );
    }

    #[test]
    fn a_window_reads_as_its_share_used_or_why_it_has_none() {
        let used = Utilization::try_from(93.0).unwrap();

        assert_eq!(
            window_reading(
                &WindowView::Sampled {
                    used,
                    resets_in: None
                },
                WindowWords::WEEKLY
            ),
            ("93% of the week".to_owned(), ALERT)
        );
        assert_eq!(
            window_reading(&WindowView::Unknown, WindowWords::FIVE_HOUR),
            ("5-hour window not reported".to_owned(), FAINT)
        );
    }
}
