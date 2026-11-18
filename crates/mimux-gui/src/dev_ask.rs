//! `mimux-gui dev-ask`: draws the Ask window's header bar over invented conversation text, or
//! saying the conversation is starting over an empty terminal, in the chrome colors of a Ghostty
//! configuration that sets none, without a server, then writes the window to a PNG file.

use std::{path::PathBuf, process::ExitCode, time::Duration};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::ask::ASK_STARTING_ACTIVITY;
use mimux_models::ghostty::config::GhosttyConfig;

use crate::{
    ask_header::AskHeaderBar,
    dev_glass_light,
    dev_scene::{self, SceneExit},
    dev_tab_menu,
    invocation::DevAskArguments,
    motion,
    style::{self, ChromeColors},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevAsk";
const WINDOW_WIDTH_PX: i32 = 980;
const WINDOW_HEIGHT_PX: i32 = 420;
const LABEL: &str = "ask · Mimux";
const CONVERSATION: &str = "> which sessions are waiting on me?

● Two agents wait on you:
  - atlas-3 asks whether to keep the detour cache (task ATL-0142).
  - mimux-2 asks to run the migration against the dev database.

> answer atlas-3 with the recommended choice

● Answered atlas-3: keep the cache, as its recommended option says.

╭──────────────────────────────────────────────────────────────╮
│ >                                                            │
╰──────────────────────────────────────────────────────────────╯";
/// Long enough for a window on a private display to lay out.
const SETTLE_DURATION: Duration = Duration::from_millis(600);

pub(crate) fn run(arguments: &DevAskArguments) -> anyhow::Result<ExitCode> {
    let output = arguments.output.clone();
    let starting = arguments.starting;
    let light = arguments.glass_light;
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        dev_glass_light::load_on_default_display(light);
        open_window(application, output, starting, exit);
        Ok(())
    })
}

fn open_window(
    application: &libadwaita::Application,
    output: PathBuf,
    starting: bool,
    exit: &SceneExit,
) {
    if let Some(display) = gdk::Display::default() {
        style::load(
            &display,
            ChromeColors::from_config(&GhosttyConfig::default()),
        );
        dev_tab_menu::load_invented_terminal_style(&display);
    }
    let header = AskHeaderBar::new();
    let (activity, conversation) = if starting {
        (ASK_STARTING_ACTIVITY, "")
    } else {
        ("", CONVERSATION)
    };
    header.show(LABEL, activity);
    let text = gtk4::Label::builder()
        .label(conversation)
        .xalign(0.0)
        .yalign(0.0)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Start)
        .margin_start(8)
        .margin_top(6)
        .css_classes(["invented-terminal"])
        .build();
    let terminal = gtk4::Box::builder()
        .vexpand(true)
        .css_classes(["empty-page"])
        .build();
    terminal.append(&text);
    let content = libadwaita::ToolbarView::new();
    content.add_top_bar(header.widget());
    content.set_content(Some(&terminal));
    let window = libadwaita::ApplicationWindow::builder()
        .application(application)
        .default_width(WINDOW_WIDTH_PX)
        .default_height(WINDOW_HEIGHT_PX)
        .content(&content)
        .build()
        .upcast::<gtk4::ApplicationWindow>();
    style::show_window_background(
        &window,
        ChromeColors::from_config(&GhosttyConfig::default()),
    );
    window.present();
    let exit = exit.clone();
    motion::after_frames(window.clone().upcast_ref(), Duration::ZERO, move || {
        glib::spawn_future_local(async move {
            glib::timeout_future(SETTLE_DURATION).await;
            exit.report(dev_scene::write_picture(&window, &output).await);
            drop(header);
            window.close();
        });
    });
}
