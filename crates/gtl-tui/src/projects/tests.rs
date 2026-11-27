use gtl_models::{
    git::CommitCount,
    projects::{
        catalogue::{ProjectId, ProjectStatus, ProjectStatusFilter},
        scope::ProjectScopeFilter,
    },
    repository::{
        PathCount,
        status::{RepositoryStatus, StatusChanges, StatusHead, StatusUpstream},
    },
    settings::ProjectsSort,
    tui_keybindings::TuiKeybindings,
};
use gtl_wire::viewer::{
    ViewerTheme,
    projects::{
        ViewerProject, ViewerProjectBranchComparison, ViewerProjectPage, ViewerProjectStatus,
        ViewerProjectsCursor,
    },
};
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};

use super::{Projects, ProjectsCommand, draw};
use crate::{backend::StatusReport, screen::Target, tests::rows, theme::ThemeStyles};

fn describe(error: &anyhow::Error) -> String {
    error.to_string()
}

fn project(id: &str, name: &str, status: ProjectStatus) -> ViewerProject {
    ViewerProject {
        favorite: false,
        id: ProjectId::try_new(id.to_owned()).unwrap(),
        path: std::path::PathBuf::from(format!("/fixture/repositories/{name}"))
            .try_into()
            .unwrap(),
        name: name.to_owned().try_into().unwrap(),
        comparison_branch: "main".to_owned().try_into().unwrap(),
        status,
    }
}

fn page(projects: Vec<ViewerProject>, total: u32, count_before: u32) -> ViewerProjectPage {
    ViewerProjectPage::try_new(projects, total, count_before).unwrap()
}

pub(crate) fn catalogue() -> Vec<ViewerProject> {
    vec![
        project("APP", "example-app", ProjectStatus::Active),
        project("DOCS", "example-docs", ProjectStatus::Paused),
    ]
}

pub(crate) fn loaded(projects: Vec<ViewerProject>) -> Projects {
    let mut screen = Projects::new(ProjectsSort::Changes, ProjectScopeFilter::DefaultScope);
    screen.take_page_request().unwrap();
    let total = u32::try_from(projects.len()).unwrap();
    screen.page_loaded(Ok(page(projects, total, 0)), describe);
    screen
}

fn tracking(id: &str, ahead: u64) -> StatusReport {
    StatusReport::Queried {
        project_id: ProjectId::try_new(id.to_owned()).unwrap(),
        result: Ok(ViewerProjectStatus {
            project_id: ProjectId::try_new(id.to_owned()).unwrap(),
            status: RepositoryStatus::Present {
                head: StatusHead::Branch {
                    name: "feature".to_owned().try_into().unwrap(),
                    upstream: StatusUpstream::Tracking {
                        reference: "refs/remotes/origin/feature".parse().unwrap(),
                        ahead: CommitCount::new(ahead),
                    },
                },
                changes: StatusChanges::from_counts(PathCount::new(1), PathCount::new(0)),
            },
            comparison_branch: "main".to_owned().try_into().unwrap(),
            branch_comparison: ViewerProjectBranchComparison::Upstream,
        }),
    }
}

fn press(screen: &mut Projects, code: KeyCode) -> ProjectsCommand {
    screen.key(
        KeyEvent::new(code, KeyModifiers::NONE),
        &TuiKeybindings::default(),
        None,
        "",
    )
}

fn screen_rows(screen: &mut Projects, width: u16, height: u16) -> Vec<String> {
    let keybindings = TuiKeybindings::default();
    screen.prepare_frame(Rect::new(0, 0, width, height), &keybindings);
    let theme = ThemeStyles::new(ViewerTheme::Dark, true);
    rows(width, height, |frame| {
        draw(frame, screen, &theme, &keybindings, "", describe);
    })
}

#[test]
fn filters_and_sorts_request_pages_and_the_sort_is_saved() {
    let mut screen = Projects::new(ProjectsSort::Changes, ProjectScopeFilter::DefaultScope);
    let first = screen.take_page_request().unwrap();
    assert_eq!(first.cursor, ViewerProjectsCursor::First);
    assert_eq!(first.status, ProjectStatusFilter::Active);
    assert_eq!(first.sort, Some(ProjectsSort::Changes));
    assert!(screen.take_page_request().is_none());
    screen.page_loaded(Ok(page(catalogue(), 2, 0)), describe);

    assert!(matches!(
        press(&mut screen, KeyCode::Char('f')),
        ProjectsCommand::None
    ));
    assert_eq!(
        screen.take_page_request().unwrap().status,
        ProjectStatusFilter::Paused
    );
    assert!(matches!(
        press(&mut screen, KeyCode::Char('s')),
        ProjectsCommand::SaveSort(ProjectsSort::Name)
    ));
    assert_eq!(
        screen.take_page_request().unwrap().sort,
        Some(ProjectsSort::Name)
    );
    screen.set_sort(ProjectsSort::Name);
    assert!(
        screen.take_page_request().is_none(),
        "the saved sort is already shown"
    );
}

#[test]
fn the_scope_toggle_requests_every_project_and_back_from_the_first_page() {
    let mut screen = Projects::new(ProjectsSort::Changes, ProjectScopeFilter::DefaultScope);
    assert_eq!(
        screen.take_page_request().unwrap().scope,
        ProjectScopeFilter::DefaultScope
    );
    screen.page_loaded(Ok(page(catalogue(), 2, 0)), describe);

    for (scope, status) in [
        (ProjectScopeFilter::All, "Showing every project"),
        (
            ProjectScopeFilter::DefaultScope,
            "Showing the default project scope",
        ),
    ] {
        assert!(matches!(
            press(&mut screen, KeyCode::Char('a')),
            ProjectsCommand::None
        ));
        let request = screen.take_page_request().unwrap();
        assert_eq!(
            (request.scope, request.cursor),
            (scope, ViewerProjectsCursor::First)
        );
        assert_eq!(screen.status, status);
    }

    let mut every_project = Projects::new(ProjectsSort::Changes, ProjectScopeFilter::All);
    assert_eq!(
        every_project.take_page_request().unwrap().scope,
        ProjectScopeFilter::All
    );
}

#[test]
fn scoped_pages_name_the_scope_and_explain_an_empty_scope() {
    let mut screen = Projects::new(ProjectsSort::Changes, ProjectScopeFilter::DefaultScope);
    screen.take_page_request().unwrap();
    screen.page_loaded(Ok(page(catalogue(), 2, 0).with_scoped(true)), describe);
    let scoped = screen_rows(&mut screen, 100, 20).join("\n");
    assert!(
        scoped.contains("Active · 2 projects in scope · by most changes"),
        "{scoped}"
    );

    press(&mut screen, KeyCode::Char('r'));
    screen.take_page_request().unwrap();
    screen.page_loaded(Ok(page(Vec::new(), 0, 0).with_scoped(true)), describe);
    let empty = screen_rows(&mut screen, 100, 20).join("\n");
    assert!(
        empty.contains("No active projects in the default scope"),
        "{empty}"
    );
    assert!(empty.contains("Press a to show every project."), "{empty}");
}

#[test]
fn moving_past_a_page_loads_the_next_one_and_keeps_the_selection_on_reload() {
    let mut screen = Projects::new(ProjectsSort::Changes, ProjectScopeFilter::DefaultScope);
    screen.take_page_request().unwrap();
    screen.page_loaded(Ok(page(catalogue(), 3, 0)), describe);
    press(&mut screen, KeyCode::Char('j'));
    press(&mut screen, KeyCode::Char('j'));
    let next = screen.take_page_request().unwrap();
    assert_eq!(
        next.cursor,
        ViewerProjectsCursor::After(ProjectId::try_new("DOCS".to_owned()).unwrap())
    );
    screen.page_loaded(
        Ok(page(
            vec![project("WEB", "example-web", ProjectStatus::Active)],
            3,
            2,
        )),
        describe,
    );
    assert_eq!(
        screen.selected_project().unwrap().name.as_ref(),
        "example-web"
    );

    press(&mut screen, KeyCode::Char('r'));
    let reload = screen.take_page_request().unwrap();
    assert_eq!(reload.cursor, next.cursor);
    screen.page_loaded(
        Ok(page(
            vec![
                project("API", "example-api", ProjectStatus::Active),
                project("WEB", "example-web", ProjectStatus::Active),
            ],
            4,
            2,
        )),
        describe,
    );
    assert_eq!(
        screen.selected_project().unwrap().name.as_ref(),
        "example-web"
    );
}

#[test]
fn rows_show_git_status_and_paused_projects_at_desktop_and_phone_widths() {
    let mut screen = loaded(catalogue());
    screen.status_reported(tracking("APP", 2));
    let desktop = screen_rows(&mut screen, 100, 20).join("\n");
    assert!(desktop.contains("● example-app"), "{desktop}");
    assert!(desktop.contains("2 unpushed commits"), "{desktop}");
    assert!(
        desktop.contains("APP · feature · !1 ?0 · Changes to review"),
        "{desktop}"
    );
    assert!(desktop.contains("example-docs  ⏸ Paused"), "{desktop}");
    assert!(desktop.contains("Loading Git status…"), "{desktop}");
    assert!(
        desktop.contains("Active · 2 projects · by most changes"),
        "{desktop}"
    );

    let phone = screen_rows(&mut screen, 45, 20);
    assert!(
        phone
            .iter()
            .all(|row| unicode_width::UnicodeWidthStr::width(row.as_str()) == 45)
    );
    let phone = phone.join("\n");
    assert!(phone.contains("example-app"), "{phone}");
    assert!(phone.contains("Active · 2 projects"), "{phone}");
}

#[test]
fn statuses_whose_following_ended_ask_for_a_refresh() {
    let mut screen = loaded(catalogue());
    assert!(screen.take_status_selection().is_some());
    screen.status_reported(tracking("APP", 2));
    screen.statuses_ended();
    let desktop = screen_rows(&mut screen, 100, 20).join("\n");
    assert!(
        desktop.contains("Git status is stale; refresh to retry"),
        "{desktop}"
    );
    assert!(desktop.contains("Git status unavailable"), "{desktop}");
    assert!(!desktop.contains("Loading Git status…"), "{desktop}");

    press(&mut screen, KeyCode::Char('r'));
    screen.take_page_request().unwrap();
    screen.page_loaded(Ok(page(catalogue(), 2, 0)), describe);
    assert!(
        screen.take_status_selection().is_some(),
        "a refresh follows the statuses again"
    );
}

#[test]
fn open_and_push_follow_the_known_status() {
    let mut screen = loaded(catalogue());
    assert!(matches!(
        press(&mut screen, KeyCode::Enter),
        ProjectsCommand::Open(_)
    ));
    assert!(matches!(
        press(&mut screen, KeyCode::Char('p')),
        ProjectsCommand::None
    ));
    assert!(
        screen.status.contains("nothing to push"),
        "{}",
        screen.status
    );
    screen.status_reported(tracking("APP", 0));
    assert!(matches!(
        press(&mut screen, KeyCode::Char('p')),
        ProjectsCommand::None
    ));
    screen.status_reported(tracking("APP", 3));
    assert!(
        matches!(press(&mut screen, KeyCode::Char('p')), ProjectsCommand::Push(project) if project.name.as_ref() == "example-app")
    );
    screen.status_reported(StatusReport::Queried {
        project_id: ProjectId::try_new("APP".to_owned()).unwrap(),
        result: Ok(ViewerProjectStatus {
            project_id: ProjectId::try_new("APP".to_owned()).unwrap(),
            status: RepositoryStatus::Absent,
            comparison_branch: "main".to_owned().try_into().unwrap(),
            branch_comparison: ViewerProjectBranchComparison::Upstream,
        }),
    });
    assert!(matches!(
        press(&mut screen, KeyCode::Enter),
        ProjectsCommand::None
    ));
    assert!(
        screen.status.contains("Repository not found"),
        "{}",
        screen.status
    );
}

#[test]
fn pausing_and_editing_send_the_selected_project() -> Result<(), &'static str> {
    let mut screen = loaded(catalogue());
    press(&mut screen, KeyCode::Char('j'));
    assert!(matches!(
        press(&mut screen, KeyCode::Char('z')),
        ProjectsCommand::SetStatus(request) if request.status == ProjectStatus::Active
    ));
    press(&mut screen, KeyCode::Char('e'));
    for code in [KeyCode::Backspace, KeyCode::Char('x')] {
        press(&mut screen, code);
    }
    let ProjectsCommand::Save(save) = press(&mut screen, KeyCode::Enter) else {
        return Err("expected the editor to save");
    };
    assert_eq!(save.name.as_ref(), "example-docs");
    screen.project_saved(Ok(()), &save.name, describe);
    assert_eq!(screen.status, "Saved example-docs");
    assert!(screen.take_page_request().is_some());
    Ok(())
}

#[test]
fn clicking_a_row_selects_it_and_clicking_it_again_opens_its_diff() {
    let mut screen = loaded(catalogue());
    screen_rows(&mut screen, 100, 20);
    let second = screen
        .targets
        .iter()
        .find(|(_, target)| *target == Target::Row(1))
        .map(|&(area, _)| area)
        .unwrap();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: second.x + 2,
        row: second.y,
        modifiers: KeyModifiers::NONE,
    };
    assert!(matches!(
        screen.mouse(click, None, ""),
        ProjectsCommand::None
    ));
    assert_eq!(
        screen.selected_project().unwrap().name.as_ref(),
        "example-docs"
    );
    assert!(matches!(
        screen.mouse(click, None, ""),
        ProjectsCommand::Open(_)
    ));
}
