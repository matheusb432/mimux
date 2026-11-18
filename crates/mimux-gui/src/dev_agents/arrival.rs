//! The arrival scene of `mimux-gui dev-agents`: the Agents column over a stage, opened and closed
//! as the session window does, which draws the sidebar before it shows the column. It first opens
//! on a card with a long ask and an app's item, then plays views in which the agent goes back to
//! work and comes to need the owner again with a long ask while nothing else does, the
//! ask changes, the column narrows and widens, the agent goes back to work, an app's item and then
//! the agent arrive, the agent's thread closes into the open Closed list, and the column closes
//! and opens on a changed view, in Detailed and then Compact rows, ending on the longest ask in
//! the narrowest column. After each step it checks that no row or zone spills out of its box, and
//! it fails, keeping the picture of the first spill, when one does.

use std::{
    cell::Cell, collections::VecDeque, path::PathBuf, process::ExitCode, rc::Rc, time::Duration,
};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::agents::{
    AgentLinkedTask, AgentRowView, AgentState, AgentZone, AgentsPanelView, app_items::NeedsYouRow,
};
use mimux_models::{
    agents::{AgentTaskId, AgentTurnEnding},
    ghostty::config::GhosttyConfig,
};
use mimux_wire::usage_display::SidebarAgentRows;

use super::{EMBER, QUILL, ask, layout_check, scene_view, waiting_item, working};
use crate::{
    agents_column::AgentsColumn,
    agents_sidebar::AgentsSidebar,
    dev_glass_light::{self, GlassLightPreset},
    dev_scene::{self, SceneExit},
    glass_look,
    invocation::DevAgentsScene,
    overlay_layer::OverlayLayer,
    side_panel_view::SlotPanel,
    style::{self, ChromeColors},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevAgents.Arrival";
const WINDOW_SIZE_PX: (i32, i32) = (900, 780);
/// The terminal's minimum width beside the column, small so the stage's width sets the column's.
const TERMINAL_WIDTH_MIN_PX: u32 = 100;
/// Longer than the column's motion and a row's fade, so each check sees a settled frame.
const STEP_DURATION: Duration = Duration::from_millis(500);
/// A width that narrows the column below the one it asks for.
const STAGE_WIDTH_NARROW_PX: i32 = 400;
/// Narrow enough that the longest ask wraps past the lines a card shows.
const STAGE_WIDTH_NARROWEST_PX: i32 = 320;

/// One change the scene makes.
#[derive(Clone)]
enum Step {
    /// Draws the view, then opens the column, as the session window does.
    Open(AgentsPanelView),
    Close,
    Show(AgentsPanelView),
    /// Lays the stage out this wide, which narrows or widens the column over it.
    StageWidth(i32),
}

pub(super) fn run(
    column_width: u32,
    output: PathBuf,
    light: GlassLightPreset,
) -> anyhow::Result<ExitCode> {
    let steps = steps()?;
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        let scene = Scene::open(application, column_width, output, light, exit.clone());
        glib::spawn_future_local(scene.play(steps));
        Ok(())
    })
}

struct Scene {
    window: gtk4::ApplicationWindow,
    /// Holds the stage at the width a step sets, since the column sets the stage's own minimum.
    frame: gtk4::Box,
    sidebar: Rc<AgentsSidebar>,
    column: Rc<AgentsColumn>,
    output: PathBuf,
    exit: SceneExit,
    step: Cell<usize>,
    spilled: Cell<bool>,
}

impl Scene {
    /// A window whose stage holds the closed column, as a session window starts.
    fn open(
        application: &libadwaita::Application,
        column_width: u32,
        output: PathBuf,
        light: GlassLightPreset,
        exit: SceneExit,
    ) -> Rc<Self> {
        let window = gtk4::ApplicationWindow::builder()
            .application(application)
            .decorated(false)
            .default_width(WINDOW_SIZE_PX.0)
            .default_height(WINDOW_SIZE_PX.1)
            .build();
        let display = WidgetExt::display(&window);
        style::load(
            &display,
            ChromeColors::from_config(&GhosttyConfig::default()),
        );
        dev_glass_light::load(&display, light);
        glass_look::load_tint(&display, glass_look::GlassLook::SMOKED);
        let backdrop = gtk4::Box::builder().css_classes(["empty-page"]).build();
        let stage = gtk4::Overlay::builder()
            .child(&backdrop)
            .hexpand(true)
            .build();
        let frame = gtk4::Box::builder()
            .halign(gtk4::Align::Start)
            .width_request(WINDOW_SIZE_PX.0)
            .build();
        frame.append(&stage);
        window.set_child(Some(&frame));
        // The scene opens no menus, so the sidebar's layer stays outside the window.
        let sidebar = AgentsSidebar::new(&OverlayLayer::new(), Rc::new(|_| {}));
        let column = AgentsColumn::new(
            &stage,
            Rc::clone(&sidebar),
            column_width,
            TERMINAL_WIDTH_MIN_PX,
            Rc::new(|_| {}),
        );
        window.present();
        Rc::new(Self {
            window,
            frame,
            sidebar,
            column,
            output,
            exit,
            step: Cell::new(0),
            spilled: Cell::new(false),
        })
    }

    /// Takes each step once the last one settled and checks it, then writes the picture.
    async fn play(self: Rc<Self>, steps: VecDeque<Step>) {
        let mut steps = steps.into_iter();
        loop {
            glib::timeout_future(STEP_DURATION).await;
            if self.step.get() > 0 {
                self.check().await;
            }
            let Some(step) = steps.next() else {
                break;
            };
            self.step.set(self.step.get() + 1);
            match step {
                Step::Open(view) => {
                    self.sidebar.show(&view);
                    self.column.show(true);
                }
                Step::Close => {
                    self.column.show(false);
                }
                Step::Show(view) => self.sidebar.show(&view),
                Step::StageWidth(width) => self.frame.set_width_request(width),
            }
        }
        if !self.spilled.get() {
            self.exit
                .report(dev_scene::write_picture(&self.window, &self.output).await);
        }
        self.window.close();
    }

    /// Fails the scene with what spills, keeping the picture of the first spill.
    async fn check(&self) {
        let sidebar = self.sidebar.widget();
        if !sidebar.is_drawable() {
            return;
        }
        let spills = layout_check::spills(&sidebar);
        if spills.is_empty() {
            return;
        }
        self.exit.fail(format_args!(
            "after step {}, the sidebar spills:\n  {}",
            self.step.get(),
            spills.join("\n  ")
        ));
        if !self.spilled.replace(true) {
            self.exit
                .report(dev_scene::write_picture(&self.window, &self.output).await);
        }
    }
}

/// A working agent on a linked task, as it runs before it needs the owner.
fn arriving(elapsed: &str) -> anyhow::Result<AgentRowView> {
    Ok(AgentRowView {
        context_percent: Some(8),
        activity: "Bash: cargo nextest run -p ember-store".to_owned(),
        task: Some(AgentLinkedTask {
            id: AgentTaskId::try_new("EMB-0151".to_owned())?,
            title: None,
        }),
        ..working(
            EMBER,
            "ember-4",
            elapsed,
            "Choose how offline edits validate",
        )?
    })
}

/// The arriving agent waiting on the owner with `detail`, which only its session can answer.
fn waiting(detail: &str, elapsed: &str) -> anyhow::Result<AgentRowView> {
    Ok(AgentRowView {
        zone: AgentZone::NeedsYou,
        state: AgentState::Waiting,
        activity: detail.to_owned(),
        ask: Some(ask(detail, false, Vec::new())),
        ..arriving(elapsed)?
    })
}

/// Asks as long as an agent's text can be.
const ASK_LONG: &str = "Validation runtime (the open question): offline edits run a short-lived \
    helper that loads the installed editor's storage binding and its document, scene, and token \
    schemas. Rust keeps the commit path and checks each batch, so which runtime owns them?";
const ASK_LONGER: &str = "Validation runtime, revisited: the helper starts in about 300 ms on a \
    cold cache, which each batch of offline edits would pay. One helper per session avoids that \
    but holds the storage lock between batches. Keep the session's helper, or start one per \
    batch?";
const ASK_SHORT: &str = "Keep one helper per session?";

/// The steps in Detailed rows, then again in Compact rows.
fn steps() -> anyhow::Result<VecDeque<Step>> {
    let calm = scene_view(DevAgentsScene::Calm)?;
    let with_working = |row: AgentRowView| {
        let mut view = calm.clone();
        view.working.insert(0, row);
        view
    };
    let with_needing = |row: AgentRowView| AgentsPanelView {
        needing_owner: vec![NeedsYouRow::Agent(row)],
        ..calm.clone()
    };
    let item = NeedsYouRow::Item(waiting_item(
        QUILL,
        "dawn-chorus/3",
        "Dawn chorus, round 3",
        "dawn-chorus/3 · 0 of 4 picked, with the strings, the brass, and both choirs to compare",
    )?);
    let with_item = |rows: Vec<NeedsYouRow>| AgentsPanelView {
        needing_owner: rows,
        ..calm.clone()
    };
    let mut closed = calm.clone();
    closed.closed.insert(
        0,
        AgentRowView {
            zone: AgentZone::Closed,
            state: AgentState::Done(Some(AgentTurnEnding::Answered)),
            elapsed: "<1m ago".to_owned(),
            activity: "Finished its turn".to_owned(),
            ..arriving("<1m")?
        },
    );
    closed.closed_open = true;
    let detailed = [
        Step::Open(with_item(vec![
            NeedsYouRow::Agent(waiting(ASK_LONGER, "<1m")?),
            item.clone(),
        ])),
        Step::Show(with_working(arriving("3m")?)),
        Step::Show(with_needing(waiting(ASK_LONG, "<1m")?)),
        Step::Show(with_needing(waiting(ASK_LONGER, "<1m")?)),
        Step::Show(with_needing(waiting(ASK_LONGER, "1m")?)),
        Step::StageWidth(STAGE_WIDTH_NARROW_PX),
        Step::Show(with_needing(waiting(ASK_LONG, "1m")?)),
        Step::StageWidth(WINDOW_SIZE_PX.0),
        Step::Show(with_needing(waiting(ASK_SHORT, "2m")?)),
        Step::Show(with_working(arriving("<1m")?)),
        Step::Show(with_item(vec![item.clone()])),
        Step::Show(with_item(vec![
            NeedsYouRow::Agent(waiting(ASK_LONG, "<1m")?),
            item,
        ])),
        Step::Show(closed),
        Step::Show(with_needing(waiting(ASK_LONG, "<1m")?)),
        Step::Close,
        Step::Open(with_working(arriving("1m")?)),
        Step::Close,
        Step::Open(with_needing(waiting(ASK_LONGER, "<1m")?)),
        Step::Close,
    ];
    let compact = detailed.clone().map(|step| match step {
        Step::Open(view) => Step::Open(AgentsPanelView {
            agent_rows: SidebarAgentRows::Compact,
            ..view
        }),
        Step::Show(view) => Step::Show(AgentsPanelView {
            agent_rows: SidebarAgentRows::Compact,
            ..view
        }),
        step @ (Step::Close | Step::StageWidth(_)) => step,
    });
    let mut steps: VecDeque<Step> = detailed.into_iter().chain(compact).collect();
    // Ends open on the longest ask in the narrowest column, so the picture shows it cut short.
    steps.push_back(Step::Open(with_needing(waiting(ASK_LONGER, "<1m")?)));
    steps.push_back(Step::StageWidth(STAGE_WIDTH_NARROWEST_PX));
    Ok(steps)
}
