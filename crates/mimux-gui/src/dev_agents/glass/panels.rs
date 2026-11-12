//! The panel scenes of `mimux-gui dev-agents`: the session window's header and tab row in its
//! [top bar](crate::top_bar), its side panel slot, and its Agents column over the glass scenes'
//! terminal, composed on an overlay layer as the window composes them, with one of the window's
//! panels open on the layer, or one of the [cards](super::cards) over the stage, or none. The
//! terminal blurs beneath the top bar as the session window's does, and beneath a panel that lies
//! over it alone, where the panel draws its tint for glass.

use std::{
    cell::{Cell, RefCell},
    fmt::Write as _,
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use anyhow::Context as _;
use gtk4::{glib, prelude::*};
use mimux_gui::{
    desktop::appearance::{AppearanceEditor, AppearancePreview, AppearanceState},
    tab_terminal::TabTerminal,
    window_shell::{
        agents::AgentsPanelView,
        host_monogram::HostMonograms,
        profile_selector::ProfileSelectorRow,
        side_panel::{SidePanel, SidePanelSide},
    },
};
use mimux_models::{
    ProfileId, ProjectColor, TerminalTabTitleMode,
    ghostty::{Appearance, DesktopWindow, InheritedAppearance},
};

use super::{
    GlassScene, GlassWindow, SETTLE_DURATION, TERMINAL_WIDTH_MIN_PX, WINDOW_SIZE_PX,
    cards::{CardKind, SceneCard},
    column_follower, relayout,
};
use crate::{
    agents_column::AgentsColumn,
    agents_sidebar::AgentsSidebar,
    appearance_panel_widget::{AppearanceHooks, AppearanceLink, AppearancePanelWidget},
    dev_scene::{self, SceneExit},
    dev_tab_menu,
    glass_look::{self, BandGlass, GlassLook},
    invocation::DevTabMenuScene,
    overlay_layer::{OverlayLayer, PanelBackdrop, PanelSide},
    side_panel_view::{SidePanelView, SlotPanel},
    style::{self, ChromeColors},
    tab_row::TabRow,
    terminal_config::{self, TerminalConfig},
    terminal_surface::{ShownTerminal, TerminalSurface},
    top_bar,
    window_header::WindowHeader,
};

/// Long enough for llvmpipe to draw the panel and the glass beneath it.
const PANEL_SETTLE_DURATION: Duration = Duration::from_millis(1200);
/// Long enough for llvmpipe to draw a card's first frame, which takes seconds over the whole
/// stage, and then the glass beneath it.
const CARD_SETTLE_DURATION: Duration = Duration::from_millis(5000);

/// Which of the window's panels a scene opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::dev_agents) enum ScenePanel {
    /// None: the chrome alone, with the column open over the terminal.
    Chrome,
    /// The usage details beside the sidebar's foot.
    Usage,
    /// A question's options beside its card.
    Answers,
    /// The header's profile selector.
    Profile,
    /// The menu of the tab whose session runs two agents.
    TabMenu,
    /// The Appearance panel beside the terminal, with its Animation choices open.
    Appearance,
    /// A card over the stage, with the Agents column closed.
    Card(CardKind),
}

impl ScenePanel {
    const fn card(self) -> Option<CardKind> {
        match self {
            Self::Card(kind) => Some(kind),
            Self::Chrome
            | Self::Usage
            | Self::Answers
            | Self::Profile
            | Self::TabMenu
            | Self::Appearance => None,
        }
    }
}

/// The window's chrome around the stage, kept until the picture is taken.
pub(super) struct PanelChrome {
    _layer: OverlayLayer,
    _header: Rc<WindowHeader>,
    _tab_row: Rc<TabRow>,
    _sidebar: Rc<AgentsSidebar>,
    _appearance: Option<Rc<AppearancePanelWidget>>,
    _slot: Rc<SidePanelView>,
}

pub(super) fn open_window(
    application: &libadwaita::Application,
    (config, terminal): (TerminalConfig, &Rc<TabTerminal>),
    (scene, panel): (GlassScene, ScenePanel),
    runtime: tokio::runtime::Handle,
    exit: SceneExit,
) -> anyhow::Result<GlassWindow> {
    let colors = ChromeColors::from_config(&config.ghostty);
    let inherited = terminal_config::inherited_from(&config.ghostty);
    let surface = Rc::new(TerminalSurface::new(config));
    let stage = gtk4::Overlay::builder()
        .child(surface.widget())
        .vexpand(true)
        .build();
    let layer = OverlayLayer::new();
    layer.guard(surface.widget());
    layer.follow_backdrop(glass_follower(&surface));
    let sidebar = sidebar(&layer, &scene.view);
    let changes: Rc<RefCell<Weak<AgentsColumn>>> = Rc::default();
    let column = AgentsColumn::new(
        &stage,
        Rc::clone(&sidebar),
        scene.column_width,
        TERMINAL_WIDTH_MIN_PX,
        column_follower(
            &surface,
            terminal,
            &changes,
            scene.look,
            &Rc::new(Cell::new(0)),
        ),
    );
    changes.replace(Rc::downgrade(&column));
    let card = panel
        .card()
        .map(|kind| SceneCard::new(kind, &stage, &surface))
        .transpose()?;
    let header = header(&layer, &scene.view)?;
    let row = dev_tab_menu::invented_row(DevTabMenuScene::Agent)?;
    let tab_row = Rc::new(TabRow::new(&layer, PanelSide::Below, row.hooks));
    tab_row.show(&row.entries, &HostMonograms::default());
    let appearance =
        (panel == ScenePanel::Appearance).then(|| appearance_panel(&layer, inherited, runtime));
    let (width, height) = WINDOW_SIZE_PX;
    let slot = Rc::new(SidePanelView::new(&stage, SidePanelSide::End, width));
    if let Some(appearance) = &appearance {
        slot.add(
            SidePanel::Appearance,
            Rc::clone(appearance) as Rc<dyn SlotPanel>,
        );
    }
    let content = top_bar::new(
        &[header.widget().upcast_ref(), tab_row.widget().upcast_ref()],
        slot.widget(),
        band_follower(&surface, terminal, &column, &slot, scene.look),
    );
    top_bar::keep_overlays_below(&content, &stage);
    layer.set_child(&content);
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(width)
        .default_height(height)
        .child(layer.widget())
        .build();
    let display = WidgetExt::display(&window);
    style::load(&display, colors);
    style::show_window_background(&window, colors);
    glass_look::load_tint(&display, scene.look);
    show_terminal(&surface, terminal);
    window.present();
    column.show(card.is_none());
    if appearance.is_some() {
        slot.show(Some(SidePanel::Appearance));
    }
    let opener = PanelOpener {
        panel,
        header: Rc::clone(&header),
        tab_row: Rc::clone(&tab_row),
        opened: row.opened,
        sidebar_root: SlotPanel::widget(&*sidebar),
        appearance_root: appearance
            .as_ref()
            .map(|appearance| SlotPanel::widget(&**appearance)),
        card,
    };
    take_picture(window, opener, scene.output, exit);
    Ok(GlassWindow {
        _surface: surface,
        _column: column,
        _modal: None,
        _chrome: Some(PanelChrome {
            _layer: layer,
            _header: header,
            _tab_row: tab_row,
            _sidebar: sidebar,
            _appearance: appearance,
            _slot: slot,
        }),
    })
}

/// Follows the top bar's height as the session window does: the grid, the column, and the slot
/// keep below the bar, and the terminal blurs its picture beneath it in `look`.
fn band_follower(
    surface: &Rc<TerminalSurface<()>>,
    terminal: &Rc<TabTerminal>,
    column: &Rc<AgentsColumn>,
    slot: &Rc<SidePanelView>,
    look: GlassLook,
) -> impl Fn(u32) + 'static {
    let surface = Rc::downgrade(surface);
    let terminal = Rc::downgrade(terminal);
    let column = Rc::downgrade(column);
    let slot = Rc::downgrade(slot);
    move |height| {
        let (Some(surface), Some(terminal), Some(column), Some(slot)) = (
            surface.upgrade(),
            terminal.upgrade(),
            column.upgrade(),
            slot.upgrade(),
        ) else {
            return;
        };
        column.set_top_inset(height);
        slot.set_top_inset(height);
        if surface.set_top_band(Some(BandGlass { height, look })) {
            relayout(&surface, &terminal);
        }
    }
}

/// The header, its profile selector listing invented profiles with Work in use, and its Agents
/// button counting `view`'s agents, as the window's does while the column shows them.
fn header(layer: &OverlayLayer, view: &AgentsPanelView) -> anyhow::Result<Rc<WindowHeader>> {
    let header = Rc::new(WindowHeader::new(
        layer,
        "app.select-profile".to_owned(),
        || {},
        || {},
        |_| {},
    ));
    header.show_profiles(Some("Work"), &invented_profiles()?);
    header.show_agents(view.needing_owner.len(), view.to_review.len(), true);
    Ok(header)
}

/// The sidebar showing `view`.
fn sidebar(layer: &OverlayLayer, view: &AgentsPanelView) -> Rc<AgentsSidebar> {
    let sidebar = AgentsSidebar::new(layer, Rc::new(|_| {}));
    sidebar.show(view);
    sidebar
}

/// Blurs the terminal beneath the layer's panel while the terminal alone lies beneath it.
fn glass_follower(
    surface: &Rc<TerminalSurface<()>>,
) -> impl Fn(&OverlayLayer, Option<PanelBackdrop>) -> bool + 'static {
    let surface = Rc::downgrade(surface);
    move |layer, backdrop| {
        let Some(surface) = surface.upgrade() else {
            return false;
        };
        let glass = backdrop
            .filter(|_| surface.blurs_glass())
            .and_then(|backdrop| glass_look::panel_glass(layer, surface.widget(), backdrop));
        surface.set_panel_glass(glass);
        glass.is_some()
    }
}

fn show_terminal(surface: &Rc<TerminalSurface<()>>, terminal: &Rc<TabTerminal>) {
    let resized_surface = Rc::downgrade(surface);
    let resized_terminal = Rc::downgrade(terminal);
    surface.widget().connect_resize(move |_, _, _| {
        if let (Some(surface), Some(terminal)) =
            (resized_surface.upgrade(), resized_terminal.upgrade())
        {
            relayout(&surface, &terminal);
        }
    });
    surface.show(Some(&ShownTerminal {
        id: (),
        frame: terminal.frame(),
        frame_updates: terminal.frame_updates(),
        input: terminal.input(),
    }));
}

/// Opens the scene's panel as the owner's click would.
struct PanelOpener {
    panel: ScenePanel,
    header: Rc<WindowHeader>,
    tab_row: Rc<TabRow>,
    opened: mimux_gui::window_shell::tabs::NativeTabId,
    sidebar_root: gtk4::Widget,
    appearance_root: Option<gtk4::Widget>,
    card: Option<SceneCard>,
}

impl PanelOpener {
    fn open(&self) -> anyhow::Result<()> {
        let click = |found: Option<gtk4::Button>, what: &str| {
            found
                .map(|button| button.emit_clicked())
                .ok_or_else(|| anyhow::anyhow!("the sidebar has no {what}"))
        };
        match self.panel {
            ScenePanel::Chrome => Ok(()),
            ScenePanel::Usage => click(
                find_button(&self.sidebar_root, |button| button.has_css_class("usage")),
                "usage line",
            ),
            ScenePanel::Answers => click(
                find_button(&self.sidebar_root, |button| {
                    button.label().as_deref() == Some("Answer")
                }),
                "Answer button",
            ),
            ScenePanel::Profile => {
                self.header.open_profile_selector();
                Ok(())
            }
            ScenePanel::TabMenu => {
                self.tab_row.open_menu(self.opened);
                Ok(())
            }
            ScenePanel::Appearance => click(
                self.appearance_root.as_ref().and_then(|root| {
                    find_button(root, |button| button.has_css_class("choice-button"))
                }),
                "choice list",
            ),
            ScenePanel::Card(_) => {
                let card = self.card.as_ref().context("the scene made no card")?;
                card.open();
                Ok(())
            }
        }
    }
}

/// Opens the panel once the window settled, then writes the picture to `output` once the panel
/// drew, failing the scene if either fails, and closes the window.
fn take_picture(
    window: gtk4::ApplicationWindow,
    opener: PanelOpener,
    output: PathBuf,
    exit: SceneExit,
) {
    glib::spawn_future_local(async move {
        glib::timeout_future(SETTLE_DURATION).await;
        exit.report(opener.open());
        let settle = if opener.card.is_some() {
            CARD_SETTLE_DURATION
        } else {
            PANEL_SETTLE_DURATION
        };
        glib::timeout_future(settle).await;
        exit.report(dev_scene::write_picture(&window, &output).await);
        drop(opener);
        window.close();
    });
}

/// The first button within `root` that `matches` accepts.
fn find_button(
    root: &gtk4::Widget,
    matches: impl Fn(&gtk4::Button) -> bool + Copy,
) -> Option<gtk4::Button> {
    if let Some(button) = root.downcast_ref::<gtk4::Button>()
        && matches(button)
    {
        return Some(button.clone());
    }
    std::iter::successors(root.first_child(), gtk4::Widget::next_sibling)
        .find_map(|child| find_button(&child, matches))
}

/// The Appearance panel over a stand-in desktop that accepts its requests, showing the
/// configuration's own values, its choice lists opening on `layer`.
fn appearance_panel(
    layer: &OverlayLayer,
    inherited: InheritedAppearance,
    runtime: tokio::runtime::Handle,
) -> Rc<AppearancePanelWidget> {
    let editor = AppearanceEditor::detached(
        AppearanceState {
            appearance: Appearance::default(),
            saved: Appearance::default(),
            inherited,
            preview: AppearancePreview::Saved,
            tab_title_mode: TerminalTabTitleMode::default(),
        },
        &runtime,
    );
    AppearancePanelWidget::new(
        layer,
        AppearanceLink {
            editor,
            // No Mimux configuration names a shader catalog here.
            configuration: PathBuf::from("/nonexistent/mimux-config.toml"),
            runtime,
            window: DesktopWindow::Main,
        },
        AppearanceHooks {
            close: Box::new(|| {}),
            cursor_motion: Box::new(|_| {}),
        },
    )
}

/// An invented status line over the first row, which leaves the cursor where it was, as tmux
/// draws one with `status-position top`, so the pictures show whether the top bar hides the
/// grid's first row.
pub(super) const STATUS_LINE: &str =
    "\x1b7\x1b[H\x1b[30;42m[billing] 0:cargo* 1:nvim- 2:logs\x1b[K\x1b[0m\x1b8";

/// Invented test output long and wide enough to fill the terminal behind every panel.
pub(super) fn dense_text() -> String {
    const MODULES: [&str; 6] = ["queue", "invoice", "ledger", "tenant", "export", "retry"];
    let mut text = String::new();
    for line in 0..64_usize {
        let module = MODULES[line % MODULES.len()];
        let millis = 17 + (line * 37) % 480;
        // Writing to a string cannot fail.
        let _ = write!(
            text,
            "        \x1b[1;32mPASS\x1b[0m [0.{millis:03}s] billing {module}::case_{line:02}_keeps \
             every invoice of tenant {line:02} in order across restarts and replays\r\n"
        );
    }
    text
}

/// Three invented profiles, the first in use.
fn invented_profiles() -> anyhow::Result<Vec<ProfileSelectorRow>> {
    let profile = |id: i64, name: &str, colors: &[(u8, u8, u8)], detail: &str, in_use| {
        anyhow::Ok(ProfileSelectorRow {
            profile_id: ProfileId::try_new(id)?,
            name: name.to_owned(),
            project_colors: colors
                .iter()
                .map(|&(red, green, blue)| ProjectColor::from_rgb(red, green, blue))
                .collect(),
            detail: detail.to_owned(),
            in_use,
        })
    };
    let atlas = (0xe5, 0x60, 0x4f);
    let orbit = (0x4d, 0xb6, 0xe6);
    let harbor = (0x45, 0xc4, 0xa0);
    let quill = (0xd8, 0xa6, 0x57);
    Ok(vec![
        profile(
            1,
            "Work",
            &[atlas, orbit, harbor],
            "3 projects · 7 open tabs",
            true,
        )?,
        profile(2, "Writing", &[quill], "1 project · 2 open tabs", false)?,
        profile(
            3,
            "Everything",
            &[atlas, orbit, harbor, quill],
            "4 projects",
            false,
        )?,
    ])
}
