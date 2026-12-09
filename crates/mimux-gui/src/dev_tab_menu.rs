//! `mimux-gui dev-tab-menu`: draws the tab row with invented sessions over invented terminal text
//! and opens one tab's menu on the window's overlay layer, without a server, then writes the
//! window to a PNG file. The menu derives from the invented state as the window derives it, and the
//! kill scenes click Kill once as the owner does. With no terminal surface beneath it, the menu
//! shows the tint it draws where nothing blurs. The quake list scenes open the quake's session list
//! instead, derived as the quake derives it, and the host scenes show the card over a tab whose
//! host is not answering, asleep or off as the serving box inferred, or gone to sleep as it
//! announced, and the [host-away scenes](host_away) a window whose host is asleep or off.
//! `just gui tab-menu` runs it on a private display.

mod host_away;

use std::{path::PathBuf, process::ExitCode, rc::Rc, sync::Arc, time::Duration};

use anyhow::Context as _;
use gtk4::{gdk, glib, prelude::*};
use mimux_application::ghostty::ports::{NativeSessionTab, NativeTabProject, NativeTabUpdate};
use mimux_gui::{
    quake::list::{QuakeContext, QuakeList, QuakeListCommand, QuakeListView, QuakeTab},
    tab_terminal::{AttachError, AttachmentState},
    window_capabilities::{WindowCapabilities, WindowLayout},
    window_shell::{
        host_monogram::HostMonograms,
        row::{HostBadge, TabLabel, TabRowEntry, TabRowKey},
        status_card::StatusCardAction,
        tab_menu::{TabMenuAgent, TabMenuContext, tab_menu},
        tabs::{NativeTabId, SessionTab, WindowTabs},
    },
};
use mimux_models::{
    HostSession, ProjectAppearance, ProjectColor, ProjectIcon, ProjectId, ProjectName, RemoteHost,
    RemoteHostConnection, RemoteHostListing, RemoteHostSessions, RemoteHostTime,
    RemoteHostUnavailable, SessionName,
    agents::{AgentConversationId, AgentHarness, AgentKey, AgentThreadKey},
    ghostty::config::GhosttyConfig,
    terminal_catalog::{TerminalCatalog, TerminalCatalogSession},
};

use self::host_away::HostAwayScene;
use crate::{
    dev_glass_light,
    dev_scene::{self, SceneExit},
    dev_tab_glow::TabGlowPreset,
    invocation::{DevTabMenuArguments, DevTabMenuScene},
    motion,
    overlay_layer::{OverlayLayer, PanelSide},
    quake_overlay::QuakeOverlay,
    style::{self, ChromeColors},
    surface_status::SurfaceStatus,
    tab_row::{TabGlowLook, TabRow, tab_menu::TabMenuHooks},
};

/// What the scenes name this machine.
pub(crate) const INVENTED_HOST: &str = "desk";
const APPLICATION_ID: &str = "io.github.mimux.Gui.DevTabMenu";
const WINDOW_WIDTH_PX: i32 = 980;
const QUAKE_WIDTH_PX: i32 = 640;
/// Tall enough for the agents tab's menu below it.
const WINDOW_HEIGHT_PX: i32 = 560;
/// How long before the scene the host-unavailable scene's host last answered.
const HOST_LAST_REACHED_BEFORE: Duration = Duration::from_mins(12);
/// A quake shorter than its menu, so the menu scrolls.
const QUAKE_SHORT_HEIGHT_PX: i32 = 160;
/// Sets the invented terminal text as a terminal draws it.
const INVENTED_TERMINAL_CSS: &str =
    ".invented-terminal { font-family: monospace; font-size: 10.5pt; color: alpha(white, 0.82); }";
/// Long enough for a window on a private display to lay out, and its menu to open.
const SETTLE_DURATION: Duration = Duration::from_millis(900);

/// An invented session tab: its session, project, program, and how it stands.
struct InventedTab {
    session: HostSession,
    project: Option<NativeTabProject>,
    program: Option<&'static str>,
    card: Option<StatusCardAction>,
    offline: bool,
    agents: Vec<TabMenuAgent>,
    pinned: bool,
}

/// A scene's tab row: its entries, the menus its tabs derive, and the tab whose menu the scene
/// opens.
pub(crate) struct InventedRow {
    pub(crate) entries: Vec<TabRowEntry>,
    pub(crate) hooks: TabMenuHooks,
    pub(crate) opened: NativeTabId,
}

/// The tab row `scene` invents, for another scene's window.
pub(crate) fn invented_row(scene: DevTabMenuScene) -> anyhow::Result<InventedRow> {
    row_of(self::scene(scene)?)
}

/// The live scene's tab row with a scratch session outside every project last and shown.
pub(crate) fn invented_row_outside_projects() -> anyhow::Result<InventedRow> {
    let mut scene = self::scene(DevTabMenuScene::Live)?;
    let mut scratch = tab(HostSession::local(name("scratch")?), None);
    scratch.program = Some("zsh");
    scene.tabs.push(scratch);
    scene.opened = scene.tabs.len() - 1;
    row_of(scene)
}

/// Atlas, the project of the live scene's shown tab.
pub(crate) fn invented_atlas() -> anyhow::Result<NativeTabProject> {
    project("ATL", "Atlas", "compass", (0xe5, 0x60, 0x4f))
}

fn row_of(scene: Scene) -> anyhow::Result<InventedRow> {
    let scene = Rc::new(scene);
    let ids = tab_ids(&scene)?;
    let entries = entries(&scene, &ids);
    let hooks = hooks(&scene, &ids, &entries);
    Ok(InventedRow {
        entries,
        hooks,
        opened: ids[scene.opened],
    })
}

/// The invented window: its tabs, which the menu opens on, and the catalog its menus read.
struct Scene {
    window: WindowCapabilities,
    tabs: Vec<InventedTab>,
    opened: usize,
    /// Clicks the menu's Kill once, or asks the quake list to kill the selected session.
    clicks_kill: bool,
    /// Opens the quake's session list rather than the tab's menu.
    opens_list: bool,
    /// Shows the opened tab's card, naming its host that is not answering, rather than its menu.
    /// Why the shown tab's host is not answering, which the host scenes' card says.
    host_card: Option<mimux_models::RemoteHostUnavailableCause>,
    catalog: TerminalCatalog,
    /// Running sessions outside every project, which the quake list offers.
    sessions_outside_projects: Vec<HostSession>,
    height_px: i32,
}

pub(crate) fn run(arguments: &DevTabMenuArguments) -> anyhow::Result<ExitCode> {
    let output = arguments.output.clone();
    let light = arguments.glass_light;
    let glow = arguments
        .tab_glow
        .map_or(TabGlowLook::WINDOW, TabGlowPreset::look);
    if let Some(away) = HostAwayScene::from_menu_scene(arguments.scene) {
        return dev_scene::run(APPLICATION_ID, move |application, exit| {
            dev_glass_light::load_on_default_display(light);
            host_away::open_window(application, away, (output, glow), exit)
        });
    }
    let scene = Rc::new(scene(arguments.scene).context("inventing the tab row's sessions")?);
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        dev_glass_light::load_on_default_display(light);
        open_window(application, &scene, (output, glow), exit)
    })
}

fn open_window(
    application: &libadwaita::Application,
    scene: &Rc<Scene>,
    (output, glow): (PathBuf, TabGlowLook),
    exit: &SceneExit,
) -> anyhow::Result<()> {
    if let Some(display) = gdk::Display::default() {
        style::load(
            &display,
            ChromeColors::from_config(&GhosttyConfig::default()),
        );
        // The picture shows the open menu, not a frame of its motion, however slowly a private
        // display draws.
        gtk4::Settings::for_display(&display).set_gtk_enable_animations(false);
        load_invented_terminal_style(&display);
    }
    let ids = tab_ids(scene)?;
    let entries = entries(scene, &ids);
    let list_view = scene
        .opens_list
        .then(|| quake_list_view(scene, &ids))
        .transpose()?;
    let quake = scene.window.layout == WindowLayout::BottomTabs;
    let hooks = hooks(scene, &ids, &entries);
    let layer = OverlayLayer::new();
    let tab_row = TabRow::new(
        &layer,
        if quake {
            PanelSide::Above
        } else {
            PanelSide::Below
        },
        hooks,
    );
    tab_row.set_glow_look(glow);
    let terminal = invented_terminal(quake);
    let stage = gtk4::Overlay::builder().child(&terminal).build();
    let card = scene
        .host_card
        .map(|cause| host_card(&stage, ids[scene.opened], cause))
        .transpose()?;
    let list = list_view.map(|view| {
        let list = QuakeOverlay::new(
            Rc::new(|command| eprintln!("list: {command:?}")),
            INVENTED_HOST.to_owned(),
        );
        stage.add_overlay(list.widget());
        (list, view)
    });
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .build();
    if quake {
        tab_row.widget().add_css_class("bottom");
        content.append(&stage);
        content.append(tab_row.widget());
    } else {
        content.append(tab_row.widget());
        content.append(&stage);
    }
    layer.set_child(&content);
    layer.guard(&terminal);
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(if quake {
            QUAKE_WIDTH_PX
        } else {
            WINDOW_WIDTH_PX
        })
        .default_height(scene.height_px)
        .child(layer.widget())
        .build();
    tab_row.show(&entries, &HostMonograms::default());
    window.present();
    let opened = ids[scene.opened];
    let clicks_kill = scene.clicks_kill;
    let exit = exit.clone();
    let tab_row = Rc::new(tab_row);
    motion::after_frames(window.clone().upcast_ref(), Duration::ZERO, move || {
        if let Some((list, view)) = &list {
            list.show(Some(view), true, &HostMonograms::default());
        } else if card.is_none() {
            tab_row.open_menu(opened);
            if clicks_kill {
                click(layer.widget().upcast_ref(), "Kill session");
            }
        }
        glib::spawn_future_local(async move {
            glib::timeout_future(SETTLE_DURATION).await;
            exit.report(dev_scene::write_picture(&window, &output).await);
            drop(tab_row);
            window.close();
        });
    });
    Ok(())
}

/// Lays the card of a tab whose host `notebook` went to sleep, as the serving box tells, over
/// `stage`.
fn host_card(
    stage: &gtk4::Overlay,
    id: NativeTabId,
    cause: mimux_models::RemoteHostUnavailableCause,
) -> anyhow::Result<SurfaceStatus> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let reached = now.saturating_sub(HOST_LAST_REACHED_BEFORE);
    let reached = RemoteHostTime::from_unix_millis(i64::try_from(reached.as_millis())?);
    let unavailable = RemoteHostUnavailable::new(
        RemoteHost::try_new("notebook".to_owned())?,
        "Tailscale holds notebook as offline".to_owned(),
        cause,
        RemoteHostConnection::try_new(
            Some(reached),
            Some(RemoteHostTime::from_unix_millis(i64::try_from(
                now.as_millis(),
            )?)),
            Some(reached),
        )?,
    );
    let status = SurfaceStatus::new(id);
    stage.add_overlay(status.widget());
    status.set_shown(true);
    status.show_attachment(&AttachmentState::Disconnected {
        cause: Arc::new(AttachError::HostUnavailable(Box::new(unavailable))),
        retry_at: std::time::Instant::now() + Duration::from_secs(15),
    });
    Ok(status)
}

/// The quake's list as the quake derives it from the scene's tabs: opened on the shown tab, and
/// asking to kill its session when the scene kills.
fn quake_list_view(scene: &Scene, ids: &[NativeTabId]) -> anyhow::Result<QuakeListView> {
    let context = QuakeContext {
        holds_local_shells: false,
        tabs: scene
            .tabs
            .iter()
            .zip(ids)
            .enumerate()
            .map(|(index, (tab, id))| QuakeTab {
                id: *id,
                session: tab.session.clone(),
                mark: None,
                selected: index == scene.opened,
                stopped: tab.card == Some(StatusCardAction::Reopen),
                attached: mimux_models::terminal::AttachedTerminal::Session,
                project: tab.project.clone(),
            })
            .collect(),
        catalog: Some(&scene.catalog),
        sessions_outside_projects: &scene.sessions_outside_projects,
        shelves: Vec::new(),
    };
    let mut list = QuakeList::default();
    list.command(QuakeListCommand::Toggle, &context);
    if scene.clicks_kill {
        list.command(QuakeListCommand::Kill, &context);
    }
    list.view(&context)
        .context("the opened quake list shows nothing")
}

/// Draws invented terminal text on `display`, in labels with the `invented-terminal` class, as a
/// terminal draws its text.
pub(crate) fn load_invented_terminal_style(display: &gdk::Display) {
    let invented = gtk4::CssProvider::new();
    invented.load_from_string(INVENTED_TERMINAL_CSS);
    gtk4::style_context_add_provider_for_display(
        display,
        &invented,
        gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
    );
}

/// Invented shell output where the terminal draws, so the menu shows over text as it would.
pub(crate) fn invented_terminal(quake: bool) -> gtk4::Box {
    const SESSION: &str = "~/src/atlas $ cargo test -p atlas-route
   Compiling atlas-route v0.4.2 (/home/dev/src/atlas/crates/atlas-route)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 4.81s
     Running unittests src/lib.rs (target/debug/deps/atlas_route-3f1c09a2)

running 42 tests
test graph::tests::closed_edges_are_skipped ... ok
test graph::tests::waypoints_keep_their_order ... ok
test plan::tests::a_detour_rejoins_the_route ... ok
test plan::tests::empty_plans_cost_nothing ... ok
test tiles::tests::tiles_wrap_at_the_antimeridian ... ok

test result: ok. 42 passed; 0 failed; 0 ignored; finished in 0.31s

~/src/atlas $ git log --oneline -3
a41c2e7 feat(route): rejoin the route after a detour
9b03f11 fix(tiles): wrap tiles at the antimeridian
52d8e40 test(graph): skip closed edges
~/src/atlas $ ";
    const QUAKE: &str = "~ $ cargo watch -x test
[Running 'cargo test']
test result: ok. 12 passed; 0 failed
[Finished running. Exit status: 0]";
    let text = gtk4::Label::builder()
        .label(if quake { QUAKE } else { SESSION })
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
    terminal
}

/// The window's tab ids for the scene's tabs, in order, as its tab inventory hands them out.
fn tab_ids(scene: &Scene) -> anyhow::Result<Vec<NativeTabId>> {
    let mut tabs = WindowTabs::with_startup_picker();
    let create = scene
        .tabs
        .iter()
        .map(|tab| NativeSessionTab {
            key: tab.session.key(),
            session: tab.session.clone(),
            title: tab.session.name().to_string(),
            project: tab.project.clone(),
        })
        .collect();
    let plan = tabs.plan_update(
        &NativeTabUpdate {
            close: Vec::new(),
            create,
            order: Vec::new(),
        },
        0,
    )?;
    tabs.apply(plan);
    Ok(tabs.sessions().iter().map(SessionTab::id).collect())
}

fn entries(scene: &Scene, ids: &[NativeTabId]) -> Vec<TabRowEntry> {
    scene
        .tabs
        .iter()
        .zip(ids)
        .enumerate()
        .map(|(index, (tab, id))| TabRowEntry {
            id: *id,
            key: TabRowKey::Session(tab.session.clone()),
            label: TabLabel {
                primary: tab.session.name().to_string(),
                program: tab.program.map(str::to_owned),
            },
            host: tab.session.host().map(|host| HostBadge {
                host: host.clone(),
                offline: tab.offline,
            }),
            project: tab.project.clone(),
            mark: None,
            selected: index == scene.opened,
            stopped: tab.card == Some(StatusCardAction::Reopen),
            scratch: false,
        })
        .collect()
}

/// Derives each tab's menu from the scene, as the window derives it from its state.
fn hooks(scene: &Rc<Scene>, ids: &[NativeTabId], entries: &[TabRowEntry]) -> TabMenuHooks {
    let scene = Rc::clone(scene);
    let ids = ids.to_vec();
    let entries = entries.to_vec();
    TabMenuHooks {
        source: Rc::new(move |id, kill| {
            let index = ids.iter().position(|candidate| *candidate == id)?;
            let tab = &scene.tabs[index];
            let open_sessions: Vec<&HostSession> =
                scene.tabs.iter().map(|tab| &tab.session).collect();
            Some(tab_menu(&TabMenuContext {
                entry: &entries[index],
                window: scene.window,
                card: tab.card,
                catalog: Some(&scene.catalog),
                open_sessions: &open_sessions,
                agents: &tab.agents,
                pinned: tab.pinned,
                kill,
            }))
        }),
        handler: Rc::new(|id, command| eprintln!("tab {}: {command:?}", id.get())),
    }
}

/// Clicks the first button within `root`, such as the overlay layer, that reads `label`.
fn click(root: &gtk4::Widget, label: &str) {
    if let Some(button) = find_button(root, label) {
        button.emit_clicked();
    } else {
        eprintln!("no button reads {label}");
    }
}

fn find_button(widget: &gtk4::Widget, label: &str) -> Option<gtk4::Button> {
    if let Some(button) = widget.downcast_ref::<gtk4::Button>()
        && reads(widget, label)
    {
        return Some(button.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(button) = find_button(&current, label) {
            return Some(button);
        }
        child = current.next_sibling();
    }
    None
}

fn reads(widget: &gtk4::Widget, label: &str) -> bool {
    if widget
        .downcast_ref::<gtk4::Label>()
        .is_some_and(|text| text.label() == label)
    {
        return true;
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if reads(&current, label) {
            return true;
        }
        child = current.next_sibling();
    }
    false
}

fn name(name: &str) -> anyhow::Result<SessionName> {
    Ok(SessionName::try_new(name.to_owned())?)
}

fn project(
    id: &str,
    project_name: &str,
    icon: &str,
    rgb: (u8, u8, u8),
) -> anyhow::Result<NativeTabProject> {
    let (red, green, blue) = rgb;
    Ok(NativeTabProject {
        id: ProjectId::try_new(id.to_owned())?,
        name: ProjectName::try_new(project_name.to_owned())?,
        appearance: ProjectAppearance::with_inherited_color(
            ProjectIcon::try_new(icon.to_owned())?,
            ProjectColor::from_rgb(red, green, blue),
        ),
    })
}

fn agent(conversation: &str, harness: AgentHarness, title: &str) -> anyhow::Result<TabMenuAgent> {
    Ok(TabMenuAgent {
        key: AgentKey {
            host: None,
            thread: AgentThreadKey {
                harness,
                conversation: AgentConversationId::try_new(conversation.to_owned())?,
            },
        },
        title: title.to_owned(),
        harness,
    })
}

fn tab(session: HostSession, project: Option<&NativeTabProject>) -> InventedTab {
    InventedTab {
        session,
        project: project.cloned(),
        program: None,
        card: None,
        offline: false,
        agents: Vec::new(),
        pinned: false,
    }
}

fn catalog_row(
    project: &NativeTabProject,
    session: HostSession,
    live: bool,
    host_offer: bool,
) -> TerminalCatalogSession {
    TerminalCatalogSession {
        project: project.id.clone(),
        project_name: project.name.clone(),
        session,
        appearance: project.appearance.clone(),
        live,
        in_profile: true,
        host_offer,
    }
}

/// Atlas runs `atlas` and `atlas-2` on this machine, which offers `atlas-1`; Orbit's `orbit`
/// stopped; Harbor's `harbor` runs on `notebook`, which stopped answering; the quake keeps the
/// scratch sessions `quake` and `quake-1`, whose terminal stopped.
fn scene(scene: DevTabMenuScene) -> anyhow::Result<Scene> {
    let atlas = invented_atlas()?;
    let orbit = project("ORB", "Orbit", "orbit", (0x4d, 0xb6, 0xe6))?;
    let harbor = project("HAR", "Harbor", "anchor", (0x45, 0xc4, 0xa0))?;
    let notebook = RemoteHost::try_new("notebook".to_owned())?;
    let local = |session: &str| name(session).map(HostSession::local);
    let catalog = TerminalCatalog {
        profiles: Vec::new(),
        sessions: vec![
            catalog_row(&atlas, local("atlas")?, true, false),
            catalog_row(&atlas, local("atlas-1")?, false, false),
            catalog_row(&atlas, local("atlas-2")?, true, false),
            catalog_row(&orbit, local("orbit")?, false, false),
            catalog_row(&orbit, local("orbit-1")?, false, false),
            catalog_row(
                &harbor,
                HostSession::remote(notebook.clone(), name("harbor")?),
                true,
                false,
            ),
        ],
        remote_hosts: vec![RemoteHostSessions {
            host: notebook.clone(),
            listing: RemoteHostListing::Unreachable {
                cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                reason: "ssh: connect to host notebook port 22: No route to host".to_owned(),
                last_known_sessions: vec![name("harbor")?],
            },
            connection: RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }],
    };
    if let Some(quake) = quake_scene(scene, &catalog)? {
        return Ok(quake);
    }
    let mut editing = tab(local("atlas")?, Some(&atlas));
    editing.program = Some("nvim notes.md");
    let mut agents = tab(local("atlas-2")?, Some(&atlas));
    agents.program = Some("claude");
    agents.pinned = true;
    agents.agents = vec![
        agent("one", AgentHarness::ClaudeCode, "Draw the tab menu")?,
        agent("two", AgentHarness::Codex, "Review the drop math")?,
    ];
    let mut stopped = tab(local("orbit")?, Some(&orbit));
    stopped.card = Some(StatusCardAction::Reopen);
    let mut offline = tab(
        HostSession::remote(notebook, name("harbor")?),
        Some(&harbor),
    );
    offline.offline = true;
    offline.card = Some(StatusCardAction::Retry);
    let opened = match scene {
        DevTabMenuScene::Live
        | DevTabMenuScene::HostAway
        | DevTabMenuScene::HostAwayTabs
        | DevTabMenuScene::HostAwayCard
        | DevTabMenuScene::HostAwayQuakeList
        | DevTabMenuScene::HostAwayLostCard
        | DevTabMenuScene::HostAwayPausedCard
        | DevTabMenuScene::HostAwayQuakeHosts
        | DevTabMenuScene::HostAwaySessionRows
        | DevTabMenuScene::HostAwayWaker
        | DevTabMenuScene::HostWoken
        | DevTabMenuScene::Kill
        | DevTabMenuScene::Quake
        | DevTabMenuScene::QuakeShort
        | DevTabMenuScene::QuakeList
        | DevTabMenuScene::QuakeListKill => 0,
        DevTabMenuScene::Agent | DevTabMenuScene::AgentKill => 1,
        DevTabMenuScene::Stopped => 2,
        DevTabMenuScene::Offline
        | DevTabMenuScene::HostUnavailable
        | DevTabMenuScene::HostWentToSleep => 3,
    };
    Ok(Scene {
        window: WindowCapabilities::MAIN,
        tabs: vec![editing, agents, stopped, offline],
        opened,
        clicks_kill: matches!(scene, DevTabMenuScene::Kill | DevTabMenuScene::AgentKill),
        opens_list: false,
        host_card: host_card_cause(scene),
        catalog,
        sessions_outside_projects: Vec::new(),
        height_px: WINDOW_HEIGHT_PX,
    })
}

/// Why the shown tab's host is not answering in the scenes that show its card.
const fn host_card_cause(
    scene: DevTabMenuScene,
) -> Option<mimux_models::RemoteHostUnavailableCause> {
    match scene {
        DevTabMenuScene::HostUnavailable => {
            Some(mimux_models::RemoteHostUnavailableCause::AsleepOrOff)
        }
        DevTabMenuScene::HostWentToSleep => {
            Some(mimux_models::RemoteHostUnavailableCause::WentToSleep {
                reason: mimux_models::RemoteHostSleepReason::Idle,
            })
        }
        DevTabMenuScene::Live
        | DevTabMenuScene::HostAway
        | DevTabMenuScene::HostAwayTabs
        | DevTabMenuScene::HostAwayCard
        | DevTabMenuScene::HostAwayQuakeList
        | DevTabMenuScene::HostAwayLostCard
        | DevTabMenuScene::HostAwayPausedCard
        | DevTabMenuScene::HostAwayQuakeHosts
        | DevTabMenuScene::HostAwaySessionRows
        | DevTabMenuScene::HostAwayWaker
        | DevTabMenuScene::HostWoken
        | DevTabMenuScene::Stopped
        | DevTabMenuScene::Agent
        | DevTabMenuScene::Kill
        | DevTabMenuScene::Offline
        | DevTabMenuScene::Quake
        | DevTabMenuScene::AgentKill
        | DevTabMenuScene::QuakeShort
        | DevTabMenuScene::QuakeList
        | DevTabMenuScene::QuakeListKill => None,
    }
}

/// The quake's scenes over `catalog`: a stopped scratch tab's menu, the menu in a quake too short
/// for it, and the session list; `None` for the session window's scenes.
fn quake_scene(scene: DevTabMenuScene, catalog: &TerminalCatalog) -> anyhow::Result<Option<Scene>> {
    let local = |session: &str| name(session).map(HostSession::local);
    let quake = |tabs, opened| Scene {
        window: WindowCapabilities::QUAKE,
        tabs,
        opened,
        clicks_kill: false,
        opens_list: false,
        host_card: None,
        catalog: catalog.clone(),
        sessions_outside_projects: Vec::new(),
        height_px: WINDOW_HEIGHT_PX,
    };
    let mut watching = tab(local("quake")?, None);
    watching.program = Some("cargo watch -x test");
    let scene = match scene {
        DevTabMenuScene::Quake => {
            let mut stopped = tab(local("quake-1")?, None);
            stopped.card = Some(StatusCardAction::Reopen);
            quake(vec![tab(local("quake")?, None), stopped], 1)
        }
        DevTabMenuScene::QuakeShort => {
            let mut stopped = tab(local("quake-2")?, None);
            stopped.card = Some(StatusCardAction::Reopen);
            stopped.program = Some("htop");
            Scene {
                height_px: QUAKE_SHORT_HEIGHT_PX,
                ..quake(vec![watching, tab(local("quake-1")?, None), stopped], 2)
            }
        }
        DevTabMenuScene::QuakeList | DevTabMenuScene::QuakeListKill => {
            // `laptop` answers, so the shown session's row can move there and its footer, the
            // widest, names Left and Right too.
            let mut catalog = catalog.clone();
            catalog.remote_hosts.push(RemoteHostSessions {
                host: RemoteHost::try_new("laptop".to_owned())?,
                listing: RemoteHostListing::Running(vec![name("quake")?]),
                connection: RemoteHostConnection::default(),
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            });
            Scene {
                clicks_kill: matches!(scene, DevTabMenuScene::QuakeListKill),
                opens_list: true,
                catalog,
                sessions_outside_projects: vec![
                    local("quake")?,
                    local("quake-1")?,
                    local("scratch")?,
                ],
                ..quake(vec![watching, tab(local("quake-1")?, None)], 0)
            }
        }
        DevTabMenuScene::Live
        | DevTabMenuScene::Stopped
        | DevTabMenuScene::Agent
        | DevTabMenuScene::Kill
        | DevTabMenuScene::Offline
        | DevTabMenuScene::HostUnavailable
        | DevTabMenuScene::HostWentToSleep
        | DevTabMenuScene::HostAway
        | DevTabMenuScene::HostAwayTabs
        | DevTabMenuScene::HostAwayCard
        | DevTabMenuScene::HostAwayQuakeList
        | DevTabMenuScene::HostAwayLostCard
        | DevTabMenuScene::HostAwayPausedCard
        | DevTabMenuScene::HostAwayQuakeHosts
        | DevTabMenuScene::HostAwaySessionRows
        | DevTabMenuScene::HostAwayWaker
        | DevTabMenuScene::HostWoken
        | DevTabMenuScene::AgentKill => return Ok(None),
    };
    Ok(Some(scene))
}
