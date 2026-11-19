//! Development only: steps the git window through its flows against the port's server, writing a
//! picture of each step, so a change to the window can be looked at on a private display. The
//! server needs a project whose branch has commits to push, such as the drive script under
//! `.artifacts/mux-0491/` creates.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    time::{Duration, Instant},
};

use gtk4::glib;
use gtl_wire::viewer::{
    RenameViewerSnapshot, SetViewerPreference, ViewerActiveState, ViewerCommitSelection,
    ViewerDiffLayout, ViewerRowSourceState,
};
use libadwaita::prelude::*;
use mimux_models::connections::ConfiguredServerPort;

use super::{
    commit_search, commits_sidebar,
    controller::{Controller, Page},
    diff_page::DiffPage,
    edit_project, push, rename_tab,
    view::GitWindow,
};
use crate::dev_scene;

const STEP_WAIT_MAX: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_millis(800);
const WORKER_THREADS: usize = 2;
const RENAMED_TAB: &str = "Release review";

pub(crate) fn run_scene(port: ConfiguredServerPort, output: PathBuf) -> anyhow::Result<ExitCode> {
    std::fs::create_dir_all(&output)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();
    let application = dev_scene::register("io.github.mimux.Gui.DevGit")?;
    Ok(dev_scene::run_registered(
        &application,
        move |application, exit| {
            let window = GitWindow::new(application, port, handle);
            window.window().present();
            let exit = exit.clone();
            glib::spawn_future_local(async move {
                let result = steps(&window, &output).await;
                exit.report(result);
                window.shut_down();
                window.window().close();
            });
            Ok(())
        },
    ))
}

async fn wait_until(what: &str, condition: impl Fn() -> bool) -> anyhow::Result<()> {
    let started = Instant::now();
    while !condition() {
        anyhow::ensure!(
            started.elapsed() < STEP_WAIT_MAX,
            "timed out waiting for {what}"
        );
        glib::timeout_future(Duration::from_millis(100)).await;
    }
    glib::timeout_future(SETTLE).await;
    Ok(())
}

async fn picture(window: &GitWindow, output: &Path, name: &str) -> anyhow::Result<()> {
    dev_scene::write_picture(
        window.window().upcast_ref(),
        &output.join(format!("{name}.png")),
    )
    .await
}

/// Renames the shown tab through its dialog's request, picturing the dialog and the renamed tab.
async fn rename_active_tab(
    window: &GitWindow,
    controller: &Rc<Controller>,
    page: &DiffPage,
    output: &Path,
) -> anyhow::Result<()> {
    let tab = page
        .active_tab()
        .ok_or_else(|| anyhow::anyhow!("no tab is shown"))?;
    rename_tab::open(controller, &tab);
    wait_until("the rename dialog", || {
        window.window().visible_dialog().is_some()
    })
    .await?;
    picture(window, output, "06-rename-tab").await?;
    close_dialog(window);
    rename_tab::rename(
        controller,
        RenameViewerSnapshot {
            tab_id: tab.id,
            name: RENAMED_TAB.to_owned(),
        },
    );
    wait_until("the renamed tab", || {
        controller.shell().is_some_and(|shell| {
            shell.tabs.iter().any(|shown| {
                shown.id == tab.id && shown.custom_name.as_deref() == Some(RENAMED_TAB)
            })
        })
    })
    .await?;
    picture(window, output, "07-renamed-tab").await?;
    Ok(())
}

fn ready_rows(controller: &Controller) -> bool {
    let Some(shell) = controller.shell() else {
        return false;
    };
    let ViewerActiveState::Ready { view } = &shell.active else {
        return false;
    };
    view.row_source == ViewerRowSourceState::Ready
        && controller
            .diff_page()
            .is_some_and(|page| page.rows_settled())
}

/// The text `copy` puts on the emptied clipboard.
async fn copied_text(window: &GitWindow, copy: impl FnOnce()) -> anyhow::Result<String> {
    let clipboard = window.window().clipboard();
    clipboard.set_text("");
    copy();
    let started = Instant::now();
    loop {
        let text = clipboard
            .read_text_future()
            .await?
            .as_deref()
            .unwrap_or_default()
            .to_owned();
        if !text.is_empty() {
            return Ok(text);
        }
        anyhow::ensure!(
            started.elapsed() < STEP_WAIT_MAX,
            "timed out waiting for the copied text"
        );
        glib::timeout_future(Duration::from_millis(100)).await;
    }
}

/// The harness's line longer than the characters the git module sends of a row.
fn long_line() -> String {
    let counts = (1..=600)
        .map(|count| count.to_string())
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"counts\":[{counts}]}}")
}

/// Copies every row of the unified diff and checks the clipboard holds the long line in full and
/// a removed line before the line that replaced it, keeping the text in `copy.txt`.
async fn check_copy(
    window: &GitWindow,
    controller: &Rc<Controller>,
    output: &Path,
) -> anyhow::Result<()> {
    let page = controller
        .diff_page()
        .ok_or_else(|| anyhow::anyhow!("the diff page is missing"))?;
    let text = copied_text(window, || page.copy_all_rows()).await?;
    std::fs::write(output.join("copy.txt"), &text)?;
    anyhow::ensure!(
        text.contains(&format!("\n{}\n", long_line())),
        "the copy lacks the long line in full"
    );
    let removed = text.find("max_by_key(|word| word.len())");
    let added = text.find("max_by_key(|word| word.chars().count())");
    anyhow::ensure!(
        removed.is_some() && removed < added,
        "the copy lacks a removed line before its replacement"
    );
    Ok(())
}

/// Selects as a pointer does, in the unified diff, the long line's characters and those of the
/// tab-indented line after it, which ends in a combining accent, and checks each copy holds exactly
/// the selected characters of the full source, and that a click without a drag copies its whole
/// row, keeping the copies in `selected-characters.txt` and a picture of the last selection.
async fn check_selected_characters(
    window: &GitWindow,
    controller: &Rc<Controller>,
    output: &Path,
) -> anyhow::Result<()> {
    let page = controller
        .diff_page()
        .ok_or_else(|| anyhow::anyhow!("the diff page is missing"))?;
    let canvas = page.canvas();
    let row = canvas
        .row_starting_with("{\"counts\":")
        .ok_or_else(|| anyhow::anyhow!("the long line's row is not loaded"))?;
    canvas.scroll_to_row(row, 3);
    glib::timeout_future(SETTLE).await;
    let long: Vec<char> = long_line().chars().collect();
    let long_from = |start: usize| long[start..].iter().collect::<String>();
    let with_line_context = controller
        .shell()
        .is_some_and(|shell| shell.preferences.copy_with_line_context);
    let whole_row = format!(
        "{}{}\n",
        if with_line_context {
            "src/counts.json:1\n"
        } else {
            ""
        },
        long_line()
    );
    let at = |row: u64, column: Option<usize>| canvas.source_position(row, column);
    let cases = [
        ("a click", at(row, Some(5)), None, whole_row),
        (
            "part of the long line",
            at(row, Some(11)),
            Some(at(row, Some(40))),
            long[11..=40].iter().collect(),
        ),
        (
            "a grapheme with its combining accent",
            at(row + 1, Some(9)),
            Some(at(row + 1, Some(17))),
            "ote: cafe\u{301}".to_owned(),
        ),
        (
            "past the right edge",
            at(row, Some(2)),
            Some(at(row, None)),
            long_from(2),
        ),
        (
            "past the shown characters into the next line's tab",
            at(row, Some(50)),
            Some(at(row + 1, Some(12))),
            format!("{}\n\tnote:", long_from(50)),
        ),
    ];
    let mut copies = String::new();
    for (name, press, release, expected) in cases {
        let text = copied_text(window, || canvas.select_and_copy(press, release)).await?;
        writeln!(copies, "{name}: {text:?}")?;
        std::fs::write(output.join("selected-characters.txt"), &copies)?;
        anyhow::ensure!(
            text == expected,
            "selecting {name} copied {text:?} instead of {expected:?}"
        );
    }
    picture(window, output, "02-selected-characters").await?;
    Ok(())
}

fn close_dialog(window: &GitWindow) {
    if let Some(dialog) = window.window().visible_dialog() {
        dialog.close();
    }
}

async fn steps(window: &Rc<GitWindow>, output: &Path) -> anyhow::Result<()> {
    let controller = window.controller();
    let projects = Rc::clone(&controller.ui().projects);
    wait_until("the connection", || controller.connected()).await?;
    controller.show_page(Page::Projects);
    wait_until("the dashboard's statuses", || projects.statuses_loaded()).await?;
    picture(window, output, "01-dashboard").await?;

    let project = projects
        .first_pushable()
        .ok_or_else(|| anyhow::anyhow!("no project has commits to push"))?;
    projects.open_project(&controller, &project);
    wait_until("the project's diff", || {
        controller.page() == Page::Diff && ready_rows(&controller)
    })
    .await?;
    picture(window, output, "02-project-diff").await?;
    check_copy(window, &controller, output).await?;
    check_selected_characters(window, &controller, output).await?;

    controller.request_shell(|mut client| async move {
        client
            .set_preference(SetViewerPreference::Layout(ViewerDiffLayout::Split))
            .await
    });
    wait_until("the split layout", || {
        controller
            .shell()
            .is_some_and(|shell| shell.preferences.render_options.layout == ViewerDiffLayout::Split)
            && ready_rows(&controller)
    })
    .await?;
    picture(window, output, "03-split").await?;
    controller.request_shell(|mut client| async move {
        client
            .set_preference(SetViewerPreference::Layout(ViewerDiffLayout::Unified))
            .await
    });

    let page = controller
        .diff_page()
        .ok_or_else(|| anyhow::anyhow!("the diff page is missing"))?;
    wait_until("the commits", || !page.commits().is_empty()).await?;
    let commit = page.commits()[0].id.clone();
    commits_sidebar::choose_commit(&page, commit.clone(), false);
    wait_until("the selected commit", || {
        controller.shell().is_some_and(|shell| {
            matches!(&shell.active, ViewerActiveState::Ready { view }
                if view.commit_selection == ViewerCommitSelection::Ready { id: commit.clone() })
        }) && ready_rows(&controller)
    })
    .await?;
    picture(window, output, "04-commit").await?;
    commits_sidebar::choose_commit(&page, commit, false);

    page.open_find();
    page.search_text(&controller, "count");
    wait_until("the find's matches", || page.find_settled()).await?;
    picture(window, output, "05-find").await?;
    page.search_text(&controller, "");

    rename_active_tab(window, &controller, &page, output).await?;

    push::start(
        &controller,
        &push::PushSource::Project(project.path.clone()),
    );
    wait_until("the push confirmation", || {
        window.window().visible_dialog().is_some()
    })
    .await?;
    picture(window, output, "08-push-confirmation").await?;
    close_dialog(window);

    controller.show_page(Page::Projects);
    wait_until("the dashboard", || projects.statuses_loaded()).await?;
    picture(window, output, "09-dashboard").await?;
    let finder = commit_search::open_for_project(&controller, &project);
    wait_until("the commit finder's results", || finder.settled()).await?;
    picture(window, output, "10-commit-finder").await?;
    close_dialog(window);

    edit_project::open(&controller, &projects, &project);
    wait_until("the project editor", || {
        window.window().visible_dialog().is_some()
    })
    .await?;
    picture(window, output, "11-edit-project").await?;
    close_dialog(window);
    Ok(())
}
