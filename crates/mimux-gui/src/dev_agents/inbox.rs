//! The quake's needs-you strip and sheet over invented agents, at the width the scene is given:
//! the strip alone at the tab row's end, and the sheet open on a permission, a question, a
//! question whose answer was typed into its still open dialog, and a failed turn, each with
//! invented screen lines, as [`crate::agents_inbox_sheet`] draws them.

use std::{path::PathBuf, process::ExitCode, rc::Rc, time::Duration};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::window_shell::{
    agents::{
        PeekScreen,
        app_items::NeedsYouRow,
        inbox::{InboxStripView, InboxView},
    },
    host_monogram::HostMonograms,
};
use mimux_models::{agents::SessionMark, ghostty::config::GhosttyConfig};

use super::{APPLICATION_ID, WINDOW_HEIGHT_PX, needing_owner, remote};

/// The invented host Harbor's agent runs on.
const NOTEBOOK: &str = "notebook";
use crate::{
    agents_inbox_sheet::{InboxSheet, InboxStrip},
    dev_scene::{self, SceneExit},
    dev_tab_menu::{invented_row, invented_terminal, load_invented_terminal_style},
    invocation::DevTabMenuScene,
    motion,
    overlay_layer::{OverlayLayer, PanelSide},
    style::{self, ChromeColors},
    tab_row::TabRow,
};

/// Long enough for a window on a private display to lay out and draw.
const SETTLE_DURATION: Duration = Duration::from_millis(900);

/// What an inbox scene shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum InboxScene {
    /// The strip counting a wait among the needs-you rows, the sheet closed.
    Strip,
    /// The strip counting only a failed turn.
    StripFailed,
    /// The sheet open on a permission request.
    Permission,
    /// The sheet open on a single-select question.
    Question,
    /// The sheet open on a question whose answer was typed into its still open dialog.
    Typed,
    /// The sheet open on a failed turn.
    Failed,
}

pub(super) fn run(scene: InboxScene, width_px: i32, output: PathBuf) -> anyhow::Result<ExitCode> {
    let mut rows = needing_owner()?;
    // Harbor's agent runs on another host, whose marker its row shows.
    if let Some(NeedsYouRow::Agent(harbor)) = rows.get_mut(2) {
        *harbor = remote(NOTEBOOK, harbor.clone())?;
    }
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        open_window(application, scene, (width_px, &output), &rows, exit)
    })
}

fn open_window(
    application: &libadwaita::Application,
    scene: InboxScene,
    (width_px, output): (i32, &PathBuf),
    rows: &[NeedsYouRow],
    exit: &SceneExit,
) -> anyhow::Result<()> {
    if let Some(display) = gdk::Display::default() {
        style::load(
            &display,
            ChromeColors::from_config(&GhosttyConfig::default()),
        );
        gtk4::Settings::for_display(&display).set_gtk_enable_animations(false);
        load_invented_terminal_style(&display);
    }
    let layer = OverlayLayer::new();
    let row = invented_row(DevTabMenuScene::QuakeList)?;
    let tab_row = TabRow::new(&layer, PanelSide::Above, row.hooks);
    tab_row.widget().add_css_class("bottom");
    let strip = InboxStrip::new(Rc::new(|command| eprintln!("strip: {command:?}")));
    tab_row.append_button(strip.widget());
    tab_row.append_button(
        &gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .css_classes(["flat", "tab-row-new"])
            .build(),
    );
    let terminal = invented_terminal(true);
    let stage = gtk4::Overlay::builder().child(&terminal).build();
    let sheet = InboxSheet::new(Rc::new(|command| eprintln!("sheet: {command:?}")));
    stage.add_overlay(sheet.widget());
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .build();
    content.append(&stage);
    content.append(tab_row.widget());
    layer.set_child(&content);
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(width_px)
        .default_height(WINDOW_HEIGHT_PX)
        .child(layer.widget())
        .build();
    tab_row.show(&row.entries, &HostMonograms::default());
    let failed_only: Vec<NeedsYouRow> = rows
        .iter()
        .filter(|row| {
            row.agent().is_some_and(|agent| {
                agent.state == mimux_gui::window_shell::agents::AgentState::Errored
            })
        })
        .cloned()
        .collect();
    let (strip_rows, sheet_view) = match scene {
        InboxScene::Strip => (rows, None),
        InboxScene::StripFailed => (&failed_only[..], None),
        InboxScene::Permission => (rows, Some(sheet_view(rows, 0, PERMISSION_SCREEN))),
        InboxScene::Question => (rows, Some(sheet_view(rows, 2, QUESTION_SCREEN))),
        InboxScene::Typed => (rows, Some(sheet_view(rows, 3, TYPED_SCREEN))),
        InboxScene::Failed => (rows, Some(sheet_view(rows, 4, FAILED_SCREEN))),
    };
    strip.show(Some(&InboxStripView {
        count: strip_rows.len(),
        mark: if strip_rows.len() == failed_only.len() {
            SessionMark::Failed
        } else {
            SessionMark::NeedsOwner
        },
        open: sheet_view.is_some(),
    }));
    window.present();
    let exit = exit.clone();
    let output = output.clone();
    motion::after_frames(window.clone().upcast_ref(), Duration::ZERO, move || {
        sheet.show(
            sheet_view.as_ref(),
            &HostMonograms::new("tower".to_owned(), vec![NOTEBOOK.to_owned()]),
        );
        glib::spawn_future_local(async move {
            glib::timeout_future(SETTLE_DURATION).await;
            exit.report(dev_scene::write_picture(&window, &output).await);
            drop((tab_row, strip, sheet));
            window.close();
        });
    });
    Ok(())
}

fn sheet_view(rows: &[NeedsYouRow], selected: usize, screen: &str) -> InboxView {
    InboxView::new(
        rows.to_vec(),
        Some(selected),
        Some(PeekScreen::Read(screen.to_owned())),
    )
}

const PERMISSION_SCREEN: &str = "● I'll run the store's tests before moving the pins.

● Bash(cargo nextest run -p orbit-store)
  ⎿  Waiting for permission…

────────────────────────────────────────────
 Bash command

   cargo nextest run -p orbit-store

 Do you want to proceed?
 ❯ 1. Yes
   2. No, and tell Claude what to do differently
";

const QUESTION_SCREEN: &str = "● The sync worker retries on every failure today.

● I need to pick a retry policy before I change it.

────────────────────────────────────────────
 Which retry policy should the sync worker use?

 ❯ 1. Exponential backoff
   2. A fixed interval
";

const TYPED_SCREEN: &str = "● Before the backfill I need two choices from you.

────────────────────────────────────────────
 ☒ Tables  ☐ Batch size  ✔ Submit

 Which batch size should each backfill step use?

 ❯ 1. 1,000 rows
   2. 10,000 rows
";

const FAILED_SCREEN: &str = "● Regenerating the client from api/openapi.yaml.

● Bash(just api-client)
  ⎿  wrote 41 files

  ⎿  API Error: 529 {\"type\":\"overloaded_error\"}

>
";
