//! The Iced windows the desk opens beside Clawd: the answer panel and the sessions dashboard. Each
//! opens hidden so X11 hints and its position land before the window manager first sees it, then
//! shows itself and asks for keyboard focus.

pub mod focus;
mod hints;
pub mod place;
pub mod style;

use std::fmt;

use anyhow::Context;
use clap::Args;
use iced::{Element, Event, Size, Subscription, Task, event, window};

use self::{
    focus::{FocusChange, PanelFocus},
    hints::X11Window,
    place::{Placement, ScreenRectangle},
};
use crate::report::SessionId;

const APPLICATION_ID: &str = "mimux-pet";
/// The width the answer panel and the dashboard lay out in, before the desk's scale.
pub const WIDTH: f32 = 600.0;
const ELLIPSIS: char = '…';

/// Where the pet asks a panel to open.
#[derive(Args, Clone, Copy, Debug)]
pub struct PlacementArguments {
    /// Clawd's window as x,y,width,height in desktop pixels; the panel opens beside it.
    #[arg(long, value_name = "X,Y,WIDTH,HEIGHT", requires = "monitor")]
    near: Option<ScreenRectangle>,
    /// The monitor Clawd is on as x,y,width,height; the panel stays inside it.
    #[arg(long, value_name = "X,Y,WIDTH,HEIGHT", requires = "near")]
    monitor: Option<ScreenRectangle>,
}

impl PlacementArguments {
    pub fn placement(self) -> Option<Placement> {
        self.near
            .zip(self.monitor)
            .map(|(near, monitor)| Placement { near, monitor })
    }
}

/// Reads a session id argument the pet passes a panel.
pub fn parse_session_id(text: &str) -> Result<SessionId, String> {
    SessionId::parse(text).ok_or_else(|| format!("{text:?} is not a session id"))
}

/// A desk panel's program. `run` gives it the desk's theme, font, scale, and block frame.
pub trait Panel: Sized + 'static {
    type Message: Clone + fmt::Debug + Send + 'static;

    fn title(&self) -> String;
    fn update(&mut self, message: Self::Message) -> Task<Self::Message>;
    fn view(&self) -> Element<'_, Self::Message>;
    fn subscription(&self) -> Subscription<Self::Message>;
}

/// Runs the panel `boot` starts until it exits.
pub fn run<P: Panel>(
    boot: impl Fn() -> (P, Task<P::Message>) + 'static,
    scale_factor: f32,
) -> anyhow::Result<()> {
    iced::daemon(boot, P::update, framed_view::<P>)
        .title(|panel: &P, _window| panel.title())
        .subscription(P::subscription)
        .theme(|_panel: &P, _window| style::theme())
        .scale_factor(move |_panel: &P, _window| scale_factor)
        .default_font(style::FONT)
        .run()?;
    Ok(())
}

fn framed_view<P: Panel>(panel: &P, _window: window::Id) -> Element<'_, P::Message> {
    style::block_frame(panel.view())
}

/// What a panel does when the user turns to another window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusLoss {
    /// A glance closes once the user looks away.
    Closes,
    /// A form stays open for the user to come back to.
    Stays,
}

/// Window events every panel handles alike.
#[derive(Clone, Copy, Debug)]
pub enum WindowMessage {
    Opened,
    RawIdReceived(u64),
    FocusChanged { is_focused: bool },
    Resized,
    Closed,
}

/// A panel's one window, placed beside Clawd and given keyboard focus once shown.
pub struct PanelWindow {
    /// What the logs call the panel, such as "the answer panel".
    name: &'static str,
    id: window::Id,
    /// The width the panel lays out in, before the desk's scale.
    width: f32,
    placement: Option<Placement>,
    focus_loss: FocusLoss,
    x11_window: Option<X11Window>,
    focus: PanelFocus,
}

impl PanelWindow {
    pub fn open(
        name: &'static str,
        width: f32,
        height: f32,
        placement: Option<Placement>,
        focus_loss: FocusLoss,
    ) -> (Self, Task<WindowMessage>) {
        let (id, open) = window::open(settings(Size::new(width, height)));
        let window = Self {
            name,
            width,
            id,
            placement,
            focus_loss,
            x11_window: None,
            focus: PanelFocus::new(),
        };
        (window, open.map(|_| WindowMessage::Opened))
    }

    pub fn subscription() -> Subscription<WindowMessage> {
        Subscription::batch([
            event::listen_with(window_message),
            window::close_events().map(|_| WindowMessage::Closed),
        ])
    }

    pub fn update(&mut self, message: WindowMessage) -> Task<WindowMessage> {
        match message {
            WindowMessage::Opened => {
                window::raw_id::<WindowMessage>(self.id).map(WindowMessage::RawIdReceived)
            }
            WindowMessage::RawIdReceived(raw_id) => {
                self.focus.show();
                self.x11_window = self.prepare(raw_id);
                window::set_mode(self.id, window::Mode::Windowed)
            }
            WindowMessage::FocusChanged { is_focused } => {
                let change = self.focus.change(is_focused);
                self.request_focus();
                match (change, self.focus_loss) {
                    (FocusChange::Lost, FocusLoss::Closes) => iced::exit(),
                    (FocusChange::Lost, FocusLoss::Stays)
                    | (FocusChange::Gained | FocusChange::Ignored, _) => Task::none(),
                }
            }
            WindowMessage::Resized => {
                if let Some(x11_window) = &self.x11_window
                    && let Err(error) = x11_window.fit(self.placement, self.width)
                {
                    eprintln!("could not refit {}: {error:#}", self.name);
                }
                Task::none()
            }
            WindowMessage::Closed => iced::exit(),
        }
    }

    /// Connects to the unmapped window and places it; a window that cannot be reached is logged
    /// and shown where the window manager puts it.
    fn prepare(&self, raw_id: u64) -> Option<X11Window> {
        let connected = u32::try_from(raw_id)
            .context("the window is not an X11 window")
            .and_then(X11Window::connect);
        match connected {
            Ok(x11_window) => {
                if let Err(error) = x11_window.prepare(self.placement, self.width) {
                    eprintln!("could not place {}: {error:#}", self.name);
                }
                Some(x11_window)
            }
            Err(error) => {
                eprintln!("could not place {}: {error:#}", self.name);
                None
            }
        }
    }

    /// Asks the window manager for focus while the shown window has never had it, a bounded
    /// number of times.
    pub fn request_focus(&mut self) {
        if self.focus.take_request()
            && let Some(x11_window) = &self.x11_window
            && let Err(error) = x11_window.activate()
        {
            eprintln!("could not focus {}: {error:#}", self.name);
        }
    }

    /// The X server's time now, to stamp a launch the user's click asked for; `None`, logged,
    /// when the window cannot be reached.
    pub fn server_time(&self) -> Option<u32> {
        let x11_window = self.x11_window.as_ref()?;
        x11_window
            .server_time()
            .inspect_err(|error| eprintln!("could not read the X server's time: {error:#}"))
            .ok()
    }

    pub fn drag<Message>(&self) -> Task<Message> {
        window::drag(self.id)
    }

    pub fn resize<Message>(&self, height: f32) -> Task<Message> {
        window::resize(self.id, Size::new(self.width, height))
    }
}

/// A hidden, undecorated, fixed-size window that stays above others once shown.
fn settings(size: Size) -> window::Settings {
    window::Settings {
        size,
        visible: false,
        resizable: false,
        minimizable: false,
        decorations: false,
        level: window::Level::AlwaysOnTop,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APPLICATION_ID.to_owned(),
            override_redirect: false,
        },
        ..window::Settings::default()
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "event::listen_with hands each event over by value"
)]
fn window_message(
    event: Event,
    _status: event::Status,
    _window: window::Id,
) -> Option<WindowMessage> {
    match event {
        Event::Window(window::Event::Focused) => {
            Some(WindowMessage::FocusChanged { is_focused: true })
        }
        Event::Window(window::Event::Unfocused) => {
            Some(WindowMessage::FocusChanged { is_focused: false })
        }
        Event::Window(window::Event::Resized(_)) => Some(WindowMessage::Resized),
        _ => None,
    }
}

/// `text` cut to `length_max` characters, the last one an ellipsis when anything was cut.
pub fn truncated(text: &str, length_max: usize) -> String {
    if text.chars().count() <= length_max {
        return text.to_owned();
    }
    let mut kept: String = text.chars().take(length_max.saturating_sub(1)).collect();
    kept.truncate(kept.trim_end().len());
    kept.push(ELLIPSIS);
    kept
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Command {
        #[command(flatten)]
        arguments: PlacementArguments,
    }

    #[test]
    fn parses_clawds_window_and_monitor_left_of_the_primary() {
        let command = Command::try_parse_from([
            "panel",
            "--near=-1820,900,480,120",
            "--monitor=-1920,0,1920,1080",
        ])
        .unwrap();

        let placement = command.arguments.placement().unwrap();
        assert_eq!(placement.near.x, -1820);
        assert_eq!(placement.monitor.x, -1920);
    }

    #[test]
    fn a_placement_parses_back_from_its_arguments() {
        let placement = Placement {
            near: "-1820,900,480,120".parse().unwrap(),
            monitor: "-1920,0,1920,1080".parse().unwrap(),
        };
        let arguments = placement.arguments();

        let command =
            Command::try_parse_from(["panel", arguments[0].as_str(), arguments[1].as_str()])
                .unwrap();

        assert_eq!(command.arguments.placement(), Some(placement));
    }

    #[test]
    fn without_clawds_window_there_is_no_placement() {
        let command = Command::try_parse_from(["panel"]).unwrap();

        assert_eq!(command.arguments.placement(), None);
    }

    #[test]
    fn clawds_window_and_his_monitor_come_together() {
        assert!(Command::try_parse_from(["panel", "--monitor", "0,0,1920,1080"]).is_err());
        assert!(Command::try_parse_from(["panel", "--near", "0,900,480,120"]).is_err());
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        assert_eq!(truncated("orchard", 7), "orchard");
        assert_eq!(truncated("desk-chrome-and-cache", 12), "desk-chrome…");
        assert_eq!(truncated("garden shed door", 8), "garden…");
    }
}
