//! The host-away scenes: a window whose host `notebook` is asleep or off, as a headless window
//! shell derives it from invented tabs. They draw the tab row with the host's chip in place of
//! its tabs, the palette the chip opens, the card of a tab shown on purpose, the quake's list
//! with the host's one row, and the row once the host answers again.

use std::{path::PathBuf, rc::Rc, time::Duration};

use anyhow::Context as _;
use gtk4::{gdk, glib, prelude::*};
use mimux_application::ghostty::ports::{NativeSessionTab, NativeTabProject, NativeTabUpdate};
use mimux_gui::{
    quake::list::{QuakeContext, QuakeList, QuakeListCommand, QuakeListView},
    window_shell::{
        DesktopStatus, RenderRequest, ShellCommand, WindowShell,
        host_monogram::HostMonograms,
        host_shelf::HostShelf,
        palette::PaletteView,
        row::TabRowEntry,
        tabs::{NativeTabId, SessionTab},
    },
};
use mimux_models::{
    HostSession, RemoteHost, RemoteHostConnection, RemoteHostListing, RemoteHostSessions,
    RemoteHostTime, RemoteHostUnavailableCause,
    ghostty::config::GhosttyConfig,
    terminal_catalog::{TerminalCatalog, TerminalCatalogSession},
};
use tokio::sync::oneshot;

use super::{
    INVENTED_HOST, QUAKE_WIDTH_PX, SETTLE_DURATION, WINDOW_HEIGHT_PX, WINDOW_WIDTH_PX, host_card,
    invented_atlas, invented_terminal, load_invented_terminal_style, name, project,
};
use crate::{
    dev_scene::{self, SceneExit},
    dev_task_picker,
    invocation::DevTabMenuScene,
    motion,
    overlay_layer::{OverlayLayer, PanelSide},
    quake_overlay::QuakeOverlay,
    session_palette::SessionPalette,
    style::{self, ChromeColors},
    tab_actions::TabAction,
    tab_row::{TabGlowLook, TabRow, tab_menu::TabMenuHooks},
};

const AWAY_HOST: &str = "notebook";
/// How long before the scene the host went away.
const AWAY_FOR: Duration = Duration::from_mins(47);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HostAwayScene {
    /// The tab row with the host's chip in place of its tabs.
    Row,
    /// The palette the chip opens, listing the host's tabs.
    Tabs,
    /// A tab of the host chosen there, with its card.
    Card,
    /// The quake's list, with one row for the host's tabs.
    QuakeList,
    /// The tab row once the host answers again.
    Woken,
}

impl HostAwayScene {
    pub(super) const fn of(scene: DevTabMenuScene) -> Option<Self> {
        match scene {
            DevTabMenuScene::HostAway => Some(Self::Row),
            DevTabMenuScene::HostAwayTabs => Some(Self::Tabs),
            DevTabMenuScene::HostAwayCard => Some(Self::Card),
            DevTabMenuScene::HostAwayQuakeList => Some(Self::QuakeList),
            DevTabMenuScene::HostWoken => Some(Self::Woken),
            _ => None,
        }
    }
}

/// What a headless window shell shows in a scene.
struct Derived {
    entries: Vec<TabRowEntry>,
    shelves: Vec<HostShelf>,
    palette: Option<PaletteView>,
    list: Option<QuakeListView>,
    /// The shown tab on the away host, and what its card offers beside Retry.
    card: Option<(NativeTabId, Option<String>)>,
}

fn derive(scene: HostAwayScene) -> anyhow::Result<Derived> {
    let atlas = invented_atlas()?;
    let harbor = project("HAR", "Harbor", "anchor", (0x45, 0xc4, 0xa0))?;
    let orbit = project("ORB", "Orbit", "orbit", (0x4d, 0xb6, 0xe6))?;
    let away = RemoteHost::try_new(AWAY_HOST.to_owned())?;
    let here = |session: &str| name(session).map(HostSession::local);
    let there = |session: &str| name(session).map(|name| HostSession::remote(away.clone(), name));
    let tabs = [
        (here("atlas")?, Some(&atlas), "nvim notes.md"),
        (there("atlas")?, Some(&atlas), "cargo test"),
        (there("harbor")?, Some(&harbor), "claude"),
        (there("harbor-2")?, Some(&harbor), "zsh"),
        (here("orbit")?, Some(&orbit), "zsh"),
    ];
    let catalog = |answers: bool| invented_catalog(&tabs, &away, answers);
    dev_task_picker::with_headless_shell(|shell, _| {
        shell.set_window_visible(true);
        shell.handle(ShellCommand::Catalog(catalog(true)?));
        open_tabs(shell, &tabs)?;
        shell.handle(ShellCommand::Catalog(catalog(false)?));
        shell.handle(ShellCommand::Status(DesktopStatus {
            connected: true,
            offline_hosts: vec![away.clone()],
            ..DesktopStatus::default()
        }));
        let mut list = QuakeList::default();
        match scene {
            HostAwayScene::Row => {}
            HostAwayScene::Tabs => {
                shell.show_host_tabs(away.clone());
                render(shell, RenderRequest::CreatePickerTab)?;
            }
            HostAwayScene::Card => {
                let chosen = shell
                    .tabs()
                    .sessions()
                    .iter()
                    .find(|tab| tab.session().host().is_some())
                    .map(SessionTab::id)
                    .context("the shell holds no tab on the away host")?;
                shell.select(chosen);
            }
            HostAwayScene::QuakeList => {
                list.command(QuakeListCommand::Toggle, &QuakeContext::from_shell(shell));
            }
            HostAwayScene::Woken => {
                shell.handle(ShellCommand::Catalog(catalog(true)?));
                shell.handle(ShellCommand::Status(DesktopStatus {
                    connected: true,
                    ..DesktopStatus::default()
                }));
            }
        }
        let shown = shell.tabs().shown_in_row();
        Ok(Derived {
            entries: shell.tab_row(),
            shelves: shell.host_shelves(),
            palette: shell.palette_view(),
            list: list.view(&QuakeContext::from_shell(shell)),
            card: shown.filter(|_| scene == HostAwayScene::Card).map(|id| {
                (
                    id,
                    shell
                        .project_here_offer(id)
                        .map(|offer| offer.label(INVENTED_HOST)),
                )
            }),
        })
    })
}

/// The catalog listing `tabs`' sessions while `away` answers, or has been asleep or off for
/// [`AWAY_FOR`].
fn invented_catalog(
    tabs: &[(HostSession, Option<&NativeTabProject>, &str)],
    away: &RemoteHost,
    answers: bool,
) -> anyhow::Result<TerminalCatalog> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let time = |before: Duration| -> anyhow::Result<RemoteHostTime> {
        Ok(RemoteHostTime::from_unix_millis(i64::try_from(
            now.saturating_sub(before).as_millis(),
        )?))
    };
    let (listing, connection) = if answers {
        (
            RemoteHostListing::Running(
                tabs.iter()
                    .filter(|(session, ..)| session.host().is_some())
                    .map(|(session, ..)| session.name().clone())
                    .collect(),
            ),
            RemoteHostConnection::try_new(Some(time(Duration::ZERO)?), None, None)?,
        )
    } else {
        (
            RemoteHostListing::Unreachable {
                cause: RemoteHostUnavailableCause::AsleepOrOff,
                reason: format!("Tailscale holds {AWAY_HOST} as offline"),
                last_known_sessions: Vec::new(),
            },
            RemoteHostConnection::try_new(
                Some(time(AWAY_FOR)?),
                Some(time(AWAY_FOR.saturating_sub(Duration::from_mins(1)))?),
                Some(time(AWAY_FOR)?),
            )?,
        )
    };
    Ok(TerminalCatalog {
        profiles: Vec::new(),
        sessions: tabs
            .iter()
            .map(|(session, project, _)| catalog_session(session, *project))
            .collect::<Option<_>>()
            .context("every invented tab has a project")?,
        remote_hosts: vec![RemoteHostSessions {
            host: away.clone(),
            listing,
            connection,
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }],
    })
}

fn catalog_session(
    session: &HostSession,
    project: Option<&NativeTabProject>,
) -> Option<TerminalCatalogSession> {
    let project = project?;
    Some(TerminalCatalogSession {
        project: project.id.clone(),
        project_name: project.name.clone(),
        session: session.clone(),
        appearance: project.appearance.clone(),
        live: true,
        in_profile: true,
        host_offer: false,
    })
}

/// Opens `tabs` in place of the startup picker, as the desktop restores them, the first shown.
fn open_tabs(
    shell: &mut WindowShell,
    tabs: &[(HostSession, Option<&NativeTabProject>, &str)],
) -> anyhow::Result<()> {
    let create: Vec<_> = tabs
        .iter()
        .map(|(session, project, program)| NativeSessionTab {
            key: session.key(),
            title: format!("{} | {program}", session.name()),
            session: session.clone(),
            project: project.cloned(),
        })
        .collect();
    let update = NativeTabUpdate {
        close: Vec::new(),
        order: create.iter().map(|tab| tab.key.clone()).collect(),
        create,
    };
    render(shell, |reply| RenderRequest::UpdateTabs(update, reply))?;
    let picker = shell.tabs().picker().context("the shell has no picker")?;
    render(shell, |reply| RenderRequest::CloseTab(picker.get(), reply))
}

/// Asks the shell what the desktop's renderer asks it, which it answers at once.
fn render(
    shell: &mut WindowShell,
    request: impl FnOnce(mimux_gui::window_shell::Reply<()>) -> RenderRequest,
) -> anyhow::Result<()> {
    let (reply, mut answer) = oneshot::channel();
    shell.handle(ShellCommand::Render(request(reply)));
    answer.try_recv().context("the shell did not answer")??;
    Ok(())
}

pub(super) fn open_window(
    application: &libadwaita::Application,
    scene: HostAwayScene,
    (output, glow): (PathBuf, TabGlowLook),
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
    let derived = derive(scene)?;
    let quake = scene == HostAwayScene::QuakeList;
    let monograms = HostMonograms::new(INVENTED_HOST.to_owned(), vec![AWAY_HOST.to_owned()]);
    let layer = OverlayLayer::new();
    let tab_row = TabRow::new(
        &layer,
        if quake {
            PanelSide::Above
        } else {
            PanelSide::Below
        },
        TabMenuHooks {
            source: Rc::new(|_, _| None),
            handler: Rc::new(|_, _| {}),
        },
    );
    tab_row.set_glow_look(glow);
    let terminal = invented_terminal(quake);
    let stage = gtk4::Overlay::builder().child(&terminal).build();
    let card = derived
        .card
        .as_ref()
        .map(|(id, offer)| {
            let card = host_card(&stage, *id, RemoteHostUnavailableCause::AsleepOrOff)?;
            card.offer_project_here(offer.as_deref());
            anyhow::Ok(card)
        })
        .transpose()?;
    let palette = derived.palette.map(|view| {
        let palette = SessionPalette::new(Rc::new(|_| {}), INVENTED_HOST.to_owned());
        stage.add_overlay(palette.widget());
        (palette, view)
    });
    let list = derived.list.map(|view| {
        let list = QuakeOverlay::new(Rc::new(|_| {}), INVENTED_HOST.to_owned());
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
        .default_height(WINDOW_HEIGHT_PX)
        .child(layer.widget())
        .build();
    // The chip and the card's buttons draw as in a window that answers them.
    for action in TabAction::ALL {
        window.add_action(&gtk4::gio::SimpleAction::new(
            action.name(),
            action.parameter_type(),
        ));
    }
    tab_row.show(&derived.entries, &monograms);
    tab_row.show_shelves(&derived.shelves, &monograms);
    window.present();
    let exit = exit.clone();
    motion::after_frames(window.clone().upcast_ref(), Duration::ZERO, move || {
        if let Some((palette, view)) = &palette {
            palette.show(Some(view), true, &monograms);
        }
        if let Some((list, view)) = &list {
            list.show(Some(view), true, &monograms);
        }
        glib::spawn_future_local(async move {
            glib::timeout_future(SETTLE_DURATION).await;
            exit.report(dev_scene::write_picture(&window, &output).await);
            drop((tab_row, card, palette, list));
            window.close();
        });
    });
    Ok(())
}
