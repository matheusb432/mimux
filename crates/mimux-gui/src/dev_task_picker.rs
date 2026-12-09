//! `mimux-gui dev-task-picker`: opens the session window's task picker on invented pwf tasks and
//! options, over an invented tab row and terminal text, without a server, then writes the window
//! to a PNG file. A headless window shell holds the picker and derives what it shows, as the
//! session window's does, and the scene runs the commands its keys would, answering the requests
//! the desktop would with invented replies. `just gui task-picker` runs it on a private display.

use std::{path::PathBuf, process::ExitCode, rc::Rc, time::Duration};

use anyhow::Context as _;
use gtk4::{gdk, glib, prelude::*};
use mimux_application::ghostty::ports::{NativeSessionTab, NativeTabUpdate};
use mimux_client::MimuxClient;
use mimux_gui::{
    tab_terminal::TerminalStreamConnector,
    terminal_cells::terminal_defaults,
    window_capabilities::WindowCapabilities,
    window_shell::{
        RenderRequest, ShellCommand, ShellEvent, TerminalLauncher, WindowShell,
        host_monogram::HostMonograms,
        tabs::SessionTab,
        task_picker::{
            TaskPickerAddFailure, TaskPickerCommand, TaskPickerFetched, TaskPickerField,
            TaskPickerRelation, TaskPickerReply, TaskPickerRequest, TaskPickerTab, TaskPickerView,
        },
    },
};
use mimux_models::{
    HostSession, SessionName,
    agents::{AgentHarness, AgentTaskId},
    connections::ConnectionOrigin,
    ghostty::config::GhosttyConfig,
    task_session::{
        AgentAccountName, AgentChoice, AgentModelName, TaskSessionAgent, TaskSessionDefaults,
        TaskSessionEffort, TaskSessionOptions, TaskSessionSnippet, TaskSessionSnippetId,
    },
    task_tracker::{
        TrackedTask, TrackedTaskBody, TrackedTaskBoxName, TrackedTaskClaim, TrackedTaskClaimAgent,
        TrackedTaskDraft, TrackedTaskGroup, TrackedTaskListing, TrackedTaskTier, TrackedTaskTitle,
    },
};
use mimux_terminal_engine::{CellPixelSize, EngineOptions, GridSize, Padding, SurfaceLayout};
use tokio::sync::{mpsc, oneshot};

use crate::{
    dev_glass_light,
    dev_scene::{self, SceneExit},
    dev_tab_glow::TabGlowPreset,
    dev_tab_menu,
    invocation::{DevTabMenuScene, DevTaskPickerArguments, DevTaskPickerScene},
    motion,
    overlay_layer::{OverlayLayer, PanelSide},
    style::{self, ChromeColors},
    tab_row::{TabGlowLook, TabRow},
    task_picker_view::TaskPickerOverlay,
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevTaskPicker";
/// Room for the whole card at its widest.
const WINDOW_SIZE_PX: (i32, i32) = (1180, 760);
/// Narrower than the card's preview needs.
const NARROW_SIZE_PX: (i32, i32) = (640, 600);
/// Smaller than the card's natural height.
const SMALL_SIZE_PX: (i32, i32) = (520, 420);
/// Long enough for a window on a private display to lay out.
const SETTLE_DURATION: Duration = Duration::from_millis(900);
/// No server answers here; the shell never connects, since the scene opens no tab.
const NO_SERVER: &str = "http://127.0.0.1:9";

pub(crate) fn run(arguments: &DevTaskPickerArguments) -> anyhow::Result<ExitCode> {
    let view = picker_view(arguments.scene).context("inventing the picker's tasks")?;
    let output = arguments.output.clone();
    let size = match arguments.scene {
        DevTaskPickerScene::Narrow => NARROW_SIZE_PX,
        DevTaskPickerScene::Small => SMALL_SIZE_PX,
        DevTaskPickerScene::Default
        | DevTaskPickerScene::Options
        | DevTaskPickerScene::Failed
        | DevTaskPickerScene::NewTitle
        | DevTaskPickerScene::NewShorthand
        | DevTaskPickerScene::NewOutside
        | DevTaskPickerScene::NewMarked
        | DevTaskPickerScene::NewAdded
        | DevTaskPickerScene::NewFailed
        | DevTaskPickerScene::Marked
        | DevTaskPickerScene::MarkedGroup => WINDOW_SIZE_PX,
    };
    let window = InventedWindow {
        size,
        outside_projects: matches!(arguments.scene, DevTaskPickerScene::NewOutside),
        tab_glow: arguments
            .tab_glow
            .map_or(TabGlowLook::WINDOW, TabGlowPreset::look),
    };
    let light = arguments.glass_light;
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        dev_glass_light::load_on_default_display(light);
        open_window(application, &view, &window, output, exit)
    })
}

/// The window around the picker.
struct InventedWindow {
    size: (i32, i32),
    /// Whether the tab row shows a session outside every project.
    outside_projects: bool,
    tab_glow: TabGlowLook,
}

fn open_window(
    application: &libadwaita::Application,
    view: &TaskPickerView,
    invented: &InventedWindow,
    output: PathBuf,
    exit: &SceneExit,
) -> anyhow::Result<()> {
    let (width, height) = invented.size;
    if let Some(display) = gdk::Display::default() {
        style::load(
            &display,
            ChromeColors::from_config(&GhosttyConfig::default()),
        );
        // The picture shows the open picker, not a frame of its motion, however slowly a private
        // display draws.
        gtk4::Settings::for_display(&display).set_gtk_enable_animations(false);
        dev_tab_menu::load_invented_terminal_style(&display);
    }
    let layer = OverlayLayer::new();
    let row = if invented.outside_projects {
        dev_tab_menu::invented_row_outside_projects()?
    } else {
        dev_tab_menu::invented_row(DevTabMenuScene::Live)?
    };
    let tab_row = TabRow::new(&layer, PanelSide::Below, row.hooks);
    tab_row.set_glow_look(invented.tab_glow);
    tab_row.show(&row.entries, &HostMonograms::default());
    let terminal = dev_tab_menu::invented_terminal(false);
    let stage = gtk4::Overlay::builder()
        .child(&terminal)
        .vexpand(true)
        .build();
    let picker = TaskPickerOverlay::new(Rc::new(|command| eprintln!("{command:?}")));
    stage.add_overlay(picker.widget());
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .build();
    content.append(tab_row.widget());
    content.append(&stage);
    layer.set_child(&content);
    layer.guard(&terminal);
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(width)
        .default_height(height)
        .child(layer.widget())
        .build();
    style::show_window_background(
        &window,
        ChromeColors::from_config(&GhosttyConfig::default()),
    );
    picker.show(Some(view), true);
    window.present();
    let exit = exit.clone();
    motion::after_frames(window.clone().upcast_ref(), Duration::ZERO, move || {
        glib::spawn_future_local(async move {
            glib::timeout_future(SETTLE_DURATION).await;
            exit.report(dev_scene::write_picture(&window, &output).await);
            drop((picker, tab_row, layer));
            window.close();
        });
    });
    Ok(())
}

/// What the picker shows in `scene`, as a headless window shell derives it from the commands the
/// scene runs.
pub(crate) fn picker_view(scene: DevTaskPickerScene) -> anyhow::Result<TaskPickerView> {
    with_headless_shell(|shell, requests| {
        if let Some(new_scene) = NewTaskScene::from_picker_scene(scene) {
            return new_task_view(shell, requests, &new_scene);
        }
        if matches!(
            scene,
            DevTaskPickerScene::Marked | DevTaskPickerScene::MarkedGroup
        ) {
            show_invented_tab(shell, false)?;
        }
        anyhow::ensure!(shell.open_task_picker(), "the shell offers no task picker");
        let fetch = std::iter::from_fn(|| requests.try_recv().ok())
            .find_map(|event| match event {
                ShellEvent::TaskPicker(TaskPickerRequest::Fetch(id)) => Some(id),
                _ => None,
            })
            .context("the picker asked for no tasks")?;
        let fetched = match scene {
            DevTaskPickerScene::Failed => {
                let unreachable = "pwf cannot reach its server: connection refused (os error \
                                   111); start pwf's server, then open the picker again"
                    .to_owned();
                TaskPickerFetched {
                    id: fetch,
                    tasks: Err(unreachable.clone()),
                    options: Err(unreachable),
                }
            }
            DevTaskPickerScene::Default
            | DevTaskPickerScene::Options
            | DevTaskPickerScene::Narrow
            | DevTaskPickerScene::Small
            | DevTaskPickerScene::NewTitle
            | DevTaskPickerScene::NewShorthand
            | DevTaskPickerScene::NewOutside
            | DevTaskPickerScene::NewMarked
            | DevTaskPickerScene::NewAdded
            | DevTaskPickerScene::NewFailed
            | DevTaskPickerScene::Marked
            | DevTaskPickerScene::MarkedGroup => TaskPickerFetched {
                id: fetch,
                tasks: Ok(invented_tasks()?),
                options: Ok(invented_options()?),
            },
        };
        shell.handle(ShellCommand::TaskPicker(TaskPickerReply::Fetched(fetched)));
        if matches!(
            scene,
            DevTaskPickerScene::Options | DevTaskPickerScene::Small
        ) {
            choose_options(shell);
        }
        match scene {
            DevTaskPickerScene::Marked => mark_then_search(shell),
            DevTaskPickerScene::MarkedGroup => {
                shell
                    .task_picker_command(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group));
            }
            _ => {}
        }
        shell.task_picker_view().context("the picker closed")
    })
}

/// Runs `scene` on a headless profile-tabs window shell, which reaches no server, with the
/// events it sends the desktop.
pub(crate) fn with_headless_shell<T>(
    scene: impl FnOnce(&mut WindowShell, &mut mpsc::UnboundedReceiver<ShellEvent>) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    with_headless_shell_of(WindowCapabilities::MAIN, scene)
}

/// Runs `scene` on a headless window shell of a window with `capabilities`, as
/// [`with_headless_shell`] does for a session window.
pub(crate) fn with_headless_shell_of<T>(
    capabilities: WindowCapabilities,
    scene: impl FnOnce(&mut WindowShell, &mut mpsc::UnboundedReceiver<ShellEvent>) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .context("starting the shell's runtime")?;
    let connector = {
        let _context = runtime.enter();
        TerminalStreamConnector::new(
            MimuxClient::connect_lazy(NO_SERVER.to_owned())?,
            ConnectionOrigin::parse(NO_SERVER)?,
        )
    };
    let launcher = TerminalLauncher {
        runtime: runtime.handle().clone(),
        connector: Some(connector),
        engine: EngineOptions {
            layout: SurfaceLayout {
                grid: GridSize::new(
                    std::num::NonZeroU16::MIN.saturating_add(79),
                    std::num::NonZeroU16::MIN.saturating_add(23),
                ),
                cell: CellPixelSize::new(
                    std::num::NonZeroU32::MIN.saturating_add(9),
                    std::num::NonZeroU32::MIN.saturating_add(19),
                ),
                padding: Padding::default(),
            },
            scrollback_bytes_max: 0,
        },
        defaults: terminal_defaults(&GhosttyConfig::default()),
        settings: None,
        local_shell: None,
    };
    let (events, mut requests) = mpsc::unbounded_channel();
    let (mut shell, _notices) = WindowShell::new(launcher, events, capabilities);
    let result = scene(&mut shell, &mut requests);
    drop(shell);
    runtime.shutdown_background();
    result
}

/// What a New task row scene types and does, and what pwf answers.
struct NewTaskScene {
    /// The search text.
    typed: &'static str,
    /// The task pwf drafts from it: its title and Markdown body.
    drafted: (&'static str, &'static str),
    outside_projects: bool,
    /// Marks two tasks and chooses options first.
    marks: bool,
    /// Moves the highlight to the New task row, which matching tasks precede.
    page_down: bool,
    then: NewTaskStep,
}

/// What the scene does once the New task row's task is typed.
enum NewTaskStep {
    Nothing,
    /// Alt+Enter, which pwf answers with the added task.
    AddOnly,
    /// Ctrl+Enter, whose add pwf never answers.
    AddUnanswered,
}

/// A title that ranks one task first and matches another by scattered letters.
const TITLE: (&str, (&str, &str)) = ("keep tiles warm", ("keep tiles warm", ""));
/// Items before a section marker form a list above the sections.
const SHORTHAND: (&str, (&str, &str)) = (
    "gui: keep tiles warm / evict by age / keep the hot set /c the cache drops tiles on pan",
    (
        "gui: keep tiles warm",
        "- evict by age\n- keep the hot set\n\n# Context\n\n- the cache drops tiles on pan\n",
    ),
);
/// The ID pwf gives the added task.
const ADDED_ID: &str = "ATL-0043";

impl NewTaskScene {
    fn from_picker_scene(scene: DevTaskPickerScene) -> Option<Self> {
        let new_scene = |(typed, drafted): (&'static str, (&'static str, &'static str))| Self {
            typed,
            drafted,
            outside_projects: false,
            marks: false,
            page_down: false,
            then: NewTaskStep::Nothing,
        };
        Some(match scene {
            DevTaskPickerScene::Default
            | DevTaskPickerScene::Options
            | DevTaskPickerScene::Failed
            | DevTaskPickerScene::Narrow
            | DevTaskPickerScene::Small
            | DevTaskPickerScene::Marked
            | DevTaskPickerScene::MarkedGroup => return None,
            DevTaskPickerScene::NewTitle => Self {
                page_down: true,
                ..new_scene(TITLE)
            },
            DevTaskPickerScene::NewShorthand => new_scene(SHORTHAND),
            DevTaskPickerScene::NewOutside => Self {
                outside_projects: true,
                ..new_scene(SHORTHAND)
            },
            DevTaskPickerScene::NewMarked => Self {
                marks: true,
                ..new_scene(SHORTHAND)
            },
            DevTaskPickerScene::NewAdded => Self {
                page_down: true,
                then: NewTaskStep::AddOnly,
                ..new_scene(TITLE)
            },
            DevTaskPickerScene::NewFailed => Self {
                then: NewTaskStep::AddUnanswered,
                ..new_scene(SHORTHAND)
            },
        })
    }
}

/// Shows Atlas's tab, or a scratch session's after it, opens the picker on the invented tasks,
/// and runs `scene`, answering the requests the desktop would.
fn new_task_view(
    shell: &mut WindowShell,
    requests: &mut mpsc::UnboundedReceiver<ShellEvent>,
    scene: &NewTaskScene,
) -> anyhow::Result<TaskPickerView> {
    show_invented_tab(shell, scene.outside_projects)?;
    anyhow::ensure!(shell.open_task_picker(), "the shell offers no task picker");
    let mut listing = new_task_listing()?;
    answer(shell, requests, scene, &mut listing)?;
    if scene.marks {
        shell.task_picker_command(TaskPickerCommand::ToggleMark);
        shell.task_picker_command(TaskPickerCommand::ToggleMark);
        choose_session_options(shell);
    }
    shell.task_picker_command(TaskPickerCommand::SetText {
        field: TaskPickerField::Search,
        text: scene.typed.to_owned(),
    });
    if scene.page_down {
        shell.task_picker_command(TaskPickerCommand::Last);
    }
    answer(shell, requests, scene, &mut listing)?;
    match scene.then {
        NewTaskStep::Nothing => {}
        NewTaskStep::AddOnly => shell.task_picker_command(TaskPickerCommand::AddNewTask),
        NewTaskStep::AddUnanswered => {
            shell.task_picker_command(TaskPickerCommand::Dispatch(TaskPickerTab::Current));
        }
    }
    // An add's answer asks for the tasks again, which the second round answers.
    answer(shell, requests, scene, &mut listing)?;
    answer(shell, requests, scene, &mut listing)?;
    shell.task_picker_view().context("the picker closed")
}

/// Opens Atlas's `atlas` tab, and with `outside_projects` a scratch session's after it, and shows
/// the last.
fn show_invented_tab(shell: &mut WindowShell, outside_projects: bool) -> anyhow::Result<()> {
    let tab = |name: &str, project| -> anyhow::Result<_> {
        Ok(NativeSessionTab {
            key: format!("1:{name}"),
            session: HostSession::local(SessionName::try_new(name.to_owned())?),
            title: name.to_owned(),
            project,
        })
    };
    let mut create = vec![tab("atlas", Some(dev_tab_menu::invented_atlas()?))?];
    if outside_projects {
        create.push(tab("scratch", None)?);
    }
    let order = create.iter().map(|tab| tab.key.clone()).collect();
    let update = NativeTabUpdate {
        close: Vec::new(),
        create,
        order,
    };
    let (reply, mut applied) = oneshot::channel();
    shell.handle(ShellCommand::Render(RenderRequest::UpdateTabs(
        update, reply,
    )));
    // The shell answers at once.
    applied
        .try_recv()
        .context("the shell did not open the tabs")??;
    let shown = shell
        .tabs()
        .sessions()
        .last()
        .map(SessionTab::id)
        .context("the shell opened no tab")?;
    shell.select(shown);
    Ok(())
}

/// Answers what the picker asked of the desktop so far as pwf would: the listing, the scene's
/// draft, the added task, which later listings include, or no answer in time.
fn answer(
    shell: &mut WindowShell,
    requests: &mut mpsc::UnboundedReceiver<ShellEvent>,
    scene: &NewTaskScene,
    listing: &mut TrackedTaskListing,
) -> anyhow::Result<()> {
    let asked: Vec<TaskPickerRequest> = std::iter::from_fn(|| requests.try_recv().ok())
        .filter_map(|event| match event {
            ShellEvent::TaskPicker(request) => Some(request),
            _ => None,
        })
        .collect();
    for request in asked {
        let reply = match request {
            TaskPickerRequest::Fetch(id) => TaskPickerReply::Fetched(TaskPickerFetched {
                id,
                tasks: Ok(listing.clone()),
                options: Ok(invented_options()?),
            }),
            TaskPickerRequest::Draft(draft) => {
                let (title, body) = scene.drafted;
                TaskPickerReply::Drafted {
                    id: draft.id,
                    draft: Ok(TrackedTaskDraft {
                        title: TrackedTaskTitle::try_new(title.to_owned())?,
                        body: TrackedTaskBody::from_text(body.to_owned()),
                    }),
                }
            }
            TaskPickerRequest::Add(add) => TaskPickerReply::Added {
                id: add.id,
                outcome: match scene.then {
                    NewTaskStep::AddUnanswered => Err(TaskPickerAddFailure::Unconfirmed(
                        "pwf cannot reach its server: the server never answered".to_owned(),
                    )),
                    NewTaskStep::Nothing | NewTaskStep::AddOnly => {
                        let added = added_task(scene.drafted.0)?;
                        listing.tasks.push(added.clone());
                        Ok(added)
                    }
                },
            },
            TaskPickerRequest::Dispatch(_) | TaskPickerRequest::Save(_) => continue,
        };
        shell.handle(ShellCommand::TaskPicker(reply));
    }
    Ok(())
}

/// The task pwf adds, titled `title`.
fn added_task(title: &str) -> anyhow::Result<TrackedTask> {
    Ok(TrackedTask {
        id: AgentTaskId::try_new(ADDED_ID.to_owned())?,
        title: TrackedTaskTitle::try_new(title.to_owned())?,
        effort: None,
        priority: None,
        created_on: "2026-11-11".parse()?,
        blocked_by: Vec::new(),
        claim: None,
        group: None,
        body: TrackedTaskBody::from_text(String::new()),
    })
}

/// The invented tasks with two more whose titles the title scenes match, and none left out.
fn new_task_listing() -> anyhow::Result<TrackedTaskListing> {
    let mut listing = invented_tasks()?;
    listing.skipped_task_count = 0;
    for (id, title, created_on, tier) in [
        (
            "ATL-0039",
            "keep tiles warm across zoom levels",
            "2026-11-06",
            TrackedTaskTier::Medium,
        ),
        (
            "HAR-0011",
            "keep berth tiles warm on the harbor map",
            "2026-10-27",
            TrackedTaskTier::Low,
        ),
    ] {
        listing.tasks.push(TrackedTask {
            id: AgentTaskId::try_new(id.to_owned())?,
            title: TrackedTaskTitle::try_new(title.to_owned())?,
            effort: Some(tier),
            priority: Some(tier),
            created_on: created_on.parse()?,
            blocked_by: Vec::new(),
            claim: None,
            group: None,
            body: TrackedTaskBody::from_text(
                "Zooming out drops the tiles of the level left.".to_owned(),
            ),
        });
    }
    Ok(listing)
}

/// Marks two of Atlas's tasks, chooses snippets, an agent, an effort, a model, and a prompt, then
/// tries to mark one of Orbit's, which the picker refuses.
fn choose_options(shell: &mut WindowShell) {
    let text = |field, text: &str| TaskPickerCommand::SetText {
        field,
        text: text.to_owned(),
    };
    shell.task_picker_command(TaskPickerCommand::ToggleMark);
    shell.task_picker_command(TaskPickerCommand::ToggleMark);
    choose_session_options(shell);
    for command in [
        text(
            TaskPickerField::Prompt,
            "Start from the failing detour test in route/plan.rs",
        ),
        TaskPickerCommand::Focus(TaskPickerField::Prompt),
        TaskPickerCommand::Highlight(2),
        TaskPickerCommand::ToggleMark,
    ] {
        shell.task_picker_command(command);
    }
}

/// Marks two of Atlas's tasks, then searches for a third, which hides them.
fn mark_then_search(shell: &mut WindowShell) {
    for command in [
        TaskPickerCommand::ToggleMark,
        TaskPickerCommand::ToggleMark,
        TaskPickerCommand::SetText {
            field: TaskPickerField::Search,
            text: "waypoints".to_owned(),
        },
    ] {
        shell.task_picker_command(command);
    }
}

/// Chooses snippets, an agent, an effort, and a model.
fn choose_session_options(shell: &mut WindowShell) {
    for command in [
        TaskPickerCommand::ToggleSnippet(0),
        TaskPickerCommand::ToggleSnippet(1),
        TaskPickerCommand::ToggleSnippet(3),
        TaskPickerCommand::CycleAgent { forward: true },
        TaskPickerCommand::CycleAgent { forward: true },
        TaskPickerCommand::CycleEffort { forward: false },
        TaskPickerCommand::SetText {
            field: TaskPickerField::Model,
            text: "sonnet".to_owned(),
        },
    ] {
        shell.task_picker_command(command);
    }
}

/// Atlas's, Orbit's, and Harbor's active tasks: Atlas's are in its `routing` group, where one
/// runs and another waits on it, and Harbor's body is longer than the picker reads.
fn invented_tasks() -> anyhow::Result<TrackedTaskListing> {
    let task = |id: &str, title: &str, created_on: &str, body: &str| -> anyhow::Result<_> {
        Ok(TrackedTask {
            id: AgentTaskId::try_new(id.to_owned())?,
            title: TrackedTaskTitle::try_new(title.to_owned())?,
            effort: None,
            priority: None,
            created_on: created_on.parse()?,
            blocked_by: Vec::new(),
            claim: None,
            group: id
                .starts_with("ATL-")
                .then(|| TrackedTaskGroup::try_new("routing".to_owned()))
                .transpose()?,
            body: TrackedTaskBody::from_text(body.to_owned()),
        })
    };
    let tiers = |task: TrackedTask, effort, priority| TrackedTask {
        effort: Some(effort),
        priority: Some(priority),
        ..task
    };
    let detour = tiers(
        task(
            "ATL-0042",
            "rejoin the route after a detour",
            "2026-11-10",
            DETOUR_BODY,
        )?,
        TrackedTaskTier::High,
        TrackedTaskTier::Highest,
    );
    let tiles = TrackedTask {
        claim: Some(TrackedTaskClaim {
            agent: TrackedTaskClaimAgent::try_new("codex".to_owned())?,
            box_name: Some(TrackedTaskBoxName::try_new("desk".to_owned())?),
        }),
        ..tiers(
            task(
                "ATL-0041",
                "keep warm tiles in the cache when the viewport pans",
                "2026-11-09",
                "Panning evicts tiles the next frame needs again.",
            )?,
            TrackedTaskTier::Medium,
            TrackedTaskTier::High,
        )
    };
    let waypoints = TrackedTask {
        blocked_by: vec![AgentTaskId::try_new("ATL-0041".to_owned())?],
        ..tiers(
            task(
                "ATL-0038",
                "waypoints keep their order on reload",
                "2026-11-04",
                "Reloading a saved route sorts its waypoints by name.",
            )?,
            TrackedTaskTier::Low,
            TrackedTaskTier::Medium,
        )
    };
    let harbor_body = format!(
        "# Export the dock schedule\n\n{}",
        "Each berth lists its arrivals, departures, and the pilot on duty. ".repeat(1200)
    );
    Ok(TrackedTaskListing {
        tasks: vec![
            detour,
            tiles,
            waypoints,
            tiers(
                task(
                    "ORB-0107",
                    "show pass times in the observer's time zone",
                    "2026-11-08",
                    "Pass times print in UTC.",
                )?,
                TrackedTaskTier::Medium,
                TrackedTaskTier::Medium,
            ),
            task(
                "ORB-0106",
                "ground track drifts near the poles",
                "2026-11-02",
                "The track bends away from the pole on the map.",
            )?,
            tiers(
                task(
                    "HAR-0012",
                    "export the dock schedule as CSV",
                    "2026-10-28",
                    &harbor_body,
                )?,
                TrackedTaskTier::High,
                TrackedTaskTier::Low,
            ),
        ],
        skipped_task_count: 1,
    })
}

const DETOUR_BODY: &str = "## Goal

After a closed road forces a **detour**, the planner keeps the detour's legs and never rejoins
the original route, so the remaining waypoints are skipped.

## Steps

1. Find the first waypoint after the closure that the detour can reach.
2. Splice the detour into the plan at that waypoint.
3. Keep the original legs from there on.

```rust
plan.rejoin(detour, after_closure)?;
```

## Done when

- `cargo test -p atlas-route` passes, including a test with two closures in a row.
- The map draws the rejoined route without a gap.
";

/// Snippets `w`, `g`, `s`, `sub`, and `t`; Claude Code through two accounts and Codex; every
/// effort.
fn invented_options() -> anyhow::Result<TaskSessionOptions> {
    let snippet = |id: &str, text: Option<&str>| -> anyhow::Result<_> {
        Ok(TaskSessionSnippet {
            id: TaskSessionSnippetId::try_new(id.to_owned())?,
            text: text.map(str::to_owned),
        })
    };
    let account = |name: &str| AgentAccountName::try_new(name.to_owned());
    Ok(TaskSessionOptions {
        snippets: vec![
            snippet("w", None)?,
            snippet("g", Some("Commit as you go."))?,
            snippet("s", Some("Summarize what changed at the end."))?,
            snippet("sub", Some("Use subagents for independent work."))?,
            snippet("t", Some("Write the failing test first."))?,
        ],
        agents: vec![
            TaskSessionAgent {
                harness: AgentHarness::ClaudeCode,
                accounts: vec![account("main")?, account("work")?],
            },
            TaskSessionAgent {
                harness: AgentHarness::Codex,
                accounts: Vec::new(),
            },
        ],
        efforts: TaskSessionEffort::ALL.to_vec(),
        defaults: TaskSessionDefaults {
            agent: AgentChoice {
                harness: AgentHarness::ClaudeCode,
                account: Some(account("main")?),
            },
            model: Some(AgentModelName::try_new("opus".to_owned())?),
            effort: TaskSessionEffort::Xhigh,
            model_efforts: Vec::new(),
            effort_fallback: TaskSessionEffort::High,
        },
    })
}
