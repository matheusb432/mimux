//! `mimux-gui dev-agents`: draws the Agents sidebar with invented agents, without a server, and
//! writes it to a PNG file, so its look can be checked without real agents waiting on anyone.
//! `just gui agents-preview` runs it on a private display. Most scenes draw the bare sidebar over
//! the terminal's flat background, the Resume scene with its confirmation over a wider stage; the
//! [glass scenes](glass) draw its column over a terminal, and [the session window
//! scene](window_frame) in the session window's own frame. [The Branches scenes](branches) draw
//! the Branches panel alone, and in the session window's frame beside the open column.
//! `mimux-gui dev-frame-budget` measures the panel scenes' window under loads, through
//! [`run_frame_budget`].

mod arrival;
mod branches;
mod glass;
mod inbox;
mod layout_check;
mod window_frame;

use std::{
    cell::Cell, collections::VecDeque, num::NonZeroU32, panic::resume_unwind, path::PathBuf,
    process::ExitCode, rc::Rc, time::Duration,
};

use anyhow::Context as _;
use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::agents::{
    AgentAnswerChoice, AgentAskView, AgentLinkedTask, AgentResumePromptView, AgentResumeStage,
    AgentRowFreshness, AgentRowQuestion, AgentRowQuestionKind, AgentRowSubagents, AgentRowView,
    AgentState, AgentZone, AgentsPanelView, ClosedSearchMore, ClosedSearchStatus, ClosedSearchView,
    app_items::{AppItemKey, AppItemRowView, AppRevealFailure, NeedsYouRow},
    usage::UsageView,
};
use mimux_models::{
    HostSession, ProjectAppearance, ProjectColor, ProjectIcon, RemoteHost, SessionName,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentConversationId, AgentHarness, AgentKey,
        AgentTaskId, AgentThreadEndReason, AgentThreadKey, AgentTime, AgentTurnEnding, ClaudeHome,
    },
    apps::{
        AppId, AppLink,
        items::{AppIcon, AppIconFormat, AppItemId},
    },
    claude_usage::{
        ClaudeAccount, ClaudeAccountName, ClaudeAccountUsage, ClaudeUsage, ClaudeUsageSnapshot,
        UsagePercent, UsageWindow, UsageWindows,
    },
    ghostty::config::GhosttyConfig,
};
use mimux_wire::usage_display::{
    SidebarAgentRows, SidebarSubagentMark, SidebarUsageWindows, UsageDisplayChoices,
};

use crate::{
    agents_panel::{AgentsPanel, AgentsPanelHandler},
    agents_resume_modal::ResumeModal,
    agents_sidebar::{AgentsSidebar, RESTARTS_MAX},
    dev_glass_light::{self, GlassLightPreset},
    dev_scene::{self, SceneExit},
    glass_look,
    invocation::{
        DevAgentsArguments, DevAgentsScene, DevCatalogEditorState, DevFrameBudgetArguments,
    },
    motion,
    overlay_layer::OverlayLayer,
    side_panel_view::SlotPanel,
    style::{self, ChromeColors},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevAgents";
const WINDOW_HEIGHT_PX: i32 = 780;
/// The Resume scene's stage, wide enough for the confirmation beside the sidebar.
const RESUME_STAGE_WIDTH_PX: i32 = 1000;
/// Long enough for a window on a private display to lay out and draw.
const SETTLE_DURATION: Duration = Duration::from_millis(900);
/// Longer than a row's fade and the Closed list's fold, so their timers have fired by the next
/// step.
const SPENT_TIMERS_DURATION: Duration = Duration::from_millis(900);

/// Shows one step's view in whichever panel the scene draws.
type ShowStep = Rc<dyn Fn(&AgentsPanelView)>;

/// An invented project's icon and color.
type Project = (&'static str, (u8, u8, u8));

const ATLAS: Project = ("compass", (0xe5, 0x60, 0x4f));
const ORBIT: Project = ("orbit", (0x4d, 0xb6, 0xe6));
const QUILL: Project = ("feather", (0xd8, 0xa6, 0x57));
const HARBOR: Project = ("anchor", (0x45, 0xc4, 0xa0));
const FERN: Project = ("leaf", (0x7c, 0xc3, 0x5a));
const EMBER: Project = ("flame", (0xee, 0x8a, 0x3c));
const BASALT: Project = ("mountain", (0xa4, 0x8c, 0xf2));
const TIDE: Project = ("waves", (0x5b, 0x8d, 0xef));

/// What the window draws and where its picture goes.
struct Picture {
    view: AgentsPanelView,
    /// The views to show in turn once the window is up.
    steps: VecDeque<AgentsPanelView>,
    /// Draws through a restarting sidebar instead of a bare panel.
    failing_draws: Option<FailingDraws>,
    width_px: i32,
    output: PathBuf,
    light: GlassLightPreset,
}

/// How a sidebar's draws fail, and how many calls to the draw that should take over two draws.
#[derive(Clone, Copy)]
struct FailingDraws {
    panics: u32,
    calls_expected: u32,
}

/// How a scene's rows mark their running subagents, as the settings picker's choices do.
#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
pub(crate) enum DevSubagentMark {
    #[default]
    Orbit,
    Trail,
}

impl DevSubagentMark {
    const fn mark(self) -> SidebarSubagentMark {
        match self {
            Self::Orbit => SidebarSubagentMark::Orbit,
            Self::Trail => SidebarSubagentMark::Trail,
        }
    }
}

pub(crate) fn run(arguments: &DevAgentsArguments) -> anyhow::Result<ExitCode> {
    if let Some(scene) = inbox_scene(arguments.scene) {
        return inbox::run(scene, arguments.width, arguments.output.clone());
    }
    if let DevAgentsScene::Arrival = arguments.scene {
        return arrival::run(
            arguments.width.unsigned_abs(),
            arguments.output.clone(),
            arguments.glass_light,
        );
    }
    let view = AgentsPanelView {
        subagent_mark: arguments.subagent_mark.mark(),
        ..scene_view(arguments.scene).context("inventing the sidebar's agents")?
    };
    if let Some(shader) = glass_shader(arguments.scene) {
        anyhow::ensure!(
            !arguments.plain || arguments.shaders.is_empty(),
            "a plain scene runs no shader"
        );
        let shader = match (shader && !arguments.plain, arguments.shaders.as_slice()) {
            (false, _) => glass::SceneShader::Plain,
            (true, []) => glass::SceneShader::Landscape,
            (true, files) => glass::SceneShader::Files(files.to_vec()),
        };
        return glass::run(glass::GlassScene {
            view,
            shader,
            look: glass::look(arguments)?,
            light: arguments.glass_light,
            column_width: arguments.width.unsigned_abs(),
            output: arguments.output.clone(),
            drag_log: arguments.drag_log.clone(),
            panel: scene_panel(arguments.scene, arguments.catalog_editor),
            size: if matches!(arguments.scene, DevAgentsScene::PanelCatalogEditor) {
                arguments.catalog_editor.window_size()
            } else {
                glass::WINDOW_SIZE_PX
            },
            stylesheet: arguments.stylesheet.clone(),
            tab_glow: arguments.tab_glow.map_or(
                crate::tab_row::TabGlowLook::WINDOW,
                crate::dev_tab_glow::TabGlowPreset::look,
            ),
        });
    }
    anyhow::ensure!(
        arguments.drag_log.is_none(),
        "only the glass scenes have a column to drag"
    );
    match arguments.scene {
        DevAgentsScene::SessionWindow => return window_frame::run(view, None, arguments),
        DevAgentsScene::BranchesWindow => {
            return window_frame::run(view, Some(branches::view(false)?), arguments);
        }
        DevAgentsScene::BranchesPanel | DevAgentsScene::BranchesPanelConfirm => {
            let confirming = matches!(arguments.scene, DevAgentsScene::BranchesPanelConfirm);
            return branches::run(
                branches::view(confirming)?,
                arguments.output.clone(),
                arguments.glass_light,
            );
        }
        _ => {}
    }
    let steps = match arguments.scene {
        DevAgentsScene::Reopen => reopen_steps()?,
        _ => VecDeque::new(),
    };
    let failing_draws = match arguments.scene {
        DevAgentsScene::Restart => Some(FailingDraws {
            panics: 1,
            // The panic, its restart's draw, and the second draw.
            calls_expected: 3,
        }),
        DevAgentsScene::RestartLimit => Some(FailingDraws {
            panics: u32::MAX,
            // The first draw and each restart's; the stopped sidebar skips the second.
            calls_expected: 1 + u32::try_from(RESTARTS_MAX)?,
        }),
        _ => None,
    };
    let picture = Picture {
        view,
        steps,
        failing_draws,
        width_px: arguments.width,
        output: arguments.output.clone(),
        light: arguments.glass_light,
    };
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        open_window(application, &picture, exit);
        Ok(())
    })
}

/// Measures the terminal's frames on the main thread and the render thread in the session
/// window's chrome over the triage agents, as [the frame budget scene](glass::frame_budget)
/// describes.
pub(crate) fn run_frame_budget(arguments: &DevFrameBudgetArguments) -> anyhow::Result<ExitCode> {
    let view = scene_view(DevAgentsScene::PanelChrome).context("inventing the sidebar's agents")?;
    glass::frame_budget::run(view, arguments)
}

/// The quake's inbox scene `scene` draws; `None` for the sidebar's scenes.
const fn inbox_scene(scene: DevAgentsScene) -> Option<inbox::InboxScene> {
    Some(match scene {
        DevAgentsScene::InboxStrip => inbox::InboxScene::Strip,
        DevAgentsScene::InboxStripFailed => inbox::InboxScene::StripFailed,
        DevAgentsScene::InboxPermission => inbox::InboxScene::Permission,
        DevAgentsScene::InboxQuestion => inbox::InboxScene::Question,
        DevAgentsScene::InboxTyped => inbox::InboxScene::Typed,
        DevAgentsScene::InboxFailed => inbox::InboxScene::Failed,
        _ => return None,
    })
}

/// The window's panel `scene` opens, in the window's chrome.
const fn scene_panel(
    scene: DevAgentsScene,
    state: DevCatalogEditorState,
) -> Option<glass::ScenePanel> {
    match scene {
        DevAgentsScene::PanelChrome => Some(glass::ScenePanel::Chrome),
        DevAgentsScene::PanelUsage => Some(glass::ScenePanel::Usage),
        DevAgentsScene::PanelAnswers => Some(glass::ScenePanel::Answers),
        DevAgentsScene::PanelProfile => Some(glass::ScenePanel::Profile),
        DevAgentsScene::PanelTabMenu => Some(glass::ScenePanel::TabMenu),
        DevAgentsScene::PanelAppearance => Some(glass::ScenePanel::Appearance),
        DevAgentsScene::PanelShaders => Some(glass::ScenePanel::Shaders),
        DevAgentsScene::PanelPalette => Some(glass::ScenePanel::Card(glass::CardKind::Palette)),
        DevAgentsScene::PanelCatalogEditor => Some(glass::ScenePanel::Card(
            glass::CardKind::CatalogEditor(state),
        )),
        DevAgentsScene::PanelPaletteProfiles => {
            Some(glass::ScenePanel::Card(glass::CardKind::PaletteProfiles))
        }
        DevAgentsScene::PanelTaskPicker => {
            Some(glass::ScenePanel::Card(glass::CardKind::TaskPicker))
        }
        DevAgentsScene::PanelScratch => Some(glass::ScenePanel::Scratch),
        DevAgentsScene::PanelTabGlow => Some(glass::ScenePanel::TabGlow),
        _ => None,
    }
}

/// Whether `scene` draws the glass column over a terminal, and with a shader; `None`
/// for the bare sidebar.
const fn glass_shader(scene: DevAgentsScene) -> Option<bool> {
    match scene {
        DevAgentsScene::GlassTriage
        | DevAgentsScene::GlassCalm
        | DevAgentsScene::GlassCompact
        | DevAgentsScene::GlassResume
        | DevAgentsScene::PanelChrome
        | DevAgentsScene::PanelUsage
        | DevAgentsScene::PanelAnswers
        | DevAgentsScene::PanelProfile
        | DevAgentsScene::PanelTabMenu
        | DevAgentsScene::PanelAppearance
        | DevAgentsScene::PanelShaders
        | DevAgentsScene::PanelPalette
        | DevAgentsScene::PanelPaletteProfiles
        | DevAgentsScene::PanelCatalogEditor
        | DevAgentsScene::PanelTaskPicker
        | DevAgentsScene::PanelScratch
        | DevAgentsScene::PanelTabGlow => Some(true),
        DevAgentsScene::GlassPlain | DevAgentsScene::GlassLong => Some(false),
        DevAgentsScene::Triage
        | DevAgentsScene::Calm
        | DevAgentsScene::Compact
        | DevAgentsScene::Review
        | DevAgentsScene::ClosedSearch
        | DevAgentsScene::Stale
        | DevAgentsScene::Resume
        | DevAgentsScene::Busy
        | DevAgentsScene::Empty
        | DevAgentsScene::Reopen
        | DevAgentsScene::Restart
        | DevAgentsScene::RestartLimit
        | DevAgentsScene::Arrival
        | DevAgentsScene::SessionWindow
        | DevAgentsScene::BranchesPanel
        | DevAgentsScene::BranchesPanelConfirm
        | DevAgentsScene::BranchesWindow
        | DevAgentsScene::InboxStrip
        | DevAgentsScene::InboxStripFailed
        | DevAgentsScene::InboxPermission
        | DevAgentsScene::InboxQuestion
        | DevAgentsScene::InboxTyped
        | DevAgentsScene::InboxFailed => None,
    }
}

fn open_window(application: &libadwaita::Application, picture: &Picture, exit: &SceneExit) {
    if let Some(display) = gtk4::gdk::Display::default() {
        let colors = ChromeColors::from_config(&GhosttyConfig::default());
        style::load(&display, colors);
        dev_glass_light::load(&display, picture.light);
        glass_look::load_tint(&display, glass_look::GlassLook::SMOKED);
    }
    let (content, show_step) = picture.failing_draws.map_or_else(
        || bare_panel(picture),
        |failing| {
            let sidebar: Rc<dyn SlotPanel> = sidebar_through_failures(&picture.view, failing, exit);
            let show_step: ShowStep = Rc::new(|_| {});
            (sidebar, show_step)
        },
    );
    let widget = content.widget();
    widget.set_size_request(picture.width_px, WINDOW_HEIGHT_PX);
    // The sidebar keeps its width on the Resume scene's wider stage.
    widget.set_halign(gtk4::Align::Start);
    // The glass sidebar lies over the terminal's flat background, as without a custom shader.
    let backdrop = gtk4::Box::builder().css_classes(["empty-page"]).build();
    backdrop.append(&widget);
    let stage = gtk4::Overlay::builder().child(&backdrop).build();
    let modal = picture.view.resume.as_ref().map(|prompt| {
        let handler: AgentsPanelHandler = Rc::new(|_| {});
        let modal = ResumeModal::new(&handler);
        stage.add_overlay(modal.widget());
        modal.show(Some(prompt));
        modal
    });
    let width = if modal.is_some() {
        RESUME_STAGE_WIDTH_PX
    } else {
        picture.width_px
    };
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(width)
        .default_height(WINDOW_HEIGHT_PX)
        .child(&stage)
        .build();
    window.present();
    let captured = window.clone();
    let output = picture.output.clone();
    let steps = picture.steps.clone();
    let exit = exit.clone();
    motion::after_frames(window.upcast_ref(), Duration::ZERO, move || {
        play_steps(show_step, steps, move || {
            glib::spawn_future_local(async move {
                // Keeps the sidebar and the confirmation alive until the picture is taken.
                let _kept = (content, modal);
                glib::timeout_future(SETTLE_DURATION).await;
                exit.report(dev_scene::write_picture(&captured, &output).await);
                captured.close();
            });
        });
    });
}

/// A panel without the restarting sidebar around it, so a panic in a later step is not caught.
fn bare_panel(picture: &Picture) -> (Rc<dyn SlotPanel>, ShowStep) {
    // The scenes open no menus, so the panel's layer stays outside the window.
    let panel = AgentsPanel::new(&OverlayLayer::new(), Rc::new(|_| {}));
    panel.show(&picture.view);
    let shown = Rc::clone(&panel);
    (panel, Rc::new(move |view| shown.show(view)))
}

/// Draws `view` twice through a sidebar whose draw panics as `failing` says, failing the scene
/// unless the sidebar called it as often as restarting should.
fn sidebar_through_failures(
    view: &AgentsPanelView,
    failing: FailingDraws,
    exit: &SceneExit,
) -> Rc<AgentsSidebar> {
    let sidebar = AgentsSidebar::new(&OverlayLayer::new(), Rc::new(|_| {}));
    let calls = Cell::new(0_u32);
    let draw = |panel: &Rc<AgentsPanel>, view: &AgentsPanelView| {
        calls.set(calls.get() + 1);
        if calls.get() <= failing.panics {
            // Unwinds without the panic hook's report, which would read as a real failure.
            resume_unwind(Box::new("an invented sidebar failure"));
        }
        panel.show(view);
    };
    sidebar.draw(view, draw);
    sidebar.draw(view, draw);
    if calls.get() != failing.calls_expected {
        exit.fail(format_args!(
            "the sidebar called its draw {} times, not {}",
            calls.get(),
            failing.calls_expected
        ));
    }
    sidebar
}

/// Shows each of `steps` once the last one's timers have fired, then runs `finished`. A panic here
/// cannot unwind through glib's timer, so it ends the process and fails the recipe.
fn play_steps(
    show: ShowStep,
    mut steps: VecDeque<AgentsPanelView>,
    finished: impl FnOnce() + 'static,
) {
    let Some(view) = steps.pop_front() else {
        finished();
        return;
    };
    glib::timeout_add_local_once(SPENT_TIMERS_DURATION, move || {
        show(&view);
        play_steps(show, steps, finished);
    });
}

/// From the calm scene, the needs-you zone fills, empties, and fills again, then the first working
/// row's pin comes off and back on, and that row leaves.
fn reopen_steps() -> anyhow::Result<VecDeque<AgentsPanelView>> {
    let triage = scene_view(DevAgentsScene::Triage)?;
    let mut unpinned = triage.clone();
    if let Some(row) = unpinned.working.first_mut() {
        row.pinned = false;
    }
    let mut without_row = triage.clone();
    if !without_row.working.is_empty() {
        without_row.working.remove(0);
    }
    Ok(VecDeque::from([
        triage.clone(),
        scene_view(DevAgentsScene::Calm)?,
        triage.clone(),
        unpinned,
        triage,
        without_row,
    ]))
}

fn row(
    project: Project,
    session: &str,
    zone: AgentZone,
    state: AgentState,
) -> anyhow::Result<AgentRowView> {
    let (icon, (red, green, blue)) = project;
    Ok(AgentRowView {
        key: AgentKey {
            host: None,
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(session.to_owned())?,
            },
        },
        session: HostSession::local(SessionName::try_new(session.to_owned())?),
        zone,
        state,
        revision: AgentActivityRevision::new(1),
        elapsed: String::new(),
        context_percent: None,
        activity: String::new(),
        task: None,
        harness: AgentHarness::ClaudeCode,
        title: String::new(),
        pinned: false,
        reviewing: false,
        ask: None,
        resumable: false,
        working_directory: None,
        freshness: AgentRowFreshness::Current,
        notice: None,
        subagents: None,
        project: ProjectAppearance::with_inherited_color(
            ProjectIcon::try_new(icon.to_owned())?,
            ProjectColor::from_rgb(red, green, blue),
        ),
        questions: Vec::new(),
    })
}

fn working(
    project: Project,
    session: &str,
    elapsed: &str,
    title: &str,
) -> anyhow::Result<AgentRowView> {
    Ok(AgentRowView {
        elapsed: elapsed.to_owned(),
        title: title.to_owned(),
        activity: "Thinking".to_owned(),
        ..row(project, session, AgentZone::Working, AgentState::Working)?
    })
}

/// A thread to review whose last turn finished.
fn done(
    project: Project,
    session: &str,
    elapsed: &str,
    title: &str,
) -> anyhow::Result<AgentRowView> {
    Ok(AgentRowView {
        elapsed: elapsed.to_owned(),
        title: title.to_owned(),
        activity: "Finished its turn".to_owned(),
        ..row(
            project,
            session,
            AgentZone::ToReview,
            AgentState::Done(Some(AgentTurnEnding::Answered)),
        )?
    })
}

/// A thread to review that ended for `reason`, offering Resume when `resumable`.
fn ended(
    project: Project,
    session: &str,
    elapsed: &str,
    title: &str,
    (reason, activity): (AgentThreadEndReason, &str),
    resumable: bool,
) -> anyhow::Result<AgentRowView> {
    Ok(AgentRowView {
        elapsed: elapsed.to_owned(),
        title: title.to_owned(),
        activity: activity.to_owned(),
        resumable,
        ..row(
            project,
            session,
            AgentZone::ToReview,
            AgentState::Ended(reason),
        )?
    })
}

/// A thread the owner closed `elapsed` ago.
fn closed(
    project: Project,
    session: &str,
    elapsed: &str,
    title: &str,
) -> anyhow::Result<AgentRowView> {
    Ok(AgentRowView {
        elapsed: elapsed.to_owned(),
        title: title.to_owned(),
        activity: "Finished its turn".to_owned(),
        ..row(
            project,
            session,
            AgentZone::Closed,
            AgentState::Done(Some(AgentTurnEnding::Answered)),
        )?
    })
}

fn remote(host: &str, mut row: AgentRowView) -> anyhow::Result<AgentRowView> {
    let host = RemoteHost::try_new(host.to_owned())?;
    row.session = HostSession::remote(host.clone(), row.session.name().clone());
    row.key.host = Some(host);
    Ok(row)
}

fn ask(detail: &str, detail_is_command: bool, answers: Vec<AgentAnswerChoice>) -> AgentAskView {
    AgentAskView {
        detail: detail.to_owned(),
        detail_is_command,
        answers,
        answer_typed: false,
        notice: None,
        answering: false,
    }
}

fn choice(label: &str, answer: AgentAnswer, suggested: bool) -> AgentAnswerChoice {
    AgentAnswerChoice {
        label: label.to_owned(),
        answer,
        suggested,
    }
}

/// An invented app's mark: a sieve's rim over its mesh.
const ROUNDS_MARK_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="#e8b04a" stroke-width="2" stroke-linecap="round"><ellipse cx="12" cy="9" rx="9" ry="4"/><path d="M3 9c0 6 4 10 9 10s9-4 9-10"/><path d="M8 13h8M9 16h6"/></svg>"##;

/// The scenes' clock reads zero now, as their usage windows' resets do.
const MINUTE_MICROS: i64 = 60_000_000;

/// An invented app's item that has waited seven minutes for picks, between the permission and
/// the question in the needs-you order.
fn waiting_item(
    project: Project,
    id: &str,
    title: &str,
    detail: &str,
) -> anyhow::Result<AppItemRowView> {
    let (icon, (red, green, blue)) = project;
    Ok(AppItemRowView {
        key: AppItemKey {
            app: AppId::try_new("rounds".to_owned())?,
            item: AppItemId::try_new(id.to_owned())?,
        },
        title: title.to_owned(),
        detail: detail.to_owned(),
        since: Some(AgentTime::from_unix_micros(-7 * MINUTE_MICROS)),
        elapsed: "7m".to_owned(),
        link: AppLink::try_new(format!("rounds/{id}/"))?,
        app_name: "Rounds".to_owned(),
        icon: Some(AppIcon::try_new(
            AppIconFormat::Svg,
            ROUNDS_MARK_SVG.as_bytes().to_vec(),
        )?),
        project: None,
        notice: None,
        appearance: ProjectAppearance::with_inherited_color(
            ProjectIcon::try_new(icon.to_owned())?,
            ProjectColor::from_rgb(red, green, blue),
        ),
    })
}

fn needing_owner() -> anyhow::Result<Vec<NeedsYouRow>> {
    let mut rows = needing_owner_agents()?
        .into_iter()
        .map(NeedsYouRow::Agent)
        .collect::<Vec<_>>();
    rows.insert(
        1,
        NeedsYouRow::Item(waiting_item(
            QUILL,
            "dawn-chorus/2",
            "Dawn chorus, round 2",
            "dawn-chorus/2 · 1 of 3 picked",
        )?),
    );
    Ok(rows)
}

/// [`needing_owner`] after a click on the item found its app without a window to show it in.
fn needing_owner_after_failed_reveal() -> anyhow::Result<Vec<NeedsYouRow>> {
    let mut rows = needing_owner()?;
    for row in &mut rows {
        if let NeedsYouRow::Item(item) = row {
            item.notice = Some(AppRevealFailure::WindowUnavailable.message(&item.app_name));
        }
    }
    Ok(rows)
}

fn needing_owner_agents() -> anyhow::Result<Vec<AgentRowView>> {
    Ok(vec![
        AgentRowView {
            elapsed: "9m".to_owned(),
            title: "Move session pins into the store".to_owned(),
            ask: Some(ask(
                "cargo nextest run -p orbit-store",
                true,
                vec![
                    choice("Allow once", AgentAnswer::AllowOnce, true),
                    choice("Deny", AgentAnswer::Deny, false),
                ],
            )),
            context_percent: Some(36),
            task: Some(AgentLinkedTask {
                id: AgentTaskId::try_new("ORB-0212".to_owned())?,
                title: None,
            }),
            ..row(ORBIT, "orbit", AgentZone::NeedsYou, AgentState::Waiting)?
        },
        AgentRowView {
            elapsed: "5m".to_owned(),
            title: "Rework the sync worker's retries".to_owned(),
            ask: Some(ask(
                "Which retry policy should the sync worker use?",
                false,
                vec![
                    choice("Exponential backoff", AgentAnswer::Option(0), false),
                    choice("A fixed interval", AgentAnswer::Option(1), false),
                ],
            )),
            ..row(HARBOR, "harbor", AgentZone::NeedsYou, AgentState::Waiting)?
        },
        AgentRowView {
            elapsed: "4m".to_owned(),
            title: "Backfill the ledger tables".to_owned(),
            ask: Some(AgentAskView {
                answer_typed: true,
                ..ask(
                    "Which tables should the backfill cover first?",
                    false,
                    Vec::new(),
                )
            }),
            context_percent: Some(47),
            ..row(EMBER, "ember-2", AgentZone::NeedsYou, AgentState::Waiting)?
        },
        AgentRowView {
            elapsed: "3m".to_owned(),
            title: "Regenerate the API client".to_owned(),
            ask: Some(ask(
                "The API is overloaded, so the turn ended early.",
                false,
                vec![choice("Retry turn", AgentAnswer::Retry, true)],
            )),
            context_percent: Some(58),
            ..row(FERN, "fern", AgentZone::NeedsYou, AgentState::Errored)?
        },
    ])
}

fn calm_working() -> anyhow::Result<Vec<AgentRowView>> {
    Ok(vec![
        AgentRowView {
            pinned: true,
            context_percent: Some(42),
            activity: "Bash: cargo nextest run -p billing".to_owned(),
            subagents: Some(AgentRowSubagents {
                count: NonZeroU32::MIN,
                summary: "1 agent running · Explore".to_owned(),
            }),
            task: Some(AgentLinkedTask {
                id: AgentTaskId::try_new("ATL-0096".to_owned())?,
                title: None,
            }),
            ..working(ATLAS, "atlas", "12m", "Split the billing queue by tenant")?
        },
        AgentRowView {
            context_percent: Some(72),
            activity: "7 agents running · general-purpose, Explore".to_owned(),
            subagents: Some(AgentRowSubagents {
                count: NonZeroU32::new(7).context("seven runs")?,
                summary: "7 agents running · general-purpose, Explore".to_owned(),
            }),
            task: Some(AgentLinkedTask {
                id: AgentTaskId::try_new("QUI-0031".to_owned())?,
                title: None,
            }),
            ..working(QUILL, "quill", "18m", "Port the theme picker to signals")?
        },
        remote(
            "laptop",
            AgentRowView {
                harness: AgentHarness::Codex,
                context_percent: Some(93),
                activity: "Read: src/upload/resume.rs".to_owned(),
                ..working(TIDE, "tide", "<1m", "Fix the flaky upload resume test")?
            },
        )?,
    ])
}

/// Working agents whose title and tool call run far past any window's width.
fn long_working() -> anyhow::Result<Vec<AgentRowView>> {
    Ok(vec![
        AgentRowView {
            context_percent: Some(64),
            activity: "Bash: flock -w 1800 /tmp/bench.lock env CRITERION_HOME=/tmp/bench/scratch \
                       '/tmp/bench/target/release/deps/refill-bench' --bench 'decide' --noplot \
                       --warm-up-time 5 --measurement-time 30 --sample-size 200 2>&1 | tee \
                       /tmp/bench/refill-decide.log"
                .to_owned(),
            task: Some(AgentLinkedTask {
                id: AgentTaskId::try_new("ATL-0184".to_owned())?,
                title: None,
            }),
            ..working(
                ATLAS,
                "atlas-benchmarks-refill-decide-under-contention",
                "29m",
                "Benchmark the refill scheduler's decide step under contention from every \
                 tenant's queue at once, then compare it with last week's numbers and write it up",
            )?
        },
        AgentRowView {
            activity: "Read: /home/someone/projects/quill/crates/theme-picker/src/signals/\
                       migration/from_callbacks/tests/fixtures/every_theme_with_overrides.rs"
                .to_owned(),
            ..working(QUILL, "quill", "4m", "Port the theme picker to signals")?
        },
    ])
}

fn calm_review() -> anyhow::Result<Vec<AgentRowView>> {
    Ok(vec![
        AgentRowView {
            context_percent: Some(31),
            task: Some(AgentLinkedTask {
                id: AgentTaskId::try_new("EMB-0140".to_owned())?,
                title: None,
            }),
            questions: vec![
                AgentRowQuestion {
                    kind: AgentRowQuestionKind::Open,
                    text: "Should the notes list the deprecated flags, or leave them to the \
                           migration guide?"
                        .to_owned(),
                    options: Vec::new(),
                },
                AgentRowQuestion {
                    kind: AgentRowQuestionKind::Choice,
                    text: "Which tone should the summary take?".to_owned(),
                    options: vec!["Plain".to_owned(), "Upbeat".to_owned()],
                },
                AgentRowQuestion {
                    kind: AgentRowQuestionKind::Confirmation,
                    text: "Should I open the release PR now?".to_owned(),
                    options: Vec::new(),
                },
            ],
            ..done(EMBER, "ember", "6m ago", "Draft the 2.4 release notes")?
        },
        ended(
            ORBIT,
            "orbit-2",
            "ended 1h 05m ago",
            "Profile the sync worker's memory",
            (AgentThreadEndReason::ProcessGone, "Process gone"),
            true,
        )?,
        AgentRowView {
            state: AgentState::Done(Some(AgentTurnEnding::Aborted)),
            activity: "Stopped".to_owned(),
            ..done(
                BASALT,
                "basalt",
                "stopped 14m ago",
                "Audit the config loader",
            )?
        },
    ])
}

fn closed_rows() -> anyhow::Result<Vec<AgentRowView>> {
    Ok(vec![
        closed(
            HARBOR,
            "harbor-2",
            "2h ago",
            "Rework the sync worker's retries",
        )?,
        closed(FERN, "fern-3", "5h ago", "Regenerate the API client")?,
        closed(
            ATLAS,
            "atlas-4",
            "1d 3h ago",
            "Backfill tenant ids on old invoices",
        )?,
    ])
}

/// Threads to review that ended in every way, the first offering Resume, and a failed one.
fn ended_review() -> anyhow::Result<Vec<AgentRowView>> {
    Ok(vec![
        ended(
            ORBIT,
            "orbit-2",
            "ended 1h 05m ago",
            "Profile the sync worker's memory",
            (AgentThreadEndReason::ProcessGone, "Process gone"),
            true,
        )?,
        AgentRowView {
            context_percent: Some(67),
            task: Some(AgentLinkedTask {
                id: AgentTaskId::try_new("HAR-0077".to_owned())?,
                title: None,
            }),
            ..ended(
                HARBOR,
                "harbor-3",
                "ended 3h ago",
                "Move the queue metrics to the dashboard",
                (AgentThreadEndReason::PaneClosed, "Pane closed"),
                true,
            )?
        },
        ended(
            BASALT,
            "basalt",
            "ended 20m ago",
            "Audit the config loader",
            (AgentThreadEndReason::ShellReturned, "Shell returned"),
            true,
        )?,
        AgentRowView {
            state: AgentState::Errored,
            activity: "Failed: API Error: 529 (overloaded)".to_owned(),
            ..done(FERN, "fern-2", "9m ago", "Regenerate the API client")?
        },
    ])
}

/// What a host that is not connected last replicated: a thread that ran and one to review.
fn stale_rows() -> anyhow::Result<(Vec<AgentRowView>, Vec<AgentRowView>)> {
    let working = remote(
        "gus",
        AgentRowView {
            freshness: AgentRowFreshness::Stale,
            activity: "Working".to_owned(),
            context_percent: Some(48),
            ..working(TIDE, "tide", "2h 10m", "Fix the flaky upload resume test")?
        },
    )?;
    let review = remote(
        "gus",
        AgentRowView {
            freshness: AgentRowFreshness::Stale,
            ..ended(
                QUILL,
                "quill-2",
                "ended 3h ago",
                "Port the date picker to signals",
                (AgentThreadEndReason::SessionEnd, "Session ended"),
                false,
            )?
        },
    )?;
    Ok((vec![working], vec![review]))
}

/// The confirmation a Resume of the ended orbit thread asks for.
fn resume_prompt() -> AgentResumePromptView {
    AgentResumePromptView {
        title: "Profile the sync worker's memory".to_owned(),
        host: "this machine (tower)".to_owned(),
        directory: "/home/dev/projects/orbit".to_owned(),
        command: "CLAUDE_CONFIG_DIR=/home/dev/.claude-work claude --resume \
                  7f3a9c2e-51d4-4b8e-9a0f-3c6d2e8b1a47"
            .to_owned(),
        stage: AgentResumeStage::Ready { error: None },
    }
}

/// Three accounts whose fuller windows differ, drawn as `sidebar_windows` chooses.
fn usage(sidebar_windows: SidebarUsageWindows) -> anyhow::Result<UsageView> {
    const HOUR_MICROS: i64 = 3_600_000_000;
    let window = |percent: f32, resets_in_hours: i64| -> anyhow::Result<UsageWindow> {
        Ok(UsageWindow {
            used: Some(UsagePercent::try_new(percent)?),
            resets_at: Some(AgentTime::from_unix_micros(resets_in_hours * HOUR_MICROS)),
        })
    };
    let account = |harness, name: &str, five_hour, seven_day| -> anyhow::Result<_> {
        Ok(ClaudeAccountUsage {
            account: ClaudeAccount {
                name: ClaudeAccountName::try_new(name.to_owned())?,
                home: ClaudeHome::try_new(format!("/home/dev/.{name}"))?,
                harness,
            },
            usage: ClaudeUsage::Sampled {
                windows: UsageWindows {
                    five_hour: Some(five_hour),
                    seven_day: Some(seven_day),
                },
                sampled_at: AgentTime::from_unix_micros(0),
            },
        })
    };
    let snapshot = ClaudeUsageSnapshot {
        accounts: vec![
            account(
                AgentHarness::ClaudeCode,
                "work",
                window(64.0, 2)?,
                window(38.0, 80)?,
            )?,
            account(
                AgentHarness::ClaudeCode,
                "studio",
                window(15.0, 3)?,
                window(3.0, 120)?,
            )?,
            account(
                AgentHarness::Codex,
                "codex",
                window(100.0, 1)?,
                window(91.0, 30)?,
            )?,
        ],
    };
    let choices = UsageDisplayChoices {
        sidebar_windows,
        ..UsageDisplayChoices::default()
    };
    Ok(UsageView::new(
        &snapshot,
        AgentTime::from_unix_micros(0),
        &choices,
    ))
}

/// The busy and empty scenes show the week with the 5-hour share beside it; the others, each
/// account's fuller window.
const fn usage_windows(scene: DevAgentsScene) -> SidebarUsageWindows {
    match scene {
        DevAgentsScene::Busy | DevAgentsScene::Empty => SidebarUsageWindows::WeekWithFiveHour,
        DevAgentsScene::Triage
        | DevAgentsScene::Calm
        | DevAgentsScene::Compact
        | DevAgentsScene::Review
        | DevAgentsScene::ClosedSearch
        | DevAgentsScene::Stale
        | DevAgentsScene::Resume
        | DevAgentsScene::Reopen
        | DevAgentsScene::Arrival
        | DevAgentsScene::Restart
        | DevAgentsScene::RestartLimit
        | DevAgentsScene::GlassTriage
        | DevAgentsScene::GlassCalm
        | DevAgentsScene::GlassCompact
        | DevAgentsScene::GlassResume
        | DevAgentsScene::GlassPlain
        | DevAgentsScene::GlassLong
        | DevAgentsScene::PanelChrome
        | DevAgentsScene::PanelUsage
        | DevAgentsScene::PanelAnswers
        | DevAgentsScene::PanelProfile
        | DevAgentsScene::PanelTabMenu
        | DevAgentsScene::PanelAppearance
        | DevAgentsScene::PanelShaders
        | DevAgentsScene::PanelPalette
        | DevAgentsScene::PanelPaletteProfiles
        | DevAgentsScene::PanelCatalogEditor
        | DevAgentsScene::PanelTaskPicker
        | DevAgentsScene::PanelScratch
        | DevAgentsScene::PanelTabGlow
        | DevAgentsScene::SessionWindow
        | DevAgentsScene::BranchesPanel
        | DevAgentsScene::BranchesPanelConfirm
        | DevAgentsScene::BranchesWindow
        | DevAgentsScene::InboxStrip
        | DevAgentsScene::InboxStripFailed
        | DevAgentsScene::InboxPermission
        | DevAgentsScene::InboxQuestion
        | DevAgentsScene::InboxTyped
        | DevAgentsScene::InboxFailed => SidebarUsageWindows::Fuller,
    }
}

fn scene_view(scene: DevAgentsScene) -> anyhow::Result<AgentsPanelView> {
    let usage = usage(usage_windows(scene))?;
    let triage = AgentsPanelView {
        usage,
        needing_owner: needing_owner()?,
        to_review: calm_review()?,
        working: calm_working()?,
        closed: closed_rows()?,
        ..AgentsPanelView::default()
    };
    let calm = AgentsPanelView {
        needing_owner: Vec::new(),
        ..triage.clone()
    };
    Ok(match scene {
        DevAgentsScene::Triage
        | DevAgentsScene::Restart
        | DevAgentsScene::RestartLimit
        | DevAgentsScene::GlassTriage
        | DevAgentsScene::PanelChrome
        | DevAgentsScene::PanelUsage
        | DevAgentsScene::PanelAnswers
        | DevAgentsScene::PanelProfile
        | DevAgentsScene::PanelTabMenu
        | DevAgentsScene::PanelAppearance
        | DevAgentsScene::PanelShaders
        | DevAgentsScene::PanelPalette
        | DevAgentsScene::PanelPaletteProfiles
        | DevAgentsScene::PanelCatalogEditor
        | DevAgentsScene::PanelTaskPicker
        | DevAgentsScene::PanelScratch
        | DevAgentsScene::PanelTabGlow
        | DevAgentsScene::SessionWindow
        | DevAgentsScene::BranchesPanel
        | DevAgentsScene::BranchesPanelConfirm
        | DevAgentsScene::BranchesWindow
        | DevAgentsScene::InboxStrip
        | DevAgentsScene::InboxStripFailed
        | DevAgentsScene::InboxPermission
        | DevAgentsScene::InboxQuestion
        | DevAgentsScene::InboxTyped
        | DevAgentsScene::InboxFailed => triage,
        DevAgentsScene::Calm
        | DevAgentsScene::Reopen
        | DevAgentsScene::Arrival
        | DevAgentsScene::GlassCalm
        | DevAgentsScene::GlassPlain => calm,
        DevAgentsScene::Compact | DevAgentsScene::GlassCompact => AgentsPanelView {
            agent_rows: SidebarAgentRows::Compact,
            ..triage
        },
        DevAgentsScene::Review => AgentsPanelView {
            needing_owner: Vec::new(),
            to_review: ended_review()?,
            working: calm_working()?.into_iter().take(1).collect(),
            closed_open: true,
            ..triage
        },
        DevAgentsScene::ClosedSearch => closed_search_scene(triage)?,
        DevAgentsScene::Stale => stale_scene(triage)?,
        DevAgentsScene::GlassLong => AgentsPanelView {
            working: long_working()?,
            ..calm
        },
        DevAgentsScene::Resume | DevAgentsScene::GlassResume => AgentsPanelView {
            resume: Some(resume_prompt()),
            ..calm
        },
        DevAgentsScene::Busy => AgentsPanelView {
            needing_owner: needing_owner_after_failed_reveal()?,
            working: (0..9)
                .map(|index| {
                    working(
                        ATLAS,
                        &format!("atlas-{index}"),
                        &format!("{}m", 40 - index * 4),
                        "Backfill tenant ids on the oldest invoices",
                    )
                })
                .collect::<anyhow::Result<_>>()?,
            ..triage
        },
        DevAgentsScene::Empty => {
            let mut usage = triage.usage;
            usage.accounts.dedup_by_key(|account| account.harness);
            AgentsPanelView {
                usage,
                ..AgentsPanelView::default()
            }
        }
    })
}

/// Threads of a host that does not answer, whose rows are stale.
fn stale_scene(triage: AgentsPanelView) -> anyhow::Result<AgentsPanelView> {
    let (stale_working, stale_review) = stale_rows()?;
    Ok(AgentsPanelView {
        needing_owner: Vec::new(),
        to_review: stale_review,
        working: calm_working()?
            .into_iter()
            .take(1)
            .chain(stale_working)
            .collect(),
        unreachable: vec![(
            RemoteHost::try_new("gus".to_owned())?,
            "Reconnecting…".to_owned(),
        )],
        ..triage
    })
}

/// The Closed list open on a search that found two older threads, one on another host, and has
/// more to read.
fn closed_search_scene(triage: AgentsPanelView) -> anyhow::Result<AgentsPanelView> {
    Ok(AgentsPanelView {
        needing_owner: Vec::new(),
        to_review: Vec::new(),
        working: calm_working()?.into_iter().take(1).collect(),
        closed: vec![
            closed(
                HARBOR,
                "harbor-1",
                "12d 4h ago",
                "Rework the sync worker's retries for flaky hosts",
            )?,
            remote(
                "gus",
                closed(HARBOR, "harbor-5", "31d 2h ago", "Sync worker backoff caps")?,
            )?,
        ],
        closed_open: true,
        closed_search: Some(ClosedSearchView {
            query: "sync worker".to_owned(),
            status: ClosedSearchStatus::Found {
                none: false,
                more: ClosedSearchMore::Available,
            },
        }),
        ..triage
    })
}
