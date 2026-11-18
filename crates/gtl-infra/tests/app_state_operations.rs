#![cfg(test)]

use std::path::{Path, PathBuf};

use gtl_application::{
    history::{
        get_recent_render::{self, GetRecentRender},
        list_recent_render_page::{self, ListRecentRenderPage},
        record_render::{self, RecordRender, RecordRenderError},
    },
    ports::Clock,
    recipes::{Recipe, RecipeLabelParts, RecipeOp, RecipeSource, RecipeTarget},
    viewer::{
        ViewerState,
        saved_tabs::{self, SavedViewerTab},
        work,
    },
};
use gtl_infra::{app_state::SqliteAppState, testing::TestRepository};
use gtl_models::{
    git::CommitCount,
    paths::{ProjectName, RepositoryRoot},
    projects::catalogue::ProjectStatusFilter,
    timestamps::MachineTimestamp,
};

#[derive(Clone)]
struct ClockTest;

impl Clock for ClockTest {
    fn now(&self) -> Result<MachineTimestamp, gtl_models::timestamps::TimestampError> {
        Ok(MachineTimestamp::try_from("2026-07-19T00:00:00Z").unwrap())
    }
}

fn repository_root(path: &Path) -> RepositoryRoot {
    RepositoryRoot::try_new(path.to_path_buf()).unwrap()
}

fn unpushed_diff_recipe() -> Recipe {
    Recipe {
        source: RecipeSource::LocalRepo {
            root: repository_root(Path::new("//fixture.invalid/repositories/repos/alpha")),
            op: RecipeOp::Diff {
                target: RecipeTarget::Unpushed { pinned: None },
            },
        },
        name: None,
    }
}

fn saved_tab(recipe: Recipe) -> SavedViewerTab {
    SavedViewerTab {
        history_id: None,
        comparison_name: None,
        label: gtl_models::recipes::RecipeLabel::Repository {
            repository: recipe.source_name(),
        },
        recipe,
        pinned: false,
        live: true,
        active: true,
    }
}

async fn save_tabs(state: &SqliteAppState, tabs: &[SavedViewerTab]) {
    saved_tabs::save(&mut state.connection().await.unwrap(), tabs)
        .await
        .unwrap();
}

async fn load_tabs(state: &SqliteAppState) -> Vec<SavedViewerTab> {
    saved_tabs::load(&mut state.connection().await.unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn public_operations_use_the_migrated_schema() {
    let directory = tempfile::tempdir().unwrap();
    let state = SqliteAppState::open_for_test(directory.path())
        .await
        .unwrap();

    let tabs = [saved_tab(unpushed_diff_recipe())];
    save_tabs(&state, &tabs).await;
    assert_eq!(load_tabs(&state).await, tabs);

    {
        let mut connection = state.connection().await.unwrap();
        record_render::execute(
            &RecordRender {
                comparison_name: None,
                recipe: unpushed_diff_recipe(),
                repo_name: ProjectName::try_from("alpha").unwrap(),
                range_label: "origin/main..HEAD".into(),
                label_parts: RecipeLabelParts::UnpushedCommits {
                    count: CommitCount::new(2),
                },
            },
            &mut connection,
            &ClockTest,
        )
        .await
        .unwrap();
    }
    let history = {
        let mut connection = state.connection().await.unwrap();
        list_recent_render_page::execute(&ListRecentRenderPage::default(), &mut connection)
            .await
            .unwrap()
    };
    assert_eq!(history.entries.len(), 1);
    let id = history.entries[0].id;
    let found = {
        let mut connection = state.connection().await.unwrap();
        get_recent_render::execute(&GetRecentRender { id }, &mut connection)
            .await
            .unwrap()
    };
    assert_eq!(
        found.unwrap().label_parts,
        RecipeLabelParts::UnpushedCommits {
            count: CommitCount::new(2),
        }
    );
}

#[tokio::test]
async fn second_process_style_connection_observes_committed_rows() {
    let directory = tempfile::tempdir().unwrap();
    let state_first = SqliteAppState::open_for_test(directory.path())
        .await
        .unwrap();
    let tabs = [saved_tab(unpushed_diff_recipe())];
    save_tabs(&state_first, &tabs).await;

    let state_second = SqliteAppState::open_for_test(directory.path())
        .await
        .unwrap();

    assert_eq!(load_tabs(&state_second).await, tabs);
}

#[tokio::test]
async fn prune_failure_rolls_back_the_render_insertion() {
    let directory = tempfile::tempdir().unwrap();
    let state = SqliteAppState::open_for_test(directory.path())
        .await
        .unwrap();
    sqlx::raw_sql(
            "INSERT INTO git_render_sources (id, kind, value, created_at)
             VALUES (1, 'directory', '//fixture.invalid/repositories/repos/fixture', '2026-07-18T00:00:00Z');
             WITH RECURSIVE render_number(value) AS (
               SELECT 1
               UNION ALL
               SELECT value + 1 FROM render_number WHERE value < 500
             )
             INSERT INTO git_recent_renders
               (source_id, operation_id, target_id, pinned_base, pinned_head,
                repo_name, range_label, rendered_at)
             SELECT 1, 1, 1, 'base-' || value, 'head-' || value,
                    'fixture', 'main..HEAD', '2026-07-18T00:00:00Z'
             FROM render_number;
             CREATE TRIGGER recent_renders_prune_abort
             BEFORE DELETE ON git_recent_renders
             BEGIN
               SELECT RAISE(ABORT, 'pruning blocked by test');
             END;",
    )
    .execute(&mut *state.connection().await.unwrap())
    .await
    .unwrap();

    let result = {
        let mut connection = state.connection().await.unwrap();
        record_render::execute(
            &RecordRender {
                comparison_name: None,
                recipe: unpushed_diff_recipe(),
                repo_name: ProjectName::try_from("alpha").unwrap(),
                range_label: "origin/main..HEAD".into(),
                label_parts: RecipeLabelParts::None,
            },
            &mut connection,
            &ClockTest,
        )
        .await
    };

    assert!(matches!(result, Err(RecordRenderError::Unexpected(_))));
    let mut connection = state.connection().await.unwrap();
    let render_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM git_recent_renders")
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    let failed_insertion_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM git_recent_renders WHERE repo_name = 'alpha'")
            .fetch_one(&mut *connection)
            .await
            .unwrap();

    assert_eq!(render_count, 500);
    assert_eq!(failed_insertion_count, 0);
}

#[tokio::test]
async fn project_comparisons_reopen_their_tab() -> anyhow::Result<()> {
    use gtl_application::{
        projects::open_viewer_project::{self, OpenProjectComparison},
        utils::{FixedClock, FixedUserSettingsStore},
    };
    use gtl_infra::git_client::HybridGitClient;
    use gtl_models::projects::ProjectRepository;
    use gtl_wire::viewer::projects::OpenViewerProject;

    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().canonicalize().unwrap();
    let repository = project_comparison_repository(home.join("alpha"));
    let path = repository.root();
    let repositories = vec![ProjectRepository {
        name: ProjectName::try_new("Alpha").unwrap(),
        path: path.clone(),
        remote: None,
    }];
    let state = SqliteAppState::open_for_test(directory.path())
        .await
        .unwrap();
    let viewer = ViewerState::new();
    let mut connection = state.connection().await.unwrap();
    let request = OpenViewerProject { path };
    let pending = open_viewer_project::execute(
        OpenProjectComparison {
            project: request.clone(),
            repositories: repositories.clone(),
        },
        &HybridGitClient,
        &viewer,
    )
    .unwrap();
    let id = pending.ticket().tab_id;
    let computed = work::compute_recipe(
        pending,
        &FixedUserSettingsStore::default(),
        &HybridGitClient,
        &gtl_application::utils::SavedExtensionFilters::default(),
        &gtl_application::utils::ProjectComparisons::default(),
        &gtl_application::utils::StoredDiffTexts::default(),
    );
    let work::RecipePublication::Published { history } =
        work::publish_recipe(&viewer, computed).unwrap()
    else {
        anyhow::bail!("valid comparison must publish");
    };
    record_render::execute(
        &history,
        &mut connection,
        &FixedClock::new("2026-09-06T10:00:00Z".try_into().unwrap()),
    )
    .await
    .unwrap();
    let repeated = open_viewer_project::execute(
        OpenProjectComparison {
            project: request,
            repositories,
        },
        &HybridGitClient,
        &viewer,
    )
    .unwrap();
    assert_eq!(repeated.ticket().tab_id, id);
    assert_viewer_project_status(&home, &mut connection).await?;
    Ok(())
}

async fn assert_viewer_project_status(
    home: &std::path::Path,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<()> {
    use gtl_application::projects::{get_viewer_project_status, list_viewer_projects};
    use gtl_infra::git_client::HybridGitClient;
    register_viewer_project(
        connection,
        "ALP",
        "Alpha",
        home.join("alpha").to_str().unwrap(),
    )
    .await?;
    let projects = list_viewer_projects::execute(
        &unscoped(gtl_wire::viewer::projects::ListViewerProjects::default()),
        connection,
    )
    .await?;
    let project = &projects.projects()[0];
    let status = get_viewer_project_status::execute(project.clone(), &HybridGitClient)?;
    assert!(matches!(
        &status.status,
        gtl_models::repository::status::RepositoryStatus::Present {
            head: gtl_models::repository::status::StatusHead::Branch {
                upstream: gtl_models::repository::status::StatusUpstream::Tracking { .. },
                ..
            },
            ..
        }
    ));
    Ok(())
}

/// Initializes a `feature` branch one commit ahead of the local `main` it tracks.
fn project_comparison_repository(path: PathBuf) -> TestRepository {
    let repository = TestRepository::init(path);
    repository.write("file.txt", "base\n");
    repository.commit_all("base");
    repository.git(&["checkout", "-qb", "feature"]);
    repository.git(&["branch", "--set-upstream-to=main"]);
    repository.write("new.txt", "new\n");
    repository.commit_all("feature");
    repository
}

fn unscoped(
    request: gtl_wire::viewer::projects::ListViewerProjects,
) -> gtl_application::projects::list_viewer_projects::ScopedViewerProjects {
    gtl_application::projects::list_viewer_projects::ScopedViewerProjects {
        request,
        scope: None,
    }
}

async fn register_viewer_project(
    connection: &mut sqlx::SqliteConnection,
    id: &str,
    name: &str,
    source: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO git_project_sources (source_kind, source_value) VALUES ('directory', ?1)",
    )
    .bind(source)
    .execute(&mut *connection)
    .await?;
    sqlx::query(
        "INSERT INTO git_projects (id, title, source_id) VALUES (?1, ?2, last_insert_rowid())",
    )
    .bind(id)
    .bind(name)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

#[tokio::test]
async fn viewer_projects_page_stored_sources_without_git_or_status_ordering() -> anyhow::Result<()>
{
    use gtl_application::projects::list_viewer_projects;
    use gtl_wire::viewer::projects::{
        ListViewerProjects, ViewerProjectsCursor, ViewerProjectsPageSize,
    };

    let directory = tempfile::tempdir()?;
    let state = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = state.connection().await?;
    for (id, name) in [("GAM", "Alpha"), ("BET", "Gamma"), ("ALP", "Beta")] {
        register_viewer_project(
            &mut connection,
            id,
            name,
            directory.path().join(id).to_str().unwrap(),
        )
        .await?;
    }
    let request = ListViewerProjects {
        sort: None,
        page_size: ViewerProjectsPageSize::try_new(2)?,
        cursor: ViewerProjectsCursor::First,
        status: ProjectStatusFilter::Active,
        scope: gtl_models::projects::scope::ProjectScopeFilter::All,
    };
    let page = list_viewer_projects::execute(&unscoped(request.clone()), &mut connection).await?;
    assert_eq!(
        page.projects()
            .iter()
            .map(|project| project.id.as_ref())
            .collect::<Vec<_>>(),
        ["ALP", "BET"]
    );
    assert_eq!(page.total(), 3);
    assert_eq!(page.count_before(), 0);
    let page = list_viewer_projects::execute(
        &unscoped(ListViewerProjects {
            cursor: ViewerProjectsCursor::After("BET".try_into()?),
            ..request
        }),
        &mut connection,
    )
    .await?;
    assert_eq!(page.projects()[0].id.as_ref(), "GAM");
    assert_eq!(page.count_before(), 2);
    assert!(!page.projects()[0].path.as_ref().exists());
    Ok(())
}

#[tokio::test]
async fn viewer_projects_page_only_the_scope_and_count_it_as_the_total() -> anyhow::Result<()> {
    use gtl_application::projects::list_viewer_projects::{self, ScopedViewerProjects};
    use gtl_models::{
        projects::{catalogue::ProjectId, scope::ProjectScope},
        settings::ProjectsSort,
    };
    use gtl_wire::viewer::projects::{
        ListViewerProjects, ViewerProjectsCursor, ViewerProjectsPageSize,
    };

    let directory = tempfile::tempdir()?;
    let state = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = state.connection().await?;
    for id in ["AAA", "BBB", "CCC", "DDD", "EEE"] {
        register_viewer_project(
            &mut connection,
            id,
            id,
            &format!("//fixture.invalid/repositories/repos/{id}"),
        )
        .await?;
    }
    let scope = ProjectScope::try_new(
        ["EEE", "BBB", "DDD", "ZZZ"]
            .into_iter()
            .map(ProjectId::try_new)
            .collect::<Result<_, _>>()?,
    )?;
    for sort in [None, Some(ProjectsSort::Name)] {
        for (cursor, expected, count_before) in [
            (ViewerProjectsCursor::First, &["BBB", "DDD"][..], 0),
            (ViewerProjectsCursor::After("DDD".try_into()?), &["EEE"], 2),
            (
                ViewerProjectsCursor::Before("EEE".try_into()?),
                &["BBB", "DDD"],
                0,
            ),
            (ViewerProjectsCursor::Last, &["EEE"], 2),
        ] {
            let page = list_viewer_projects::execute(
                &ScopedViewerProjects {
                    request: ListViewerProjects {
                        cursor,
                        page_size: ViewerProjectsPageSize::try_new(2)?,
                        sort,
                        status: ProjectStatusFilter::Active,
                        scope: gtl_models::projects::scope::ProjectScopeFilter::DefaultScope,
                    },
                    scope: Some(scope.clone()),
                },
                &mut connection,
            )
            .await?;
            assert_eq!(
                page.projects()
                    .iter()
                    .map(|project| project.id.as_ref())
                    .collect::<Vec<_>>(),
                expected,
                "{sort:?}"
            );
            assert_eq!((page.total(), page.count_before()), (3, count_before));
            assert!(page.scoped());
        }
    }
    let candidates = list_viewer_projects::status_refresh_candidates(
        ProjectStatusFilter::Active,
        Some(&scope),
        &mut connection,
    )
    .await?;
    assert_eq!(
        candidates
            .iter()
            .map(|project| project.id.as_ref())
            .collect::<Vec<_>>(),
        ["BBB", "DDD", "EEE"]
    );
    Ok(())
}

#[tokio::test]
async fn viewer_projects_select_paused_projects_by_status() -> anyhow::Result<()> {
    use gtl_application::projects::list_viewer_projects;
    use gtl_models::{projects::catalogue::ProjectStatus, settings::ProjectsSort};
    use gtl_wire::viewer::projects::{
        ListViewerProjects, ViewerProjectsCursor, ViewerProjectsPageSize,
    };

    let directory = tempfile::tempdir()?;
    let state = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = state.connection().await?;
    for id in ["ACT", "PAU", "UNM"] {
        register_viewer_project(
            &mut connection,
            id,
            id,
            &format!("//fixture.invalid/repositories/repos/{id}"),
        )
        .await?;
    }
    sqlx::query(
        "UPDATE git_projects SET paused_at = '2026-01-01T00:00:00.000Z' WHERE id IN ('PAU', 'UNM')",
    )
    .execute(&mut *connection)
    .await?;
    sqlx::query(
        "UPDATE git_projects SET unmanaged_at = '2026-01-01T00:00:00.000Z' WHERE id = 'UNM'",
    )
    .execute(&mut *connection)
    .await?;
    for sort in [None, Some(ProjectsSort::Changes)] {
        for (status, expected) in [
            (
                ProjectStatusFilter::Active,
                &[("ACT", ProjectStatus::Active)][..],
            ),
            (
                ProjectStatusFilter::Paused,
                &[("PAU", ProjectStatus::Paused)],
            ),
            (
                ProjectStatusFilter::All,
                &[
                    ("ACT", ProjectStatus::Active),
                    ("PAU", ProjectStatus::Paused),
                ],
            ),
        ] {
            let page = list_viewer_projects::execute(
                &unscoped(ListViewerProjects {
                    sort,
                    page_size: ViewerProjectsPageSize::try_new(10)?,
                    cursor: ViewerProjectsCursor::First,
                    status,
                    scope: gtl_models::projects::scope::ProjectScopeFilter::All,
                }),
                &mut connection,
            )
            .await?;
            assert_eq!(
                page.projects()
                    .iter()
                    .map(|project| (project.id.as_ref(), project.status))
                    .collect::<Vec<_>>(),
                expected,
                "{sort:?} {status:?}"
            );
            assert_eq!(page.total() as usize, expected.len());
            let candidates =
                list_viewer_projects::status_refresh_candidates(status, None, &mut connection)
                    .await?;
            assert_eq!(
                candidates
                    .iter()
                    .map(|project| project.id.as_ref())
                    .collect::<Vec<_>>(),
                expected.iter().map(|(id, _)| *id).collect::<Vec<_>>()
            );
        }
    }
    assert_eq!(
        list_viewer_projects::get_project(&"PAU".try_into()?, &mut connection)
            .await?
            .map(|project| project.status),
        Some(ProjectStatus::Paused)
    );
    assert!(
        list_viewer_projects::get_project(&"UNM".try_into()?, &mut connection)
            .await?
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_sorts_every_change_combination_before_project_pagination() -> anyhow::Result<()> {
    use ProjectsSort::{Branch, BranchDescending, Changes, ChangesAscending, Name, NameDescending};
    use ViewerProjectsCursor::{After, Before, First, Last};
    use gtl_application::projects::list_viewer_projects;
    use gtl_models::settings::ProjectsSort;
    use gtl_wire::viewer::projects::{
        ListViewerProjects, ViewerProjectsCursor, ViewerProjectsPageSize,
    };
    let directory = tempfile::tempdir()?;
    let state = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = state.connection().await?;
    register_project_status_combinations(&mut connection).await?;
    let mut assert_page =
        async |sort, cursor, expected: &[&str], count_before| -> anyhow::Result<()> {
            let request = ListViewerProjects {
                cursor,
                page_size: ViewerProjectsPageSize::try_new(3)?,
                sort: Some(sort),
                status: ProjectStatusFilter::Active,
                scope: gtl_models::projects::scope::ProjectScopeFilter::All,
            };
            let page =
                list_viewer_projects::execute(&unscoped(request.clone()), &mut connection).await?;
            assert_eq!(
                page.projects()
                    .iter()
                    .map(|project| project.id.as_ref())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!((page.total(), page.count_before()), (10, count_before));
            Ok(())
        };
    assert_page(Changes, First, &["HH", "GG", "FF"], 0).await?;
    assert_page(Changes, After("FF".try_into()?), &["II", "EE", "DD"], 3).await?;
    assert_page(Changes, Before("II".try_into()?), &["HH", "GG", "FF"], 0).await?;
    assert_page(Changes, Last, &["ZZ"], 9).await?;
    assert_page(Changes, Before("ZZ".try_into()?), &["CC", "BB", "AA"], 6).await?;
    assert_page(Name, First, &["II", "HH", "GG"], 0).await?;
    assert_page(Branch, First, &["AA", "II", "HH"], 0).await?;
    assert_page(ChangesAscending, First, &["AA", "BB", "CC"], 0).await?;
    assert_page(
        ChangesAscending,
        After("CC".try_into()?),
        &["DD", "EE", "II"],
        3,
    )
    .await?;
    assert_page(
        ChangesAscending,
        Before("DD".try_into()?),
        &["AA", "BB", "CC"],
        0,
    )
    .await?;
    assert_page(ChangesAscending, Last, &["ZZ"], 9).await?;
    assert_page(NameDescending, First, &["ZZ", "AA", "BB"], 0).await?;
    assert_page(
        NameDescending,
        After("BB".try_into()?),
        &["CC", "DD", "EE"],
        3,
    )
    .await?;
    assert_page(BranchDescending, First, &["II", "HH", "GG"], 0).await?;
    assert_page(BranchDescending, Last, &["ZZ"], 9).await?;
    let candidates = list_viewer_projects::status_refresh_candidates(
        ProjectStatusFilter::Active,
        None,
        &mut connection,
    )
    .await?;
    assert_eq!(
        candidates
            .iter()
            .map(|project| project.id.as_ref())
            .collect::<Vec<_>>(),
        ["ZZ"]
    );
    Ok(())
}

#[tokio::test]
async fn favorites_precede_every_secondary_sort_across_pages() -> anyhow::Result<()> {
    use gtl_application::projects::{list_viewer_projects, update_project_favorite};
    use gtl_models::settings::ProjectsSort;
    use gtl_wire::viewer::{
        FieldUpdate,
        projects::{
            ListViewerProjects, UpdateProjectFavorite, ViewerProjectsCursor, ViewerProjectsPageSize,
        },
    };

    let directory = tempfile::tempdir()?;
    let state = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = state.connection().await?;
    register_project_status_combinations(&mut connection).await?;
    for id in ["AA", "CC", "FF", "ZZ"] {
        update_project_favorite::execute(
            &UpdateProjectFavorite {
                project_id: id.try_into()?,
                favorite: FieldUpdate::Update(true),
            },
            &mut connection,
        )
        .await?;
    }
    for (sort, expected) in [
        (
            None,
            ["AA", "CC", "FF", "ZZ", "BB", "DD", "EE", "GG", "HH", "II"],
        ),
        (
            Some(ProjectsSort::Changes),
            ["FF", "CC", "AA", "ZZ", "HH", "GG", "II", "EE", "DD", "BB"],
        ),
        (
            Some(ProjectsSort::ChangesAscending),
            ["AA", "CC", "FF", "ZZ", "BB", "DD", "EE", "II", "GG", "HH"],
        ),
        (
            Some(ProjectsSort::Name),
            ["FF", "CC", "AA", "ZZ", "II", "HH", "GG", "EE", "DD", "BB"],
        ),
        (
            Some(ProjectsSort::NameDescending),
            ["ZZ", "AA", "CC", "FF", "BB", "DD", "EE", "GG", "HH", "II"],
        ),
        (
            Some(ProjectsSort::Branch),
            ["AA", "FF", "CC", "ZZ", "II", "HH", "GG", "EE", "DD", "BB"],
        ),
        (
            Some(ProjectsSort::BranchDescending),
            ["FF", "CC", "AA", "ZZ", "II", "HH", "GG", "EE", "DD", "BB"],
        ),
    ] {
        for (cursor, start, end) in [
            (ViewerProjectsCursor::First, 0, 3),
            (ViewerProjectsCursor::After(expected[2].try_into()?), 3, 6),
            (ViewerProjectsCursor::Before(expected[6].try_into()?), 3, 6),
            (ViewerProjectsCursor::Last, 9, 10),
        ] {
            let page = list_viewer_projects::execute(
                &unscoped(ListViewerProjects {
                    cursor,
                    page_size: ViewerProjectsPageSize::try_new(3)?,
                    sort,
                    status: ProjectStatusFilter::All,
                    scope: gtl_models::projects::scope::ProjectScopeFilter::All,
                }),
                &mut connection,
            )
            .await?;
            assert_eq!(
                page.projects()
                    .iter()
                    .map(|project| project.id.as_ref())
                    .collect::<Vec<_>>(),
                expected[start..end],
                "{sort:?}"
            );
            assert_eq!(
                (page.total(), page.count_before()),
                (10, u32::try_from(start)?)
            );
            assert_eq!(
                page.projects()
                    .iter()
                    .map(|project| (project.id.as_ref(), project.favorite))
                    .collect::<Vec<_>>(),
                page.projects()
                    .iter()
                    .map(|project| {
                        let id = project.id.as_ref();
                        (id, ["AA", "CC", "FF", "ZZ"].contains(&id))
                    })
                    .collect::<Vec<_>>()
            );
        }
    }
    Ok(())
}

async fn register_project_status_combinations(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<()> {
    use gtl_application::projects::{list_viewer_projects, status_index};
    use gtl_models::repository::{
        PathCount,
        status::{RepositoryStatus, StatusChanges, StatusHead, StatusUpstream},
    };
    use gtl_wire::viewer::projects::{ViewerProjectBranchComparison, ViewerProjectStatus};
    let cases = [
        ("AA", 0, 0, 0),
        ("BB", 0, 0, 1),
        ("CC", 0, 1, 0),
        ("DD", 0, 1, 1),
        ("EE", 2, 0, 0),
        ("FF", 1, 0, 1),
        ("GG", 1, 1, 0),
        ("HH", 1, 1, 1),
        ("II", 10, 0, 0),
    ];
    for (index, (id, ahead, tracked, untracked)) in cases.into_iter().enumerate() {
        register_viewer_project(
            connection,
            id,
            &format!("Project {:02}", 20 - index),
            &format!("//fixture.invalid/repositories/repos/{id}"),
        )
        .await?;
        let project = list_viewer_projects::get_project(&id.try_into()?, connection)
            .await?
            .unwrap();
        let status = ViewerProjectStatus {
            project_id: project.id.clone(),
            comparison_branch: project.comparison_branch.clone(),
            status: RepositoryStatus::Present {
                head: StatusHead::Branch {
                    name: if id == "AA" { "alpha" } else { "zulu" }.try_into()?,
                    upstream: StatusUpstream::Missing,
                },
                changes: StatusChanges::from_counts(
                    PathCount::new(tracked),
                    PathCount::new(untracked),
                ),
            },
            branch_comparison: ViewerProjectBranchComparison::Branch {
                commits_ahead: gtl_models::git::CommitCount::new(ahead),
            },
        };
        status_index::record(&project, Some(&status), connection).await?;
        status_index::record(&project, None, connection).await?;
    }
    register_viewer_project(
        connection,
        "ZZ",
        "Unavailable",
        "//fixture.invalid/repositories/repos/ZZ",
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn project_status_index_ignores_results_for_replaced_repositories() -> anyhow::Result<()> {
    use gtl_application::projects::{list_viewer_projects, status_index};

    let directory = tempfile::tempdir()?;
    let database = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = database.connection().await?;
    register_viewer_project(
        &mut connection,
        "AA",
        "Original",
        "//fixture.invalid/repositories/repos/original",
    )
    .await?;
    let replacement = sqlx::query(
        "INSERT INTO git_project_sources (source_kind, source_value) VALUES ('directory', '//fixture.invalid/repositories/repos/replacement')",
    )
    .execute(&mut *connection)
    .await?
    .last_insert_rowid();
    let original = list_viewer_projects::get_project(&"AA".try_into()?, &mut connection)
        .await?
        .unwrap();
    sqlx::query("UPDATE git_projects SET source_id = ?1 WHERE id = 'AA'")
        .bind(replacement)
        .execute(&mut *connection)
        .await?;
    status_index::record(&original, None, &mut connection).await?;
    let indexed: u32 = sqlx::query_scalar("SELECT count(*) FROM git_project_status_index")
        .fetch_one(&mut *connection)
        .await?;
    assert_eq!(indexed, 0);
    let current = list_viewer_projects::get_project(&"AA".try_into()?, &mut connection)
        .await?
        .unwrap();
    status_index::record(&current, None, &mut connection).await?;
    let indexed: u32 = sqlx::query_scalar("SELECT count(*) FROM git_project_status_index")
        .fetch_one(&mut *connection)
        .await?;
    assert_eq!(indexed, 1);
    Ok(())
}
