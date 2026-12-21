#[cfg(target_os = "linux")]
mod accounts;
#[cfg(target_os = "linux")]
mod canvas;
#[cfg(target_os = "linux")]
#[path = "../../cli_version.rs"]
mod cli_version;
#[cfg(target_os = "linux")]
mod clip;
#[cfg(target_os = "linux")]
mod desk;
#[cfg(target_os = "linux")]
mod director;
#[cfg(target_os = "linux")]
mod executable;
#[cfg(target_os = "linux")]
mod lock_file;
#[cfg(target_os = "linux")]
mod marks;
#[cfg(target_os = "linux")]
mod paint;
#[cfg(target_os = "linux")]
mod palette;
#[cfg(target_os = "linux")]
mod pose;
#[cfg(target_os = "linux")]
mod random;
#[cfg(target_os = "linux")]
mod report;
#[cfg(target_os = "linux")]
mod server_link;
#[cfg(target_os = "linux")]
mod sprites;
#[cfg(target_os = "linux")]
mod stage;

#[cfg(target_os = "linux")]
use clap::{Args, Parser, Subcommand};

#[cfg(target_os = "linux")]
use crate::paint::Layout;

/// Animates Mimo as a desktop pet that reacts to Claude Code and Codex sessions.
///
/// Run without a command to show Mimo.
#[cfg(target_os = "linux")]
#[derive(Parser)]
#[command(version = cli_version::VERSION.as_str())]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[cfg(target_os = "linux")]
#[derive(Subcommand)]
enum Command {
    /// Show Mimo on the desktop, starting the pet if none runs.
    ///
    /// Right click opens the action menu; drag it with the left button.
    Show {
        #[command(flatten)]
        size: FrameSize,
        #[command(flatten)]
        retired_look: RetiredLook,
    },
    /// Hide the desktop pet until the next `show`.
    Hide,
    /// Restart the running pet on the installed build, keeping its size and visibility.
    ///
    /// Does nothing while no pet runs. While no monitor is on, the new build waits for one, and
    /// once his session has ended it does not start; either says so and succeeds. An update runs
    /// this once the new build is installed.
    Restart,
    /// Run the desktop pet in the foreground.
    #[command(hide = true)]
    Pet {
        #[command(flatten)]
        size: FrameSize,
        #[command(flatten)]
        retired_look: RetiredLook,
        #[arg(long, hide = true)]
        notify_ready: bool,
    },
    /// Open sessions in mimux-gui.
    #[command(hide = true)]
    Sessions,
    /// Play a scripted scene offscreen and write its poses as raw RGBA frames, for auditions.
    #[command(hide = true)]
    Clip(clip::ClipRequest),
    /// Open mimux-gui's settings picker.
    Settings,
}

/// Accept legacy launch arguments on restart so Mimo keeps his frame size. The saved settings
/// choose his appearance.
#[cfg(target_os = "linux")]
#[derive(Args, Clone, Debug, Default)]
struct RetiredLook {
    #[arg(long = "look", hide = true)]
    #[expect(dead_code, reason = "only parsed, so older command lines stay valid")]
    look: Option<String>,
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

/// Restarts the running pet with the size its own command line gave it.
#[cfg(target_os = "linux")]
fn restart() -> anyhow::Result<()> {
    let Some(pet) = desk::running_pet()? else {
        return Ok(());
    };
    let size = match Cli::try_parse_from(pet.arguments()) {
        Ok(Cli {
            command: Some(Command::Pet { size, .. }),
        }) => size,
        _ => FrameSize::default(),
    };
    desk::restart(&pet, size)
}

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    match Cli::parse().command.unwrap_or(Command::Show {
        size: FrameSize::default(),
        retired_look: RetiredLook::default(),
    }) {
        Command::Show { size, .. } => desk::show(size),
        Command::Hide => desk::hide(),
        Command::Restart => restart(),
        Command::Pet {
            size, notify_ready, ..
        } => desk::desk(size, notify_ready),
        Command::Sessions => desk::open_gui(false),
        Command::Settings => desk::open_gui(true),
        Command::Clip(request) => clip::write(&request),
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("mimux-pet supports only Linux");
    std::process::ExitCode::FAILURE
}
