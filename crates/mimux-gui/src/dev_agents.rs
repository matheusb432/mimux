//! `mimux-gui dev-agents`: draws the Agents sidebar with invented agents, without a server, and
//! writes it to a PNG file, so its look can be checked without real agents waiting on anyone.
//! `just gui agents-preview` runs it on a private display.

use std::{
    cell::Cell,
    collections::VecDeque,
    panic::resume_unwind,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    time::Duration,
};

use anyhow::Context as _;
use gtk4::{gio, glib, graphene, prelude::*};
use mimux_gui::window_shell::agents::{
    AgentAnswerChoice, AgentAskView, AgentRowView, AgentState, AgentTaskLink, AgentsPanelView,
    app_items::{AppItemKey, AppItemRowView, AppRevealFailure, NeedsYouRow},
    usage::UsageView,
};
use mimux_models::{
    HostSession, ProjectAppearance, ProjectColor, ProjectIcon, RemoteHost, SessionName,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentConversationId, AgentHarness, AgentKey,
        AgentTaskId, AgentThreadKey, AgentTime, AgentTurnEnding, ClaudeHome,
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
use mimux_wire::usage_display::{SidebarUsageWindows, UsageDisplayChoices};

use crate::{
    agents_panel::AgentsPanel,
    agents_sidebar::{AgentsSidebar, RESTARTS_MAX},
    invocation::{DevAgentsArguments, DevAgentsScene},
    motion,
    side_panel_view::SlotPanel,
    style::{self, TerminalBackground},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevAgents";
const WINDOW_HEIGHT_PX: i32 = 780;
/// Long enough for a window on a private display to lay out and draw.
const SETTLE_DURATION: Duration = Duration::from_millis(900);
/// Longer than the shelf's brightening and a row's fade, so their timers have fired by the next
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
    /// The row whose details show unfolded.
    unfolded: Option<AgentKey>,
    /// The views to show in turn once the window is up.
    steps: VecDeque<AgentsPanelView>,
    /// Draws through a restarting sidebar instead of a bare panel.
    failing_draws: Option<FailingDraws>,
    width_px: i32,
    output: PathBuf,
}

/// How a sidebar's draws fail, and how many calls to the draw that should take over two draws.
#[derive(Clone, Copy)]
struct FailingDraws {
    panics: u32,
    calls_expected: u32,
}

pub(crate) fn run(arguments: &DevAgentsArguments) -> anyhow::Result<ExitCode> {
    let view = scene_view(arguments.scene).context("inventing the sidebar's agents")?;
    let unfolded = matches!(arguments.scene, DevAgentsScene::Triage)
        .then(|| view.working.first().map(|row| row.key.clone()))
        .flatten();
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
        unfolded,
        steps,
        failing_draws,
        width_px: arguments.width,
        output: arguments.output.clone(),
    };
    glib::set_prgname(Some(APPLICATION_ID));
    let application = libadwaita::Application::builder()
        .application_id(APPLICATION_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    application
        .register(gio::Cancellable::NONE)
        .context("registering the window's application")?;
    libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
    let exit = Rc::new(Cell::new(ExitCode::SUCCESS));
    let result = Rc::clone(&exit);
    application.connect_activate(move |application| {
        open_window(application, &picture, Rc::clone(&result));
    });
    application.run_with_args::<&str>(&[]);
    Ok(exit.get())
}

fn open_window(application: &libadwaita::Application, picture: &Picture, exit: Rc<Cell<ExitCode>>) {
    if let Some(display) = gtk4::gdk::Display::default() {
        let background = TerminalBackground::from_config(&GhosttyConfig::default());
        style::load(&display, background);
    }
    let (content, show_step) = picture.failing_draws.map_or_else(
        || bare_panel(picture),
        |failing| {
            let sidebar: Rc<dyn SlotPanel> =
                sidebar_through_failures(&picture.view, failing, &exit);
            let show_step: ShowStep = Rc::new(|_| {});
            (sidebar, show_step)
        },
    );
    let widget = content.widget();
    widget.set_size_request(picture.width_px, WINDOW_HEIGHT_PX);
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(picture.width_px)
        .default_height(WINDOW_HEIGHT_PX)
        .child(&widget)
        .build();
    window.present();
    let captured = window.clone();
    let output = picture.output.clone();
    let steps = picture.steps.clone();
    motion::after_frames(window.upcast_ref(), 0, move || {
        play_steps(show_step, steps, move || {
            glib::timeout_add_local_once(SETTLE_DURATION, move || {
                // Keeps the sidebar alive until the picture is taken.
                let _content = content;
                finish(&captured, &output, &exit);
            });
        });
    });
}

/// A panel without the restarting sidebar around it, so a panic in a later step is not caught.
fn bare_panel(picture: &Picture) -> (Rc<dyn SlotPanel>, ShowStep) {
    let panel = AgentsPanel::new(Rc::new(|_| {}));
    panel.show(&picture.view);
    if let Some(key) = &picture.unfolded {
        panel.unfold_details(key);
    }
    let shown = Rc::clone(&panel);
    (panel, Rc::new(move |view| shown.show(view)))
}

/// Writes the picture, failing the exit code if it can't, and closes `window`.
fn finish(window: &gtk4::ApplicationWindow, output: &Path, exit: &Cell<ExitCode>) {
    if let Err(error) = write_picture(window, output) {
        eprintln!("{error:#}");
        exit.set(ExitCode::FAILURE);
    }
    window.close();
}

/// Draws `view` twice through a sidebar whose draw panics as `failing` says, failing the exit code
/// unless the sidebar called it as often as restarting should.
fn sidebar_through_failures(
    view: &AgentsPanelView,
    failing: FailingDraws,
    exit: &Cell<ExitCode>,
) -> Rc<AgentsSidebar> {
    let sidebar = AgentsSidebar::new(Rc::new(|_| {}));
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
        eprintln!(
            "the sidebar called its draw {} times, not {}",
            calls.get(),
            failing.calls_expected
        );
        exit.set(ExitCode::FAILURE);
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

/// From the calm scene, the shelf opens, closes, and reopens, then the first working row's pin
/// comes off and back on, and that row leaves.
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

/// Renders `window` at its display scale into a PNG file at `output`.
fn write_picture(window: &gtk4::ApplicationWindow, output: &Path) -> anyhow::Result<()> {
    let paintable = gtk4::WidgetPaintable::new(Some(window));
    let (width, height) = (f64::from(window.width()), f64::from(window.height()));
    let snapshot = gtk4::Snapshot::new();
    // Whole pixels at the display's whole scale.
    #[allow(clippy::cast_precision_loss)]
    let scale = window.scale_factor() as f32;
    snapshot.scale(scale, scale);
    paintable.snapshot(&snapshot, width, height);
    let node = snapshot.to_node().context("the window drew nothing")?;
    let renderer = window.renderer().context("the window has no renderer")?;
    // Whole pixels at the display's whole scale.
    #[allow(clippy::cast_possible_truncation)]
    let viewport = graphene::Rect::new(
        0.0,
        0.0,
        (width * f64::from(scale)) as f32,
        (height * f64::from(scale)) as f32,
    );
    renderer
        .render_texture(&node, Some(&viewport))
        .save_to_png(output)
        .with_context(|| format!("writing {}", output.display()))
}

fn row(project: Project, session: &str, state: AgentState) -> anyhow::Result<AgentRowView> {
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
        state,
        revision: AgentActivityRevision::new(1),
        elapsed: String::new(),
        context_percent: None,
        activity: String::new(),
        task: None,
        harness: AgentHarness::ClaudeCode,
        shows_maker: false,
        title: String::new(),
        pinned: false,
        ask: None,
        project: ProjectAppearance::with_inherited_color(
            ProjectIcon::try_new(icon.to_owned())?,
            ProjectColor::from_rgb(red, green, blue),
        ),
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
        ..row(project, session, AgentState::Working)?
    })
}

fn done(
    project: Project,
    session: &str,
    elapsed: &str,
    title: &str,
) -> anyhow::Result<AgentRowView> {
    Ok(AgentRowView {
        elapsed: elapsed.to_owned(),
        title: title.to_owned(),
        ..row(
            project,
            session,
            AgentState::Done(Some(AgentTurnEnding::Answered)),
        )?
    })
}

fn ask(detail: &str, detail_is_command: bool, answers: Vec<AgentAnswerChoice>) -> AgentAskView {
    AgentAskView {
        detail: detail.to_owned(),
        detail_is_command,
        open_to_answer: answers.is_empty(),
        answers,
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

/// An invented app's item waiting for picks.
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
        since: None,
        elapsed: "4m".to_owned(),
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
            elapsed: "2m".to_owned(),
            title: "Move session pins into the store".to_owned(),
            ask: Some(ask(
                "cargo nextest run -p orbit-store",
                true,
                vec![
                    choice("Allow once", AgentAnswer::AllowOnce, true),
                    choice("Deny", AgentAnswer::Deny, false),
                ],
            )),
            ..row(ORBIT, "orbit", AgentState::Waiting)?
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
            ..row(HARBOR, "harbor", AgentState::Waiting)?
        },
        AgentRowView {
            elapsed: "9m".to_owned(),
            title: "Regenerate the API client".to_owned(),
            ask: Some(ask(
                "The API is overloaded, so the turn ended early.",
                false,
                vec![choice("Retry turn", AgentAnswer::Retry, true)],
            )),
            ..row(FERN, "fern", AgentState::Errored)?
        },
    ])
}

fn calm_working() -> anyhow::Result<Vec<AgentRowView>> {
    let session = HostSession::remote(
        RemoteHost::try_new("laptop".to_owned())?,
        SessionName::try_new("tide".to_owned())?,
    );
    Ok(vec![
        AgentRowView {
            pinned: true,
            context_percent: Some(42),
            activity: "Bash: cargo nextest run -p billing".to_owned(),
            task: Some(AgentTaskLink {
                id: AgentTaskId::try_new("ATL-0096".to_owned())?,
                title: None,
            }),
            ..working(ATLAS, "atlas", "12m", "Split the billing queue by tenant")?
        },
        AgentRowView {
            context_percent: Some(84),
            ..working(QUILL, "quill", "4m", "Port the theme picker to signals")?
        },
        AgentRowView {
            session,
            harness: AgentHarness::Codex,
            shows_maker: true,
            ..working(TIDE, "tide", "<1m", "Fix the flaky upload resume test")?
        },
    ])
}

fn calm_done() -> anyhow::Result<Vec<AgentRowView>> {
    Ok(vec![
        done(EMBER, "ember", "6m ago", "Draft the 2.4 release notes")?,
        AgentRowView {
            state: AgentState::Done(Some(AgentTurnEnding::Aborted)),
            ..done(
                BASALT,
                "basalt",
                "stopped 14m ago",
                "Audit the config loader",
            )?
        },
    ])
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
fn scene_view(scene: DevAgentsScene) -> anyhow::Result<AgentsPanelView> {
    let usage = usage(match scene {
        DevAgentsScene::Busy | DevAgentsScene::Empty => SidebarUsageWindows::WeekWithFiveHour,
        DevAgentsScene::Triage
        | DevAgentsScene::Calm
        | DevAgentsScene::Reopen
        | DevAgentsScene::Restart
        | DevAgentsScene::RestartLimit => SidebarUsageWindows::Fuller,
    })?;
    Ok(match scene {
        DevAgentsScene::Triage | DevAgentsScene::Restart | DevAgentsScene::RestartLimit => {
            AgentsPanelView {
                usage,
                needing_owner: needing_owner()?,
                working: calm_working()?,
                done: calm_done()?,
                ..AgentsPanelView::default()
            }
        }
        DevAgentsScene::Calm | DevAgentsScene::Reopen => AgentsPanelView {
            usage,
            working: calm_working()?,
            done: calm_done()?,
            ..AgentsPanelView::default()
        },
        DevAgentsScene::Busy => AgentsPanelView {
            usage,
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
            done: calm_done()?,
            ..AgentsPanelView::default()
        },
        DevAgentsScene::Empty => AgentsPanelView {
            usage,
            ..AgentsPanelView::default()
        },
    })
}
