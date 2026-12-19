//! The session window scene of `mimux-gui dev-agents`: the Agents column open in
//! [the session window's own frame and features](crate::session_window::ChromePreview), with
//! invented tabs in its top bar, over the window's empty stage. Where the glass and panel scenes
//! compose the column and the top bar themselves, this one lays them out as the window does, so
//! its picture shows the column's width and its place below the bar as the owner sees them. The
//! Branches window scene also opens the Branches panel beside the stage.

use std::process::ExitCode;

use anyhow::Context as _;
use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::{
    agents::{AgentsPanelView, BranchesView},
    host_monogram::HostMonograms,
    row::TabRowEntry,
    side_panel::SidePanel,
};

use super::SETTLE_DURATION;
use crate::{
    application, dev_glass_light, dev_scene, dev_tab_menu,
    invocation::{DevAgentsArguments, DevTabMenuScene},
    session_window::ChromePreview,
    terminal_config::ConfigSource,
    window_view::{AgentsView, FrameView, Page, TopBarView, WindowView},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevAgents.Window";
/// The window's size in logical pixels, the glass scenes' window's.
const WINDOW_SIZE_PX: (i32, i32) = (1360, 860);

pub(super) fn run(
    view: AgentsPanelView,
    branches: Option<BranchesView>,
    arguments: &DevAgentsArguments,
) -> anyhow::Result<ExitCode> {
    let directory = tempfile::tempdir().context("making the scene's directory")?;
    let application = dev_scene::register(APPLICATION_ID)?;
    let config = ConfigSource::File(directory.path().join("config"))
        .load(application::expected_content_scale())
        .context("measuring the terminal font")?
        .config;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .context("starting the scene's runtime")?;
    let tabs = dev_tab_menu::invented_row(DevTabMenuScene::Agent)?.entries;
    let column_width = arguments.width.unsigned_abs();
    let light = arguments.glass_light;
    let output = arguments.output.clone();
    Ok(dev_scene::run_registered(
        &application,
        move |application, exit| {
            // The picture shows the open column rather than a frame of its motion, however slowly a
            // private display draws.
            if let Some(settings) = gtk4::Settings::default() {
                settings.set_gtk_enable_animations(false);
            }
            let preview =
                ChromePreview::new(application, config, column_width, runtime.handle().clone());
            let window = preview.window().clone();
            dev_glass_light::load(&WidgetExt::display(&window), light);
            let (width, height) = WINDOW_SIZE_PX;
            window.set_default_size(width, height);
            preview.show(&window_view(tabs.clone(), view.clone(), None));
            window.present();
            let exit = exit.clone();
            glib::spawn_future_local(async move {
                if branches.is_some() {
                    // The slot opens at its width beside the stage once the window has its own.
                    glib::timeout_future(SETTLE_DURATION).await;
                    preview.place_slot_below_top_bar();
                    preview.show(&window_view(tabs, view, branches));
                }
                // Keeps the chrome and the runtime its file viewer holds until the picture is
                // taken.
                let _kept = (preview, runtime);
                glib::timeout_future(SETTLE_DURATION).await;
                exit.report(dev_scene::write_picture(&window, &output).await);
                window.close();
            });
            Ok(())
        },
    ))
}

/// What the window draws with `tabs` in its top bar, `panel` in its open Agents column, and
/// `branches` in the Branches panel when given, with no tab's terminal shown.
fn window_view(
    tabs: Vec<TabRowEntry>,
    panel: AgentsPanelView,
    branches: Option<BranchesView>,
) -> WindowView {
    WindowView {
        host_shelves: Vec::new(),
        tabs,
        surfaces: Vec::new(),
        page: Page::Empty,
        scratch_frame: false,
        terminal: None,
        connection_notice: None,
        server_lost: false,
        profile_selector: Vec::new(),
        profile_id: None,
        lost_server: None,
        palette: None,
        task_picker: None,
        catalog_editor: None,
        drop_card: None,
        upload_status: None,
        host_monograms: HostMonograms::default(),
        start_panel: Some(SidePanel::Agents),
        end_panel: branches.as_ref().map(|_| SidePanel::Branches),
        closing: false,
        shown_session: None,
        agents: Some(AgentsView {
            needing_owner: panel.needing_owner.len(),
            to_review: panel.to_review.len(),
            panel: Some(panel),
            resume_prompt: None,
        }),
        branches,
        session_list: None,
        inbox: None,
        frame: FrameView::TopBar(TopBarView {
            agent_tour: None,
            tab_move_failure: None,
        }),
    }
}
