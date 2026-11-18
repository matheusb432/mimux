//! The named looks `--tab-glow` picks for the development scenes that draw the tab row, so an
//! audition can compare them beside the window's own, and the `panel-tab-glow` scene of
//! `mimux-gui dev-agents`: the session window's chrome over the glass scenes' terminal, with
//! GTK's animations on, shows in turn project tabs and a tab outside every project, goes into the
//! background behind another window and comes back, then opens a quake window, writing pictures of
//! the rested glows as it goes. `just gui tab-glow` records it.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use anyhow::Context as _;
use clap::ValueEnum;
use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::{host_monogram::HostMonograms, row::TabRowEntry};

use crate::{
    dev_scene::{self, SceneExit},
    dev_tab_menu,
    overlay_layer::{OverlayLayer, PanelSide},
    tab_row::{TabGlowLook, TabRow},
};

/// Long enough for the terminal's shader to compile and its shell to print.
const SETTLE_DURATION: Duration = Duration::from_millis(2500);
/// Longer than a glow takes to climb in, so each step shows it rising and then at rest.
const REST_DURATION: Duration = Duration::from_millis(1200);
/// Bounds the wait for the window to leave or regain the keyboard focus.
const ACTIVITY_WAIT_MAX: Duration = Duration::from_secs(3);
const ACTIVITY_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// A quake docked along the monitor's top edge, wider than it is tall.
const QUAKE_SIZE_PX: (i32, i32) = (1100, 360);
/// The session the tab outside every project shows, as [`dev_tab_menu`] invents it.
const OUTSIDE_SESSION: &str = "scratch";
/// The project sessions the scene shows in turn, before and after the tab outside every project.
const PROJECT_SESSIONS_BEFORE: [&str; 2] = ["orbit", "atlas-2"];
const PROJECT_SESSION_AFTER: &str = "atlas";

/// How strongly the shown tab glows.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum TabGlowPreset {
    /// No glow.
    Off,
    Subtle,
    Balanced,
    Bold,
}

impl TabGlowPreset {
    pub(crate) const fn look(self) -> TabGlowLook {
        match self {
            Self::Off => TabGlowLook {
                project_alpha: 0.0,
                neutral_alpha: 0.0,
                ..TabGlowLook::WINDOW
            },
            Self::Subtle => TabGlowLook {
                project_alpha: 0.28,
                neutral_alpha: 0.13,
                reach_share: 0.7,
                backdrop_alpha_share: 0.4,
            },
            Self::Balanced => TabGlowLook {
                project_alpha: 0.42,
                neutral_alpha: 0.2,
                reach_share: 0.85,
                backdrop_alpha_share: 0.35,
            },
            Self::Bold => TabGlowLook {
                project_alpha: 0.7,
                neutral_alpha: 0.32,
                reach_share: 1.0,
                backdrop_alpha_share: 0.3,
            },
        }
    }
}

/// The `panel-tab-glow` scene's window, once it opened.
pub(crate) struct TabGlowScene {
    pub(crate) window: gtk4::ApplicationWindow,
    pub(crate) tab_row: Rc<TabRow>,
    /// The row's tabs, which the scene shows in turn.
    pub(crate) entries: Vec<TabRowEntry>,
    pub(crate) look: TabGlowLook,
    /// The last picture, of the session window's rested glow; the others go beside it.
    pub(crate) output: PathBuf,
    pub(crate) exit: SceneExit,
}

/// Plays the scene once its window settled, failing it when a step fails, and closes the window.
pub(crate) fn play(scene: TabGlowScene) {
    glib::spawn_future_local(async move {
        glib::timeout_future(SETTLE_DURATION).await;
        scene.exit.report(scene.play().await);
        scene.window.close();
    });
}

impl TabGlowScene {
    async fn play(&self) -> anyhow::Result<()> {
        for session in PROJECT_SESSIONS_BEFORE {
            self.show(session)?;
            glib::timeout_future(REST_DURATION).await;
        }
        self.show(OUTSIDE_SESSION)?;
        glib::timeout_future(REST_DURATION).await;
        self.write(&self.window, "outside").await?;
        self.show(PROJECT_SESSION_AFTER)?;
        glib::timeout_future(REST_DURATION).await;
        let other = self.leave_focus().await?;
        glib::timeout_future(REST_DURATION).await;
        self.write(&self.window, "background").await?;
        other.close();
        self.wait_for_activity(true).await?;
        glib::timeout_future(REST_DURATION).await;
        dev_scene::write_picture(&self.window, &self.output).await?;
        self.quake().await
    }

    /// Shows the row with `session`'s tab shown, as the window shows a tab the owner picks.
    fn show(&self, session: &str) -> anyhow::Result<()> {
        let entries = showing(&self.entries, session)?;
        self.tab_row.show(&entries, &HostMonograms::default());
        Ok(())
    }

    /// Opens another window, which takes the keyboard focus and so puts the scene's window into
    /// the background.
    async fn leave_focus(&self) -> anyhow::Result<gtk4::Window> {
        let other = gtk4::Window::builder()
            .title("Another window")
            .default_width(420)
            .default_height(160)
            .child(&gtk4::Label::new(Some("Another window")))
            .build();
        other.set_application(self.window.application().as_ref());
        other.present();
        self.wait_for_activity(false).await?;
        Ok(other)
    }

    /// Waits until the scene's window is `active`, failing past [`ACTIVITY_WAIT_MAX`].
    async fn wait_for_activity(&self, active: bool) -> anyhow::Result<()> {
        let polls = ACTIVITY_WAIT_MAX.as_millis() / ACTIVITY_POLL_INTERVAL.as_millis();
        for _ in 0..polls {
            if self.window.is_active() == active {
                return Ok(());
            }
            glib::timeout_future(ACTIVITY_POLL_INTERVAL).await;
        }
        anyhow::bail!(
            "the scene's window stayed {} for {} seconds",
            if active {
                "in the background"
            } else {
                "active"
            },
            ACTIVITY_WAIT_MAX.as_secs()
        )
    }

    /// Opens a quake window, its tab row along its bottom edge, with a project tab shown, then the
    /// tab outside every project, and writes a picture of each.
    async fn quake(&self) -> anyhow::Result<()> {
        let row = dev_tab_menu::invented_row_outside_projects()?;
        let layer = OverlayLayer::new();
        let tab_row = TabRow::new(&layer, PanelSide::Above, row.hooks);
        tab_row.widget().add_css_class("bottom");
        tab_row.append_button(
            &gtk4::Button::builder()
                .icon_name("list-add-symbolic")
                .tooltip_text("New tab")
                .css_classes(["flat", "tab-row-new"])
                .build(),
        );
        tab_row.set_glow_look(self.look);
        tab_row.show(
            &showing(&row.entries, PROJECT_SESSION_AFTER)?,
            &HostMonograms::default(),
        );
        let content = libadwaita::ToolbarView::new();
        content.set_content(Some(&dev_tab_menu::invented_terminal(true)));
        content.add_bottom_bar(tab_row.widget());
        layer.set_child(&content);
        let (width, height) = QUAKE_SIZE_PX;
        let quake = gtk4::ApplicationWindow::builder()
            .decorated(false)
            .default_width(width)
            .default_height(height)
            .child(layer.widget())
            .build();
        quake.set_application(self.window.application().as_ref());
        dev_tab_menu::load_invented_terminal_style(&WidgetExt::display(&quake));
        quake.present();
        glib::timeout_future(REST_DURATION).await;
        let written = async {
            self.write(&quake, "quake").await?;
            tab_row.show(
                &showing(&row.entries, OUTSIDE_SESSION)?,
                &HostMonograms::default(),
            );
            glib::timeout_future(REST_DURATION).await;
            self.write(&quake, "quake-outside").await
        }
        .await;
        quake.close();
        written
    }

    /// Writes `window` beside the scene's output, its name ending in `-{suffix}`.
    async fn write(&self, window: &gtk4::ApplicationWindow, suffix: &str) -> anyhow::Result<()> {
        dev_scene::write_picture(window, &beside(&self.output, suffix)?).await
    }
}

/// `entries` with `session`'s tab, and only it, shown.
fn showing(entries: &[TabRowEntry], session: &str) -> anyhow::Result<Vec<TabRowEntry>> {
    anyhow::ensure!(
        entries.iter().any(|entry| entry.label.primary == session),
        "the scene's row has no tab for {session}"
    );
    Ok(entries
        .iter()
        .map(|entry| TabRowEntry {
            selected: entry.label.primary == session,
            ..entry.clone()
        })
        .collect())
}

/// The picture beside `output` whose name ends in `-{suffix}`.
fn beside(output: &Path, suffix: &str) -> anyhow::Result<PathBuf> {
    let stem = output
        .file_stem()
        .context("the scene's output names no file")?
        .to_string_lossy();
    Ok(output.with_file_name(format!("{stem}-{suffix}.png")))
}
