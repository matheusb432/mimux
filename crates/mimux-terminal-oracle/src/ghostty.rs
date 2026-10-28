//! Ghostty 1.3.1 windows on the private display: version checks, launches, and captures.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use mimux_terminal_engine::GridSize;

use crate::{
    appearance::{Appearance, ghostty_window_config},
    bench::TerminalLauncher,
    fixture::{Fixture, FixtureName, SelectionDrag},
    image::RgbaImage,
    window::{PrivateDisplay, TerminalWindow, run},
};

/// The Ghostty release the oracle reproduces.
pub const GHOSTTY_VERSION: &str = "1.3.1";

const STREAM_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const STREAM_WRITE_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// A Ghostty executable whose version the oracle checked.
#[derive(Clone, Debug)]
pub struct GhosttyBinary(PathBuf);

impl GhosttyBinary {
    pub fn verify(path: PathBuf) -> Result<Self> {
        let output = run(Command::new(&path).arg("--version"))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let first_line = text.lines().next().unwrap_or_default();
        ensure!(
            first_line == format!("Ghostty {GHOSTTY_VERSION}"),
            "{} reports `{first_line}`; the oracle needs Ghostty {GHOSTTY_VERSION}",
            path.display()
        );
        Ok(Self(path))
    }

    /// The command that starts Ghostty with only `config`, ignoring the default files.
    #[must_use]
    pub fn command(&self, config: &Path) -> Command {
        let mut command = Command::new(&self.0);
        command
            .arg("--config-default-files=false")
            .arg(format!("--config-file={}", config.display()));
        command
    }

    /// Starts Ghostty with only `config` and waits for its window to map.
    pub fn launch(
        &self,
        display: &PrivateDisplay,
        config: &Path,
        log: &Path,
    ) -> Result<TerminalWindow> {
        TerminalWindow::launch(display, &mut self.command(config), log)
    }
}

impl TerminalLauncher for GhosttyBinary {
    fn name(&self) -> String {
        format!("Ghostty {GHOSTTY_VERSION}")
    }

    fn command(
        &self,
        directory: &Path,
        grid: GridSize,
        appearance: &Path,
        script: &Path,
    ) -> Result<Command> {
        let config = directory.join("ghostty.conf");
        fs::write(&config, ghostty_window_config(grid, appearance, script))
            .with_context(|| format!("writing {}", config.display()))?;
        Ok(GhosttyBinary::command(self, &config))
    }
}

/// Shows `fixture` in a fresh Ghostty window sized to its surface and captures the settled
/// frame. `work` receives the configuration, stream, and Ghostty's log.
pub fn capture_fixture(
    display: &PrivateDisplay,
    binary: &GhosttyBinary,
    fixture: &Fixture,
    appearance: &Appearance,
    work: &Path,
) -> Result<RgbaImage> {
    let appearance_path = work.join("appearance.conf");
    let stream_path = work.join("fixture.vt");
    let script_path = work.join("show");
    let config_path = work.join("ghostty.conf");
    let written_path = work.join("written");
    fs::write(&appearance_path, &appearance.text)?;
    fs::write(&stream_path, &fixture.stream)?;
    for shader in &fixture.shaders {
        fs::write(work.join(&shader.file_name), &shader.source)?;
    }
    // Output post-processing would turn the stream's bytes into others, so it is off. Ghostty
    // can start the command before its window reaches the configured size, and a stream written
    // into a smaller grid reflows when the window grows, so the script waits for the fixture's
    // grid. The sleep keeps the surface open, and Ghostty's exit hangs up the script.
    write_script(
        &script_path,
        &format!(
            "#!/bin/sh\n\
             stty -opost\n\
             until [ \"$(stty size)\" = '{rows} {columns}' ]; do sleep 0.05; done\n\
             cat '{stream}'\n\
             : > '{written}'\n\
             exec sleep 300\n",
            rows = fixture.grid.rows(),
            columns = fixture.grid.columns(),
            stream = stream_path.display(),
            written = written_path.display(),
        ),
    )?;
    fs::write(
        &config_path,
        ghostty_window_config(fixture.grid, &appearance_path, &script_path),
    )?;
    let log_path = work.join("ghostty.log");
    let window = binary.launch(display, &config_path, &log_path)?;
    window.resize(appearance.surface_size())?;
    wait_for_stream(&written_path, fixture.grid)?;
    let image = match fixture.selection {
        Some(selection) => select(&window, appearance, selection)?,
        None => window.capture_settled()?,
    };
    if !fixture.shaders.is_empty() {
        report_shader_log(&fixture.name, &log_path);
    }
    let surface = appearance.surface_size();
    // Ghostty's window cannot shrink below its widgets' minimum size, so a small grid would
    // leave the capture larger than the surface Mimux draws.
    ensure!(
        (image.width(), image.height()) == surface,
        "Ghostty's window settled at {}x{}, not the {}x{} surface; enlarge the grid",
        image.width(),
        image.height(),
        surface.0,
        surface.1
    );
    Ok(image)
}

/// Waits for the show script to mark the stream written, which it does once Ghostty's terminal
/// has the fixture's grid.
fn wait_for_stream(written: &Path, grid: GridSize) -> Result<()> {
    let deadline = Instant::now() + STREAM_WRITE_TIMEOUT;
    while !written.exists() {
        ensure!(
            Instant::now() < deadline,
            "Ghostty's terminal did not reach the fixture's {}x{} grid within {STREAM_WRITE_TIMEOUT:?}",
            grid.columns(),
            grid.rows()
        );
        thread::sleep(STREAM_WRITE_POLL_INTERVAL);
    }
    Ok(())
}

/// Prints what Ghostty logged about the fixture's shaders, since a shader Ghostty rejects leaves
/// a reference without any shader that only reading it reveals.
fn report_shader_log(fixture: &FixtureName, log: &Path) {
    let Ok(text) = fs::read_to_string(log) else {
        return;
    };
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        // Translation logs under `shadertoy`; GL compile failures name the postprocess shaders.
        let about_shaders = ["(shadertoy)", "custom shader", "postprocess shader"]
            .iter()
            .any(|marker| line.contains(marker));
        if !about_shaders {
            continue;
        }
        eprintln!("{fixture}: ghostty: {line}");
        // glslang's errors continue on the following lines.
        while let Some(detail) = lines.next_if(|next| next.starts_with("ERROR:")) {
            eprintln!("{fixture}: ghostty: {detail}");
        }
    }
}

/// Drags `selection` across the settled window and captures the selected frame.
fn select(
    window: &TerminalWindow,
    appearance: &Appearance,
    selection: SelectionDrag,
) -> Result<RgbaImage> {
    let layout = appearance.layout;
    let cell_x = |column: u16| layout.padding.left + u32::from(column) * layout.cell.width();
    let cell_y = |row: u16| {
        layout.padding.top + u32::from(row) * layout.cell.height() + layout.cell.height() / 2
    };
    let unselected = window.capture_settled()?;
    window.focus(layout)?;
    // Ghostty selects a cell once the pointer passes its middle, so the drag starts at the
    // first cell's left edge and ends at the last cell's right edge.
    window.drag(
        (
            cell_x(selection.start.column) + 1,
            cell_y(selection.start.row),
        ),
        (
            cell_x(selection.end.column) + layout.cell.width() - 2,
            cell_y(selection.end.row),
        ),
    )?;
    let selected = window.capture_settled()?;
    ensure!(selected != unselected, "the selection drag changed nothing");
    Ok(selected)
}

/// Writes an executable script whose first line names its interpreter.
pub fn write_script(path: &Path, script: &str) -> Result<()> {
    fs::write(path, script).with_context(|| format!("writing {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .with_context(|| format!("making {} executable", path.display()))
}
