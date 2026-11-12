//! `mimux-gui dev-tab-drag`: draws the tab row with invented project tabs, without a server, and
//! drags them with xdotool on its private X display as a person does: one tab within its run, one
//! run past its edge and before another run, and one drag that Esc cancels. Each drop reorders the
//! row as the window would until its desktop answers. Then it closes a tab that is not shown with
//! the close button it shows while hovered, moves the pointer off the row, and clicks another tab
//! that is not shown. It writes the
//! window mid-drag in tab mode, after the tab's drop, mid-drag in rail mode, after the run's drop,
//! with the hovered tab's close button, with the closed tab's neighbors held, and with them
//! widened into the output directory, and fails when a drop leaves the tabs in another order than
//! the drag asked for, when a drag selects a tab, when the hovered tab shows no close button or
//! its click selects the tab, when the next tab does not slide into the closed tab's place under
//! the pointer, when the tabs do not fill the row once the pointer leaves it, or when a click on a
//! tab that is not shown does not select it.
//! `just gui tab-drag` runs it on a private display.
//!
//! The pointer reaches the display at the window's pixels, which holds while the window is the
//! display's only one, at its origin, at scale 1, as on `xvfb-run` without a window manager.

use std::{cell::RefCell, ffi::OsString, path::Path, process::ExitCode, rc::Rc, time::Duration};

use anyhow::Context as _;
use gtk4::{gdk, gio, glib, graphene, prelude::*};
use mimux_application::ghostty::ports::{NativeSessionTab, NativeTabProject, NativeTabUpdate};
use mimux_gui::window_shell::{
    host_monogram::HostMonograms,
    row::{TabLabel, TabRowEntry, TabRowKey},
    tab_moves::moved_order,
    tabs::{NativeTabId, SessionTab, WindowTabs},
};
use mimux_models::{
    HostSession, ProjectAppearance, ProjectColor, ProjectIcon, ProjectId, ProjectName, SessionName,
    ghostty::config::GhosttyConfig,
};

use crate::{
    dev_scene,
    invocation::DevTabDragArguments,
    overlay_layer::{OverlayLayer, PanelSide},
    style::{self, ChromeColors},
    tab_actions::TabAction,
    tab_row::{STRIP_CSS_CLASS, TabRow, tab_menu::TabMenuHooks},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevTabDrag";
const WINDOW_WIDTH_PX: i32 = 1100;
const WINDOW_HEIGHT_PX: i32 = 240;
/// Long enough for a window on a private display to lay out and draw.
const SETTLE: Duration = Duration::from_millis(700);
/// Long enough for tabs to slide where a drag or drop puts them.
const SLIDE_SETTLE: Duration = Duration::from_millis(400);
/// How far the pointer moves between two of its events.
const STEP_PX: f64 = 6.0;
/// The time between two pointer events, about a 125 Hz mouse's.
const STEP_INTERVAL_S: f64 = 0.008;
const TAB_CLASS: &str = "tab";
const TAB_CLOSE_CLASS: &str = "tab-close";
/// The tabs the row starts with.
const TAB_COUNT: usize = 7;
/// The space a row's last tab leaves before the strip's end.
const ROW_END_GAP_PX: f32 = 10.0;
/// How far a tab may stand from where the check expects it, for rounding.
const PLACE_TOLERANCE_PX: f32 = 2.0;

/// The tab ids the row asked to select, in order.
type Selections = Rc<RefCell<Vec<u64>>>;

pub(crate) fn run(arguments: &DevTabDragArguments) -> anyhow::Result<ExitCode> {
    let entries = Rc::new(RefCell::new(entries()?));
    let selections = Selections::default();
    std::fs::create_dir_all(&arguments.output)
        .with_context(|| format!("creating {}", arguments.output.display()))?;
    let output = arguments.output.clone();
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        let window = open_window(application, &entries, &selections);
        let exit = exit.clone();
        let selections = Rc::clone(&selections);
        glib::spawn_future_local(async move {
            exit.report(drag_tabs(&window, &entries, &selections, &output).await);
            window.close();
        });
        Ok(())
    })
}

/// A window holding the tab row above an empty terminal, whose drops reorder `entries` and whose
/// selections land in `selections`.
fn open_window(
    application: &libadwaita::Application,
    entries: &Rc<RefCell<Vec<TabRowEntry>>>,
    selections: &Selections,
) -> gtk4::ApplicationWindow {
    if let Some(display) = gdk::Display::default() {
        style::load(
            &display,
            ChromeColors::from_config(&GhosttyConfig::default()),
        );
    }
    let layer = OverlayLayer::new();
    let tab_row = Rc::new(TabRow::new(
        &layer,
        PanelSide::Below,
        TabMenuHooks {
            source: Rc::new(|_, _| None),
            handler: Rc::new(|_, _| {}),
        },
    ));
    let close = gio::SimpleAction::new(TabAction::Close.name(), TabAction::Close.parameter_type());
    let closed_row = Rc::downgrade(&tab_row);
    let closed_entries = Rc::clone(entries);
    close.connect_activate(move |_, target| {
        let Some(id) = target.and_then(glib::Variant::get::<u64>) else {
            return;
        };
        let mut entries = closed_entries.borrow_mut();
        entries.retain(|entry| entry.id.get() != id);
        if let Some(row) = closed_row.upgrade() {
            row.show(&entries, &HostMonograms::default());
        }
    });
    let select =
        gio::SimpleAction::new(TabAction::Select.name(), TabAction::Select.parameter_type());
    let selected = Rc::clone(selections);
    select.connect_activate(move |_, target| {
        if let Some(id) = target.and_then(glib::Variant::get::<u64>) {
            selected.borrow_mut().push(id);
        }
    });
    let moved_row = Rc::downgrade(&tab_row);
    let moved_entries = Rc::clone(entries);
    tab_row.enable_drag(Rc::new(move |drop| {
        eprintln!("dropped: {drop:?}");
        let mut entries = moved_entries.borrow_mut();
        let tabs: Vec<(HostSession, Option<ProjectId>)> = entries
            .iter()
            .filter_map(|entry| match &entry.key {
                TabRowKey::Session(session) => Some((
                    session.clone(),
                    entry.project.as_ref().map(|project| project.id.clone()),
                )),
                TabRowKey::Settings => None,
            })
            .collect();
        if let Some(order) = moved_order(&tabs, &drop) {
            entries.sort_by_key(|entry| match &entry.key {
                TabRowKey::Session(session) => order
                    .iter()
                    .position(|candidate| candidate == session)
                    .unwrap_or(order.len()),
                TabRowKey::Settings => usize::MAX,
            });
        }
        if let Some(row) = moved_row.upgrade() {
            row.show(&entries, &HostMonograms::default());
        }
    }));
    let terminal = gtk4::Box::builder()
        .vexpand(true)
        .css_classes(["empty-page"])
        .build();
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .build();
    content.append(tab_row.widget());
    content.append(&terminal);
    layer.set_child(&content);
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .decorated(false)
        .default_width(WINDOW_WIDTH_PX)
        .default_height(WINDOW_HEIGHT_PX)
        .child(layer.widget())
        .build();
    window.add_action(&close);
    window.add_action(&select);
    tab_row.show(&entries.borrow(), &HostMonograms::default());
    // The window keeps the row until it is destroyed.
    window.connect_destroy(move |_| drop(Rc::clone(&tab_row)));
    window.present();
    window
}

/// Drags the tabs, writing the pictures into `output` and checking each drop's order.
async fn drag_tabs(
    window: &gtk4::ApplicationWindow,
    entries: &Rc<RefCell<Vec<TabRowEntry>>>,
    selections: &Selections,
    output: &Path,
) -> anyhow::Result<()> {
    glib::timeout_future(SETTLE).await;
    let tabs = tab_middles(window, TAB_COUNT)?;
    let width_px = tabs[1].0 - tabs[0].0;
    let y = tabs[0].1;

    // Tab mode: atlas moves past atlas-1, within Atlas's run.
    let from = tabs[0].0;
    xdotool(press_and_move(from, from + width_px * 1.2, y)).await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    write_and_print_picture(window, output, "tab-mode.png").await?;
    xdotool(release()).await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    write_and_print_picture(window, output, "tab-drop.png").await?;
    expect_order(
        entries,
        "atlas-1 atlas atlas-2 orbit orbit-1 harbor Settings",
    )?;

    // Rail mode: orbit leaves Orbit's run, which moves before Atlas's.
    let from = tabs[3].0;
    xdotool(press_and_move(from, from - width_px * 2.8, y)).await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    write_and_print_picture(window, output, "rail-mode.png").await?;
    xdotool(move_and_release(
        from - width_px * 2.8,
        from - width_px * 3.3,
        y,
    ))
    .await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    write_and_print_picture(window, output, "rail-drop.png").await?;
    expect_order(
        entries,
        "orbit orbit-1 atlas-1 atlas atlas-2 harbor Settings",
    )?;

    // Esc: Harbor's lone tab starts in rail mode, then everything goes back.
    let from = tabs[5].0;
    xdotool(press_and_move(from, from - width_px * 2.5, y)).await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    xdotool(vec!["key".to_owned(), "Escape".to_owned()]).await?;
    xdotool(release()).await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    write_and_print_picture(window, output, "cancelled.png").await?;
    expect_order(
        entries,
        "orbit orbit-1 atlas-1 atlas atlas-2 harbor Settings",
    )?;
    anyhow::ensure!(
        selections.borrow().is_empty(),
        "dragging tabs selected {:?}",
        selections.borrow()
    );
    close_under_pointer(window, entries, selections, output).await?;
    click_selects(window, entries, selections).await
}

/// Clicks orbit-1, which is not shown, checking that the click selects it.
async fn click_selects(
    window: &gtk4::ApplicationWindow,
    entries: &Rc<RefCell<Vec<TabRowEntry>>>,
    selections: &Selections,
) -> anyhow::Result<()> {
    let (index, id) = entries
        .borrow()
        .iter()
        .enumerate()
        .find(|(_, entry)| entry.label.primary == "orbit-1")
        .map(|(index, entry)| (index, entry.id.get()))
        .context("found no orbit-1 tab")?;
    let (x, y) = tab_middles(window, TAB_COUNT - 1)?[index];
    selections.borrow_mut().clear();
    xdotool(
        [
            "mousemove",
            &pixel(x),
            &pixel(y),
            "sleep",
            "0.1",
            "click",
            "1",
        ]
        .map(str::to_owned)
        .to_vec(),
    )
    .await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    anyhow::ensure!(
        *selections.borrow() == [id],
        "clicking orbit-1 selected {:?}, not its tab {id}",
        selections.borrow()
    );
    Ok(())
}

/// Hovers atlas-1, which is not shown, and clicks the close button it shows, checking that the
/// click does not select it and that atlas slides into its place under the pointer while the
/// others keep their widths, then moves the pointer onto the terminal, checking that the tabs
/// widen to fill the row.
async fn close_under_pointer(
    window: &gtk4::ApplicationWindow,
    entries: &Rc<RefCell<Vec<TabRowEntry>>>,
    selections: &Selections,
    output: &Path,
) -> anyhow::Result<()> {
    let before = tab_bounds(window, TAB_COUNT)?;
    let closed = before[2];
    let closed_id = entries
        .borrow()
        .iter()
        .find(|entry| entry.label.primary == "atlas-1")
        .map(|entry| entry.id.get())
        .context("found no atlas-1 tab")?;
    let (hover_x, hover_y) = middle(&closed);
    xdotool(
        ["mousemove", &pixel(hover_x), &pixel(hover_y)]
            .map(str::to_owned)
            .to_vec(),
    )
    .await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    let mut close_buttons = Vec::new();
    collect_bounds(
        window.upcast_ref(),
        window,
        TAB_CLOSE_CLASS,
        &mut close_buttons,
    );
    let hovered_close = close_buttons
        .into_iter()
        .find(|button| closed.contains_rect(button))
        .context("hovered atlas-1 shows no close button")?;
    write_and_print_picture(window, output, "close-hover.png").await?;
    selections.borrow_mut().clear();
    let (x, y) = middle(&hovered_close);
    xdotool(
        [
            "mousemove",
            &pixel(x),
            &pixel(y),
            "sleep",
            "0.1",
            "click",
            "1",
        ]
        .map(str::to_owned)
        .to_vec(),
    )
    .await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    write_and_print_picture(window, output, "close-held.png").await?;
    anyhow::ensure!(
        !selections.borrow().contains(&closed_id),
        "clicking atlas-1's close button selected it"
    );
    expect_order(entries, "orbit orbit-1 atlas atlas-2 harbor Settings")?;
    let held = tab_bounds(window, TAB_COUNT - 1)?;
    anyhow::ensure!(
        (held[2].x() - closed.x()).abs() <= PLACE_TOLERANCE_PX
            && (held[2].width() - closed.width()).abs() <= PLACE_TOLERANCE_PX,
        "atlas stands at {:?} under the pointer, not in atlas-1's place {closed:?}",
        held[2]
    );
    let row_end = strip_end(window)?;
    let empty_px = row_end - ROW_END_GAP_PX - right(&held[TAB_COUNT - 2]);
    anyhow::ensure!(
        empty_px >= closed.width(),
        "held tabs leave {empty_px} px before the strip's end, not a tab's width"
    );

    xdotool(
        ["mousemove", &pixel(x), &pixel(y + 120.0)]
            .map(str::to_owned)
            .to_vec(),
    )
    .await?;
    glib::timeout_future(SLIDE_SETTLE).await;
    write_and_print_picture(window, output, "close-widened.png").await?;
    let widened = tab_bounds(window, TAB_COUNT - 1)?;
    let empty_px = row_end - ROW_END_GAP_PX - right(&widened[TAB_COUNT - 2]);
    anyhow::ensure!(
        empty_px.abs() <= PLACE_TOLERANCE_PX,
        "widened tabs leave {empty_px} px before the strip's end"
    );
    Ok(())
}

/// Each of the `count` tabs' middles in window pixels, in the row's order.
fn tab_middles(window: &gtk4::ApplicationWindow, count: usize) -> anyhow::Result<Vec<(f64, f64)>> {
    Ok(tab_bounds(window, count)?.iter().map(middle).collect())
}

/// Each of the `count` tabs' bounds in window pixels, in the row's order.
fn tab_bounds(
    window: &gtk4::ApplicationWindow,
    count: usize,
) -> anyhow::Result<Vec<graphene::Rect>> {
    let mut bounds = Vec::new();
    collect_bounds(window.upcast_ref(), window, TAB_CLASS, &mut bounds);
    bounds.sort_by(|left, right| left.x().total_cmp(&right.x()));
    anyhow::ensure!(
        bounds.len() == count,
        "found {} tabs, not {count}",
        bounds.len()
    );
    Ok(bounds)
}

/// Where the tabs' strip ends in window pixels.
fn strip_end(window: &gtk4::ApplicationWindow) -> anyhow::Result<f32> {
    let mut bounds = Vec::new();
    collect_bounds(window.upcast_ref(), window, STRIP_CSS_CLASS, &mut bounds);
    bounds.first().map(right).context("found no tab strip")
}

/// The window bounds of the mapped widgets with `class`.
fn collect_bounds(
    widget: &gtk4::Widget,
    window: &gtk4::ApplicationWindow,
    class: &str,
    found: &mut Vec<graphene::Rect>,
) {
    if !widget.is_mapped() {
        return;
    }
    if widget.has_css_class(class)
        && let Some(bounds) = widget.compute_bounds(window)
    {
        let (surface_x, surface_y) = window.surface_transform();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a window's surface offset of a few pixels"
        )]
        found.push(bounds.offset_r(surface_x as f32, surface_y as f32));
        return;
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        collect_bounds(&current, window, class, found);
        child = current.next_sibling();
    }
}

fn middle(bounds: &graphene::Rect) -> (f64, f64) {
    let center = bounds.center();
    (f64::from(center.x()), f64::from(center.y()))
}

fn right(bounds: &graphene::Rect) -> f32 {
    bounds.x() + bounds.width()
}

/// Presses at `from_px` and moves to `to_px` in even steps, holding the button.
fn press_and_move(from_px: f64, to_px: f64, y_px: f64) -> Vec<String> {
    let mut arguments = vec![
        "mousemove".to_owned(),
        pixel(from_px),
        pixel(y_px),
        "sleep".to_owned(),
        "0.1".to_owned(),
        "mousedown".to_owned(),
        "1".to_owned(),
    ];
    arguments.extend(steps(from_px, to_px, y_px));
    arguments
}

/// Moves on from `from_px` to `to_px` in even steps and lets go there.
fn move_and_release(from_px: f64, to_px: f64, y_px: f64) -> Vec<String> {
    let mut arguments = steps(from_px, to_px, y_px);
    arguments.extend(release());
    arguments
}

fn release() -> Vec<String> {
    ["sleep", "0.1", "mouseup", "1"].map(str::to_owned).to_vec()
}

fn steps(from_px: f64, to_px: f64, y_px: f64) -> Vec<String> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a drag across the row takes a few hundred steps"
    )]
    let count = ((to_px - from_px).abs() / STEP_PX).ceil().max(1.0) as u32;
    (1..=count)
        .flat_map(|step| {
            let x = from_px + (to_px - from_px) * f64::from(step) / f64::from(count);
            [
                "sleep".to_owned(),
                format!("{STEP_INTERVAL_S:.3}"),
                "mousemove".to_owned(),
                pixel(x),
                pixel(y_px),
            ]
        })
        .collect()
}

fn pixel(position: f64) -> String {
    format!("{:.0}", position.round())
}

async fn xdotool(arguments: Vec<String>) -> anyhow::Result<()> {
    let arguments: Vec<OsString> = std::iter::once("xdotool".to_owned())
        .chain(arguments)
        .map(OsString::from)
        .collect();
    gio::Subprocess::newv(
        &arguments
            .iter()
            .map(OsString::as_os_str)
            .collect::<Vec<_>>(),
        gio::SubprocessFlags::NONE,
    )?
    .wait_check_future()
    .await
    .context("dragging with xdotool")
}

fn expect_order(entries: &RefCell<Vec<TabRowEntry>>, expected: &str) -> anyhow::Result<()> {
    let order = entries
        .borrow()
        .iter()
        .map(|entry| entry.label.primary.clone())
        .collect::<Vec<_>>()
        .join(" ");
    anyhow::ensure!(order == expected, "the row reads {order}, not {expected}");
    eprintln!("order: {order}");
    Ok(())
}

/// Writes `window` into the PNG file `name` in `output`, then prints its path, since the recipe
/// lists no pictures of its own.
async fn write_and_print_picture(
    window: &gtk4::ApplicationWindow,
    output: &Path,
    name: &str,
) -> anyhow::Result<()> {
    let path = output.join(name);
    dev_scene::write_picture(window, &path).await?;
    println!("{}", path.display());
    Ok(())
}

fn project(
    id: &str,
    name: &str,
    icon: &str,
    rgb: (u8, u8, u8),
) -> anyhow::Result<NativeTabProject> {
    let (red, green, blue) = rgb;
    Ok(NativeTabProject {
        id: ProjectId::try_new(id.to_owned())?,
        name: ProjectName::try_new(name.to_owned())?,
        appearance: ProjectAppearance::with_inherited_color(
            ProjectIcon::try_new(icon.to_owned())?,
            ProjectColor::from_rgb(red, green, blue),
        ),
    })
}

/// Atlas's three tabs, Orbit's two, Harbor's one, then the Settings tab, which stays put.
fn entries() -> anyhow::Result<Vec<TabRowEntry>> {
    let atlas = project("ATL", "Atlas", "compass", (0xe5, 0x60, 0x4f))?;
    let orbit = project("ORB", "Orbit", "orbit", (0x4d, 0xb6, 0xe6))?;
    let harbor = project("HAR", "Harbor", "anchor", (0x45, 0xc4, 0xa0))?;
    let tabs = [
        ("atlas", &atlas),
        ("atlas-1", &atlas),
        ("atlas-2", &atlas),
        ("orbit", &orbit),
        ("orbit-1", &orbit),
        ("harbor", &harbor),
    ];
    let sessions = tabs
        .iter()
        .map(|(name, project)| {
            let session = HostSession::local(SessionName::try_new((*name).to_owned())?);
            anyhow::Ok((session, *project))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let (ids, settings) = tab_ids(&sessions)?;
    let mut entries = Vec::with_capacity(tabs.len() + 1);
    for (index, ((session, project), id)) in sessions.into_iter().zip(ids).enumerate() {
        let name = session.name().to_string();
        entries.push(TabRowEntry {
            id,
            key: TabRowKey::Session(session),
            label: TabLabel {
                primary: name,
                program: None,
            },
            host: None,
            project: Some(project.clone()),
            mark: None,
            selected: index == 0,
            stopped: false,
        });
    }
    entries.push(TabRowEntry {
        id: settings,
        key: TabRowKey::Settings,
        label: TabLabel {
            primary: "Settings".to_owned(),
            program: None,
        },
        host: None,
        project: None,
        mark: None,
        selected: false,
        stopped: false,
    });
    Ok(entries)
}

/// The window's tab ids for `sessions`, in order, and the Settings tab's, as its tab inventory
/// hands them out.
fn tab_ids(
    sessions: &[(HostSession, &NativeTabProject)],
) -> anyhow::Result<(Vec<NativeTabId>, NativeTabId)> {
    let mut tabs = WindowTabs::with_startup_picker();
    let create = sessions
        .iter()
        .map(|(session, project)| NativeSessionTab {
            key: session.key(),
            session: session.clone(),
            title: session.name().to_string(),
            project: Some((*project).clone()),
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
    let settings = tabs.add_settings(0)?;
    Ok((
        tabs.sessions().iter().map(SessionTab::id).collect(),
        settings,
    ))
}
