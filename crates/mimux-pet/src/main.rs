#[cfg(target_os = "linux")]
mod accounts;
#[cfg(target_os = "linux")]
mod ask;
#[cfg(target_os = "linux")]
mod canvas;
#[cfg(target_os = "linux")]
mod desk;
#[cfg(target_os = "linux")]
mod director;
#[cfg(target_os = "linux")]
mod executable;
#[cfg(target_os = "linux")]
mod lock_file;
#[cfg(target_os = "linux")]
mod lost_server;
#[cfg(target_os = "linux")]
mod paint;
#[cfg(target_os = "linux")]
mod palette;
#[cfg(target_os = "linux")]
mod panel_window;
#[cfg(target_os = "linux")]
mod particles;
#[cfg(target_os = "linux")]
mod pose;
#[cfg(target_os = "linux")]
mod question;
#[cfg(target_os = "linux")]
mod random;
#[cfg(target_os = "linux")]
mod report;
#[cfg(target_os = "linux")]
mod rig;
#[cfg(target_os = "linux")]
mod server_link;
#[cfg(target_os = "linux")]
mod sessions;
#[cfg(target_os = "linux")]
mod settings;
#[cfg(target_os = "linux")]
mod sprites;
#[cfg(target_os = "linux")]
mod stage;
#[cfg(target_os = "linux")]
mod state_file;

#[cfg(target_os = "linux")]
use clap::{Args, Parser, Subcommand};

#[cfg(target_os = "linux")]
use crate::paint::{Layout, Look};

/// Animates Clawd as a desktop pet that reacts to Claude Code sessions.
///
/// Run without a command to show Clawd.
#[cfg(target_os = "linux")]
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[cfg(target_os = "linux")]
#[derive(Subcommand)]
enum Command {
    /// Show Clawd on the desktop, starting the pet if none runs.
    ///
    /// Right click opens the action menu; drag it with the left button.
    Show {
        #[command(flatten)]
        size: FrameSize,
        /// The sprite that draws Clawd if this starts him.
        #[arg(long, value_enum, default_value_t)]
        look: Look,
    },
    /// Hide the desktop pet until the next `show`.
    Hide,
    /// Restart the running pet on the installed build, keeping its look, size, and visibility.
    ///
    /// Does nothing while no pet runs. An update runs this once the new build is installed.
    Restart,
    /// Run the desktop pet in the foreground.
    #[command(hide = true)]
    Pet {
        #[command(flatten)]
        size: FrameSize,
        /// The sprite that draws Clawd.
        #[arg(long, value_enum, default_value_t)]
        look: Look,
        #[arg(long, hide = true)]
        notify_ready: bool,
    },
    /// Answer a session's pending question in a desk panel.
    ///
    /// Exits without showing anything when the session no longer waits on that tool call.
    #[command(hide = true)]
    Ask(ask::AskArguments),
    /// Glance at every open session and both usage windows in a desk panel.
    ///
    /// Esc or a click elsewhere closes it.
    #[command(hide = true)]
    Sessions(sessions::SessionsArguments),
    /// Change the running pet's settings in a desk panel.
    ///
    /// Each choice applies at once; Esc or the close button closes the window.
    Settings(settings::SettingsArguments),
}

/// The frame's size in screen pixels.
#[cfg(target_os = "linux")]
#[derive(Args, Clone, Copy, Debug, PartialEq, Eq)]
struct FrameSize {
    #[arg(long = "width", default_value_t = Self::default().width_px, value_parser = clap::value_parser!(u16).range(1..))]
    width_px: u16,
    #[arg(long = "height", default_value_t = Self::default().height_px, value_parser = clap::value_parser!(u16).range(1..))]
    height_px: u16,
}

#[cfg(target_os = "linux")]
impl FrameSize {
    fn layout(self) -> Layout {
        let mut layout = Layout::new(usize::from(self.width_px), usize::from(self.height_px));
        layout.ground_px = f32::from(self.height_px);
        layout
    }
}

#[cfg(target_os = "linux")]
impl Default for FrameSize {
    fn default() -> Self {
        Self {
            width_px: 480,
            height_px: 120,
        }
    }
}

/// Restarts the running pet with the look and size its own command line gave it.
#[cfg(target_os = "linux")]
fn restart() -> anyhow::Result<()> {
    let Some(pet) = desk::running_pet()? else {
        return Ok(());
    };
    let (size, look) = match Cli::try_parse_from(pet.arguments()) {
        Ok(Cli {
            command: Some(Command::Pet { size, look, .. }),
        }) => (size, look),
        _ => (FrameSize::default(), Look::default()),
    };
    desk::restart(&pet, size, look)
}

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    match Cli::parse().command.unwrap_or(Command::Show {
        size: FrameSize::default(),
        look: Look::default(),
    }) {
        Command::Show { size, look } => desk::show(size, look),
        Command::Hide => desk::hide(),
        Command::Restart => restart(),
        Command::Pet {
            size,
            look,
            notify_ready,
        } => desk::desk(size, look, notify_ready),
        Command::Ask(arguments) => ask::ask(&arguments),
        Command::Sessions(arguments) => sessions::sessions(&arguments),
        Command::Settings(arguments) => settings::settings(&arguments),
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("mimux-pet supports only Linux");
    std::process::ExitCode::FAILURE
}
