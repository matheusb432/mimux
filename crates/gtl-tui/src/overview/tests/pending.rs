use std::path::{Path, PathBuf};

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
    settings::{DiffFilesSort, ProjectsSort},
};
use gtl_wire::{
    diff_target::DiffTarget,
    terminal_diff::{
        TerminalChanges, TerminalCheckout, TerminalCommits, TerminalDiff,
        overview::{
            ReadTerminalOverview, TerminalOverview, TerminalOverviewCommits, TerminalOverviewParts,
        },
    },
    viewer::{
        projects::{
            ViewerProject, ViewerProjectBranchComparison, ViewerProjectPage, ViewerProjectStatus,
            ViewerProjectsCursor,
        },
        push::CreateViewerPush,
    },
};
use ratatui::crossterm::event::KeyCode;
use unicode_width::UnicodeWidthStr as _;

use super::{
    Overview, OverviewCommand, TerminalWorkingTree, changes, commit, file, id, press, screen_rows,
};
use crate::{
    document::Document,
    overview::{
        ONLY_ONE_COMPARISON, SECTION_READ_RACES_MAX, SECTION_READS_MAX, SectionRead,
        pending::{
            LISTING_PAGES_MAX, ListedProject, ListingExtent, ListingRequest, ListingStep,
            ProjectListing, listing_step, project_source,
        },
        rows::{OverviewRow, RowKey},
        section::{SectionContent, SectionSource, SectionState},
    },
    push::PushLanding,
    views::View,
};

const ROOT: &str = "/fixture/repositories";

pub(crate) fn path(name: &str) -> PathBuf {
    Path::new(ROOT).join(name)
}

fn project(id: &str, name: &str, status: ProjectStatus) -> ViewerProject {
    ViewerProject {
        favorite: false,
        id: ProjectId::try_new(id.to_owned()).unwrap(),
        path: path(name).try_into().unwrap(),
        name: format!("{name} app").try_into().unwrap(),
        comparison_branch: "main".to_owned().try_into().unwrap(),
        status,
    }
}

/// A status `ahead` commits ahead of `main`, with a dirty working tree when `dirty`.
fn status(id: &str, ahead: u64, dirty: bool) -> ViewerProjectStatus {
    ViewerProjectStatus {
        project_id: ProjectId::try_new(id.to_owned()).unwrap(),
        status: RepositoryStatus::Present {
            head: StatusHead::Branch {
                name: "feature".to_owned().try_into().unwrap(),
                upstream: StatusUpstream::Missing,
            },
            changes: if dirty {
                StatusChanges::from_counts(PathCount::new(1), PathCount::new(0))
            } else {
                StatusChanges::Clean
            },
        },
        comparison_branch: "main".to_owned().try_into().unwrap(),
        branch_comparison: ViewerProjectBranchComparison::Branch {
            commits_ahead: CommitCount::new(ahead),
            compared_with: gtl_models::projects::comparison::ComparisonRef::Local(
                gtl_models::git::BranchName::main(),
            ),
        },
    }
}

fn pending_project(id: &str, name: &str) -> ListedProject {
    ListedProject {
        project: project(id, name, ProjectStatus::Active),
        status: Some(status(id, 1, false)),
    }
}

fn clean_project(id: &str, name: &str) -> ListedProject {
    ListedProject {
        project: project(id, name, ProjectStatus::Active),
        status: Some(status(id, 0, false)),
    }
}

fn listing(projects: Vec<ListedProject>) -> ProjectListing {
    ProjectListing {
        projects,
        extent: ListingExtent::Complete,
    }
}

/// `projects` as a listing that stopped at the page cap among `total` active projects.
fn cut_listing(projects: Vec<ListedProject>, total: u32) -> ProjectListing {
    ProjectListing {
        projects,
        extent: ListingExtent::Cut { total },
    }
}

/// Three pending projects, in the order a sort listed them, among clean ones.
pub(crate) fn three_pending() -> ProjectListing {
    listing(vec![
        pending_project("CC", "gamma"),
        clean_project("DD", "delta"),
        pending_project("AA", "alpha"),
        pending_project("BB", "beta"),
    ])
}

/// A repository's comparison at `root`, its commits seeded by `seeds`, newest first.
fn repository(root: &Path, seeds: &[char], dirty: bool) -> TerminalOverview {
    repository_counting(root, seeds, seeds.len() as u64, dirty)
}

/// A repository's comparison at `root` that counts `count` commits but lists only `seeds`'.
fn repository_counting(root: &Path, seeds: &[char], count: u64, dirty: bool) -> TerminalOverview {
    let commits = seeds
        .iter()
        .map(|&seed| {
            commit(
                seed,
                &format!("Work {seed}"),
                "",
                vec![file(&format!("src/{seed}.rs"), 2, 1)],
            )
        })
        .collect::<Vec<_>>();
    let files = seeds
        .iter()
        .map(|&seed| file(&format!("src/{seed}.rs"), 2, 1))
        .collect();
    TerminalOverview::try_new(TerminalOverviewParts {
        title: String::new(),
        notes: Vec::new(),
        checkout: Some(TerminalCheckout {
            repository: root.to_path_buf().try_into().unwrap(),
            branch: "feature".to_owned().try_into().unwrap(),
        }),
        commits: TerminalOverviewCommits::try_new(commits, CommitCount::new(count)).unwrap(),
        changes: changes(files, 0),
        working_tree: if dirty {
            TerminalWorkingTree::Dirty(changes(vec![file("notes.txt", 1, 0)], 0))
        } else {
            TerminalWorkingTree::Clean
        },
    })
    .unwrap()
}

pub(crate) fn answer(screen: &mut Overview, read: &SectionRead, overview: TerminalOverview) {
    let content = SectionContent::from_overview(overview, &read.source);
    screen.section_loaded(read, Ok(content));
}

fn directory(read: &SectionRead) -> PathBuf {
    read.source.working_directory().unwrap().to_path_buf()
}

/// Answers every read the Overview asks for, each project with commits seeded by its name's
/// first letter, until none is left.
fn read_all(screen: &mut Overview, overview: impl Fn(&Path) -> TerminalOverview) {
    for _ in 0..32 {
        let reads = std::iter::from_fn(|| screen.take_read_request()).collect::<Vec<_>>();
        if reads.is_empty() {
            return;
        }
        for read in reads {
            let content = overview(&directory(&read));
            answer(screen, &read, content);
        }
    }
    assert!(
        screen.take_read_request().is_none(),
        "the Overview kept asking for reads"
    );
}

pub(crate) fn seeded(root: &Path) -> TerminalOverview {
    let seed = match root.file_name().and_then(|name| name.to_str()) {
        Some("alpha") => 'a',
        Some("beta") => 'b',
        Some("gamma") => 'c',
        Some("delta") => 'd',
        _ => 'e',
    };
    repository(root, &[seed], false)
}

pub(crate) fn unpinned() -> Overview {
    Overview::pending(
        None,
        ProjectScopeFilter::DefaultScope,
        ProjectsSort::Changes,
        DiffFilesSort::Path,
    )
}

fn pinned_at(directory: &Path) -> Overview {
    Overview::pending(
        Some(project_source(directory)),
        ProjectScopeFilter::DefaultScope,
        ProjectsSort::Changes,
        DiffFilesSort::Path,
    )
}

fn names(screen: &Overview) -> Vec<String> {
    screen
        .sections
        .iter()
        .map(crate::overview::section::Section::name)
        .collect()
}

fn header(name: &str) -> RowKey {
    RowKey::Header(project_source(&path(name)))
}

/// Lists `projects` as the first listing and reads every section.
pub(crate) fn listed(mut screen: Overview, projects: ProjectListing) -> Overview {
    assert!(screen.take_listing_request().is_some());
    screen.listing_loaded(Ok(projects));
    read_all(&mut screen, seeded);
    screen
}

#[test]
fn listing_shows_active_pending_projects_in_the_listed_order() {
    let mut screen = unpinned();
    let request = screen.take_listing_request().unwrap();
    assert_eq!(
        request,
        ListingRequest {
            scope: ProjectScopeFilter::DefaultScope,
            sort: ProjectsSort::Changes,
        }
    );
    let page = request.page(ViewerProjectsCursor::First);
    assert_eq!(
        (page.status, page.sort, page.page_size.into_inner()),
        (
            ProjectStatusFilter::Active,
            Some(ProjectsSort::Changes),
            100
        )
    );
    assert!(screen.take_listing_request().is_none(), "listed once");

    let mut paused = pending_project("PP", "paused");
    paused.project.status = ProjectStatus::Paused;
    let absent = ListedProject {
        status: Some(ViewerProjectStatus {
            status: RepositoryStatus::Absent,
            ..status("XX", 3, true)
        }),
        ..pending_project("XX", "absent")
    };
    let unavailable = ListedProject {
        status: None,
        ..pending_project("UU", "unavailable")
    };
    let dirty = ListedProject {
        status: Some(status("DD", 0, true)),
        ..pending_project("DD", "dirty")
    };
    screen.listing_loaded(Ok(listing(vec![
        pending_project("ZZ", "zulu"),
        clean_project("CL", "clean"),
        paused,
        absent,
        unavailable,
        dirty,
        pending_project("AA", "alpha"),
    ])));
    assert_eq!(names(&screen), ["zulu app", "dirty app", "alpha app"]);
    assert_eq!(
        screen.row_key(),
        Some(header("zulu")),
        "the first section starts highlighted"
    );
}

#[test]
fn sections_load_progressively_four_at_a_time_in_a_fixed_order() {
    let mut screen = unpinned();
    screen.take_listing_request();
    let names_listed = ["alpha", "beta", "gamma", "delta", "echo", "foxtrot"];
    screen.listing_loaded(Ok(listing(
        names_listed
            .iter()
            .zip('A'..)
            .map(|(name, letter)| pending_project(&format!("P{letter}"), name))
            .collect(),
    )));
    let reads = std::iter::from_fn(|| screen.take_read_request()).collect::<Vec<_>>();
    assert_eq!(reads.len(), SECTION_READS_MAX);
    assert_eq!(
        reads.iter().map(directory).collect::<Vec<_>>(),
        names_listed[..4]
            .iter()
            .map(|name| path(name))
            .collect::<Vec<_>>()
    );
    let rendered = screen_rows(&mut screen, 120, 40).join("\n");
    assert!(rendered.contains("Loading…"), "{rendered}");

    answer(&mut screen, &reads[3], seeded(&path("delta")));
    answer(&mut screen, &reads[1], seeded(&path("beta")));
    let loaded = screen
        .sections
        .iter()
        .map(|section| matches!(section.state, SectionState::Loaded(_)))
        .collect::<Vec<_>>();
    assert_eq!(loaded, [false, true, false, true, false, false]);
    assert_eq!(
        names(&screen),
        names_listed.map(|name| format!("{name} app")),
        "completion order never moves sections"
    );
    let next = std::iter::from_fn(|| screen.take_read_request()).collect::<Vec<_>>();
    assert_eq!(
        next.iter().map(directory).collect::<Vec<_>>(),
        [path("echo"), path("foxtrot")],
        "two finished reads free two slots"
    );
    let failed = &reads[0];
    screen.section_loaded(failed, Err("alpha failed to read".into()));
    let rendered = screen_rows(&mut screen, 120, 40).join("\n");
    assert!(rendered.contains("alpha failed to read"), "{rendered}");
    assert!(rendered.contains("Work b"), "{rendered}");
}

#[test]
fn the_scope_toggle_lists_every_project_and_back() {
    let mut screen = listed(unpinned(), three_pending());
    assert!(matches!(
        press(&mut screen, KeyCode::Char('a')),
        OverviewCommand::ToggleScope
    ));
    screen.toggle_scope();
    assert_eq!(screen.status, "Listing every project");
    assert_eq!(
        screen.take_listing_request().map(|request| request.scope),
        Some(ProjectScopeFilter::All)
    );
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(
        rendered.contains("3 projects · 3 commits · all projects · ◌ listing"),
        "{rendered}"
    );
    let mut every = three_pending();
    every.projects.push(pending_project("EE", "echo"));
    screen.listing_loaded(Ok(every));
    assert_eq!(
        names(&screen),
        ["gamma app", "alpha app", "beta app", "echo app"]
    );
    screen.toggle_scope();
    assert_eq!(
        screen.take_listing_request().map(|request| request.scope),
        Some(ProjectScopeFilter::DefaultScope)
    );

    let mut single = super::loaded(super::pending());
    single.toggle_scope();
    assert_eq!(single.status, ONLY_ONE_COMPARISON);
    assert!(single.take_listing_request().is_none());
}

#[test]
fn the_launch_repository_is_pinned_first_and_not_listed_twice() {
    // At the repository root, the managed project is recognised by its path.
    let mut screen = pinned_at(&path("alpha"));
    let read = screen.take_read_request().unwrap();
    assert_eq!(directory(&read), path("alpha"));
    assert!(
        screen.take_read_request().is_none(),
        "only the pin waits to be read"
    );
    screen.take_listing_request();
    screen.listing_loaded(Ok(three_pending()));
    assert_eq!(
        names(&screen),
        ["alpha"],
        "listed projects wait for the pin's first read"
    );
    answer(&mut screen, &read, seeded(&path("alpha")));
    read_all(&mut screen, seeded);
    assert_eq!(names(&screen), ["alpha app", "gamma app", "beta app"]);
    assert_eq!(screen.row_key(), Some(header("alpha")));

    // Below the root, the reported repository root matches it.
    let below = path("beta").join("src");
    let mut screen = pinned_at(&below);
    screen.take_listing_request();
    screen.listing_loaded(Ok(three_pending()));
    read_all(&mut screen, |root| {
        if root == below {
            seeded(&path("beta"))
        } else {
            seeded(root)
        }
    });
    assert_eq!(names(&screen), ["beta app", "gamma app", "alpha app"]);
    assert_eq!(
        screen.sections[0].source,
        project_source(&below),
        "the pin keeps reading the launch directory"
    );

    // An unmanaged or clean repository is pinned all the same, named by its directory.
    let scratch = Path::new("/fixture/scratch/tool");
    let mut screen = listed(pinned_at(scratch), three_pending());
    let pin = screen.sections[0].source.clone();
    screen.refresh();
    let reads = std::iter::from_fn(|| screen.take_read_request()).collect::<Vec<_>>();
    for read in &reads {
        let content = if read.source == pin {
            repository(scratch, &[], false)
        } else {
            seeded(&directory(read))
        };
        answer(&mut screen, read, content);
    }
    assert_eq!(
        names(&screen),
        ["tool", "gamma app", "alpha app", "beta app"]
    );
    assert_eq!(
        &screen.rows[..2],
        [
            OverviewRow::Header { section: 0 },
            OverviewRow::Notice { section: 0 }
        ]
    );
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(rendered.contains("Nothing pending"), "{rendered}");
}

#[test]
fn a_launch_outside_any_repository_pins_nothing() {
    let mut screen = pinned_at(Path::new("/fixture/outside"));
    let read = screen.take_read_request().unwrap();
    screen.take_listing_request();
    screen.listing_loaded(Ok(three_pending()));
    let other = SectionRead {
        id: read.id + 1,
        source: project_source(&path("gamma")),
        comparison: project_source(&path("gamma")),
    };
    assert!(
        !screen.pin_outside_repository(&other),
        "only the pin's read drops it"
    );
    assert!(screen.pin_outside_repository(&read));
    read_all(&mut screen, seeded);
    assert_eq!(names(&screen), ["gamma app", "alpha app", "beta app"]);

    let mut empty = Overview::pending(
        None,
        ProjectScopeFilter::DefaultScope,
        ProjectsSort::Changes,
        DiffFilesSort::Path,
    );
    let rendered = screen_rows(&mut empty, 120, 30).join("\n");
    assert!(rendered.contains("Listing projects…"), "{rendered}");
    empty.take_listing_request();
    empty.listing_loaded(Ok(listing(vec![
        clean_project("AA", "alpha"),
        clean_project("BB", "beta"),
    ])));
    for (width, height) in [(120, 30), (45, 30)] {
        let rows = screen_rows(&mut empty, width, height);
        assert!(rows.iter().all(|row| row.width() == usize::from(width)));
        let rendered = rows.join("\n");
        assert!(rendered.contains(" PENDING "), "{rendered}");
        assert!(
            rendered.contains("Nothing pending in 2 projects"),
            "{rendered}"
        );
        assert!(rendered.contains("press P for"), "{rendered}");
    }
}

#[test]
fn opening_a_project_from_projects_pins_it_and_keeps_what_it_read() {
    let scratch = Path::new("/fixture/scratch/tool");
    let mut screen = listed(pinned_at(scratch), three_pending());
    assert_eq!(
        names(&screen),
        ["tool", "gamma app", "alpha app", "beta app"]
    );
    screen.pin(
        project_source(&path("beta")),
        Some("beta app".into()),
        ProjectScopeFilter::All,
        ProjectsSort::Name,
    );
    assert_eq!(
        names(&screen),
        ["beta app", "gamma app", "alpha app"],
        "the earlier pin had nothing listed to return to"
    );
    assert_eq!(screen.row_key(), Some(header("beta")));
    assert!(
        screen.take_read_request().is_none(),
        "a loaded section is not read again"
    );

    screen.pin(
        project_source(&path("delta")),
        Some("delta app".into()),
        ProjectScopeFilter::All,
        ProjectsSort::Name,
    );
    assert_eq!(names(&screen)[0], "delta app");
    assert_eq!(screen.row_key(), Some(header("delta")));
    let read = screen.take_read_request().unwrap();
    assert_eq!(directory(&read), path("delta"));
    answer(&mut screen, &read, repository(&path("delta"), &[], false));
    assert_eq!(
        names(&screen),
        ["delta app", "gamma app", "alpha app", "beta app"],
        "one pin at a time; the earlier one returns to its listed place"
    );

    let mut explicit = super::loaded(super::pending());
    explicit.pin(
        project_source(&path("gamma")),
        Some("gamma app".into()),
        ProjectScopeFilter::All,
        ProjectsSort::Name,
    );
    assert_eq!(names(&explicit), ["gamma app"]);
    assert_eq!(
        explicit.take_listing_request(),
        Some(ListingRequest {
            scope: ProjectScopeFilter::All,
            sort: ProjectsSort::Name,
        }),
        "an explicit comparison gives way to every pending project"
    );
}

#[test]
fn brackets_move_between_project_headers_and_wrap_around() {
    let mut screen = listed(unpinned(), three_pending());
    assert_eq!(screen.row_key(), Some(header("gamma")));
    press(&mut screen, KeyCode::Char('h'));
    press(&mut screen, KeyCode::Char(']'));
    assert_eq!(screen.row_key(), Some(header("alpha")));
    assert_eq!(screen.focus, crate::screen::Panel::Commits);
    press(&mut screen, KeyCode::Char('j'));
    assert_eq!(
        screen.row_key(),
        Some(RowKey::Commit(project_source(&path("alpha")), id('a')))
    );
    press(&mut screen, KeyCode::Char(']'));
    assert_eq!(screen.row_key(), Some(header("beta")));
    press(&mut screen, KeyCode::Char(']'));
    assert_eq!(
        screen.row_key(),
        Some(header("gamma")),
        "wraps past the last"
    );
    press(&mut screen, KeyCode::Char('['));
    assert_eq!(
        screen.row_key(),
        Some(header("beta")),
        "wraps before the first"
    );

    let mut single = super::loaded(super::pending());
    press(&mut single, KeyCode::Char(']'));
    assert_eq!(single.status, ONLY_ONE_COMPARISON);
    assert_eq!(single.row(), Some(OverviewRow::Header { section: 0 }));
}

#[test]
fn the_diff_steps_to_each_project_in_its_mode_and_the_highlight_follows() {
    let mut screen = listed(unpinned(), three_pending());
    let comparison =
        |name: &str| project_source(&path(name)).diff_request(TerminalChanges::Comparison);
    let opening = screen
        .project_diff(crate::motion::Direction::Forward, true)
        .unwrap();
    assert_eq!(
        (opening.request, opening.file.as_deref()),
        (comparison("alpha"), Some("src/a.rs"))
    );
    assert_eq!(screen.row_key(), Some(header("alpha")));
    let opening = screen
        .project_diff(crate::motion::Direction::Backward, false)
        .unwrap();
    assert_eq!((opening.request, opening.file), (comparison("gamma"), None));
    let opening = screen
        .project_diff(crate::motion::Direction::Backward, false)
        .unwrap();
    assert_eq!(
        opening.request,
        comparison("beta"),
        "wraps before the first"
    );
    assert_eq!(screen.row_key(), Some(header("beta")));

    let mut single = super::loaded(super::pending());
    assert_eq!(
        single
            .project_diff(crate::motion::Direction::Forward, true)
            .unwrap_err(),
        ONLY_ONE_COMPARISON
    );
}

#[test]
fn refresh_keeps_the_highlight_on_its_project_as_sections_come_and_go() {
    let mut screen = listed(unpinned(), three_pending());
    press(&mut screen, KeyCode::Char(']'));
    press(&mut screen, KeyCode::Char(']'));
    press(&mut screen, KeyCode::Char('j'));
    let beta_commit = Some(RowKey::Commit(project_source(&path("beta")), id('b')));
    assert_eq!(screen.row_key(), beta_commit);

    // gamma has nothing pending any more, so beta's commit moves up but stays highlighted.
    screen.refresh();
    assert!(screen.take_listing_request().is_some());
    screen.listing_loaded(Ok(listing(vec![
        clean_project("CC", "gamma"),
        pending_project("AA", "alpha"),
        pending_project("BB", "beta"),
    ])));
    read_all(&mut screen, seeded);
    assert_eq!(names(&screen), ["alpha app", "beta app"]);
    assert_eq!(screen.row_key(), beta_commit);

    // Beta's commit was pushed elsewhere, so its header takes the highlight.
    screen.refresh();
    screen.take_listing_request();
    screen.listing_loaded(Ok(three_pending()));
    read_all(&mut screen, |root| {
        if root == path("beta") {
            repository(root, &['f'], false)
        } else {
            seeded(root)
        }
    });
    assert_eq!(names(&screen), ["gamma app", "alpha app", "beta app"]);
    assert_eq!(screen.row_key(), Some(header("beta")));
}

#[test]
fn notice_and_more_commits_rows_keep_the_highlight_while_other_sections_load() {
    let mut screen = unpinned();
    screen.take_listing_request();
    screen.listing_loaded(Ok(three_pending()));
    let reads = std::iter::from_fn(|| screen.take_read_request()).collect::<Vec<_>>();
    let read_of = |name: &str| {
        reads
            .iter()
            .find(|read| directory(read) == path(name))
            .unwrap()
            .clone()
    };
    press(&mut screen, KeyCode::Char('j'));
    let gamma_loading = Some(RowKey::Notice(project_source(&path("gamma"))));
    assert_eq!(screen.row_key(), gamma_loading);
    answer(&mut screen, &read_of("beta"), seeded(&path("beta")));
    assert_eq!(
        screen.row_key(),
        gamma_loading,
        "beta's read lands elsewhere"
    );

    // Gamma lists one of its three commits, so its loading notice gives way to its header.
    answer(
        &mut screen,
        &read_of("gamma"),
        repository_counting(&path("gamma"), &['c'], 3, false),
    );
    assert_eq!(screen.row_key(), Some(header("gamma")));
    press(&mut screen, KeyCode::Char('j'));
    press(&mut screen, KeyCode::Char('j'));
    let gamma_more = Some(RowKey::MoreCommits(project_source(&path("gamma"))));
    assert_eq!(screen.row_key(), gamma_more);
    answer(&mut screen, &read_of("alpha"), seeded(&path("alpha")));
    assert_eq!(screen.row_key(), gamma_more, "alpha's read lands elsewhere");
}

pub(crate) fn landing(name: &str, seed: char) -> PushLanding {
    PushLanding {
        repository: path(name).try_into().unwrap(),
        commit: id(seed),
    }
}

/// The comparison an unpushed section keeps reading once its oldest listed commit, `oldest`,
/// has been pushed.
fn kept(name: &str, oldest: char) -> SectionSource {
    SectionSource::Repository(ReadTerminalOverview {
        working_directory: path(name),
        target: DiffTarget::Range(
            format!("{}^..HEAD", oldest.to_string().repeat(10))
                .parse()
                .unwrap(),
        ),
    })
}

#[test]
fn a_landed_push_keeps_its_commits_listed_and_marks_them_pushed() -> Result<(), &'static str> {
    let mut screen = listed(unpinned(), three_pending());
    press(&mut screen, KeyCode::Char(']'));
    press(&mut screen, KeyCode::Char('j'));
    let OverviewCommand::Push(CreateViewerPush::Terminal { checkout, commit }) =
        press(&mut screen, KeyCode::Char('p'))
    else {
        return Err("p pushes the highlighted commit");
    };
    screen.push_landed(&PushLanding {
        repository: checkout.repository,
        commit,
    });
    let read = screen.take_read_request().ok_or("alpha reads again")?;
    assert_eq!(read.source, project_source(&path("alpha")));
    assert_eq!(read.comparison, kept("alpha", 'a'));
    assert!(
        screen.take_read_request().is_none(),
        "only alpha reads again"
    );
    assert!(screen.take_listing_request().is_none(), "no listing either");
    answer(&mut screen, &read, seeded(&path("alpha")));
    assert_eq!(names(&screen), ["gamma app", "alpha app", "beta app"]);
    assert_eq!(
        screen.row_key(),
        Some(RowKey::Commit(project_source(&path("alpha")), id('a')))
    );
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    for expected in [
        "3 projects · 2 commits",
        "alpha app · feature · 0 commits · 1 pushed",
        "aaaaaaaaaa ✓ pushed",
    ] {
        assert!(rendered.contains(expected), "{expected}\n{rendered}");
    }
    assert!(!rendered.contains("Nothing pending"), "{rendered}");

    screen.refresh();
    let reads = std::iter::from_fn(|| screen.take_read_request()).collect::<Vec<_>>();
    assert!(
        reads
            .iter()
            .any(|read| read.comparison == kept("alpha", 'a')),
        "a refresh keeps reading the pushed commits"
    );
    Ok(())
}

#[test]
fn an_older_landing_keeps_the_newer_mark_and_the_first_kept_comparison() {
    let mut screen = listed(unpinned(), three_pending());
    let read = {
        screen.push_landed(&landing("alpha", 'a'));
        screen.take_read_request().unwrap()
    };
    answer(
        &mut screen,
        &read,
        repository(&path("alpha"), &['f', 'a'], false),
    );
    screen.push_landed(&landing("alpha", 'f'));
    let read = screen.take_read_request().unwrap();
    assert_eq!(read.comparison, kept("alpha", 'a'), "the first base stays");
    answer(
        &mut screen,
        &read,
        repository(&path("alpha"), &['f', 'a'], false),
    );
    screen.push_landed(&landing("alpha", 'a'));
    let alpha = &screen.sections[1];
    assert_eq!(alpha.pushed_tip(), Some(&id('f')));
    assert_eq!(alpha.pushed_commits(), 2);
}

#[test]
fn a_kept_comparison_gives_way_to_another_branch_or_a_failed_read() {
    let mut screen = listed(unpinned(), three_pending());
    screen.push_landed(&landing("alpha", 'a'));
    let read = screen.take_read_request().unwrap();
    let mut switched = seeded(&path("alpha")).into_parts();
    switched.checkout = Some(TerminalCheckout {
        repository: path("alpha").try_into().unwrap(),
        branch: "other".to_owned().try_into().unwrap(),
    });
    answer(
        &mut screen,
        &read,
        TerminalOverview::try_new(switched).unwrap(),
    );
    let read = screen.take_read_request().unwrap();
    assert_eq!(
        read.comparison,
        project_source(&path("alpha")),
        "another branch reads the unpushed comparison"
    );
    assert_eq!(screen.sections[1].pushed_tip(), Some(&id('a')));

    answer(&mut screen, &read, seeded(&path("alpha")));
    screen.push_landed(&landing("alpha", 'a'));
    let read = screen.take_read_request().unwrap();
    assert_eq!(read.comparison, kept("alpha", 'a'));
    screen.section_loaded(&read, Err("unknown revision".into()));
    let read = screen.take_read_request().unwrap();
    assert_eq!(read.comparison, project_source(&path("alpha")));
    assert!(
        screen.sections[1].content().is_some(),
        "the failed read leaves the shown content"
    );
}

#[test]
fn a_read_racing_a_commit_reads_the_kept_comparison_again_within_a_bound() {
    let mut screen = listed(unpinned(), three_pending());
    screen.push_landed(&landing("alpha", 'a'));
    for _ in 0..SECTION_READ_RACES_MAX {
        let read = screen.take_read_request().unwrap();
        assert_eq!(read.comparison, kept("alpha", 'a'));
        assert!(screen.read_raced_a_change(&read));
        assert_eq!(screen.sections[1].pushed_tip(), Some(&id('a')));
        assert!(
            screen.sections[1].content().is_some(),
            "the raced read leaves the shown content"
        );
    }
    let read = screen.take_read_request().unwrap();
    assert_eq!(read.comparison, kept("alpha", 'a'));
    assert!(
        !screen.read_raced_a_change(&read),
        "a change that never settles fails like any other read"
    );
    screen.section_loaded(&read, Err("state changed".into()));
    assert_eq!(
        screen.take_read_request().unwrap().comparison,
        project_source(&path("alpha"))
    );
}

#[test]
fn a_completed_read_restores_the_races_a_section_may_retry() {
    let mut screen = listed(unpinned(), three_pending());
    screen.push_landed(&landing("alpha", 'a'));
    for _ in 0..SECTION_READ_RACES_MAX {
        let read = screen.take_read_request().unwrap();
        assert!(screen.read_raced_a_change(&read));
    }
    let read = screen.take_read_request().unwrap();
    answer(&mut screen, &read, seeded(&path("alpha")));
    screen.refresh();
    let read = read_requests(&mut screen)
        .into_iter()
        .find(|read| read.comparison == kept("alpha", 'a'))
        .unwrap();
    assert!(screen.read_raced_a_change(&read));
}

/// Answers reads as a project the catalogue spells `alpha-link` reports them: its checkout's
/// resolved root is `alpha`.
fn through_link(directory: &Path) -> TerminalOverview {
    if directory == path("alpha-link") {
        repository(&path("alpha"), &['a'], false)
    } else {
        seeded(directory)
    }
}

/// `screen` once it lists `alpha-link` and `beta` and read each section.
fn listed_through_link(mut screen: Overview) -> Overview {
    assert!(screen.take_listing_request().is_some());
    screen.listing_loaded(Ok(listing(vec![
        pending_project("AL", "alpha-link"),
        pending_project("BB", "beta"),
    ])));
    read_all(&mut screen, through_link);
    screen
}

fn read_requests(screen: &mut Overview) -> Vec<SectionRead> {
    std::iter::from_fn(|| screen.take_read_request()).collect()
}

#[test]
fn a_landing_under_the_catalogue_path_rereads_a_section_reporting_the_resolved_root() {
    let mut screen = listed_through_link(unpinned());
    screen.push_landed(&landing("alpha-link", 'a'));
    let reads = read_requests(&mut screen);
    assert_eq!(
        reads.len(),
        1,
        "only the project's section reads: {reads:?}"
    );
    assert_eq!(reads[0].source, project_source(&path("alpha-link")));
    assert_eq!(reads[0].comparison, kept("alpha-link", 'a'));
    answer(&mut screen, &reads[0], through_link(&path("alpha-link")));
    let rendered = screen_rows(&mut screen, 120, 30).join("\n");
    assert!(rendered.contains("aaaaaaaaaa ✓ pushed"), "{rendered}");
}

#[test]
fn a_landing_under_the_catalogue_path_also_reaches_a_pin_at_the_resolved_root() {
    let mut screen = listed_through_link(pinned_at(&path("alpha")));
    assert_eq!(names(&screen), ["alpha", "alpha-link app", "beta app"]);
    screen.push_landed(&landing("alpha-link", 'a'));
    let sources = read_requests(&mut screen)
        .into_iter()
        .map(|read| read.source)
        .collect::<Vec<_>>();
    assert_eq!(
        sources,
        [
            project_source(&path("alpha")),
            project_source(&path("alpha-link"))
        ]
    );
}

#[test]
fn a_landing_on_a_checkout_leaves_its_linked_worktree_section_alone() {
    let mut screen = listed(
        unpinned(),
        listing(vec![
            pending_project("AA", "alpha"),
            pending_project("AW", "alpha-worktree"),
        ]),
    );
    screen.push_landed(&landing("alpha", 'a'));
    let reads = read_requests(&mut screen);
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert_eq!(reads[0].source, project_source(&path("alpha")));
    answer(&mut screen, &reads[0], seeded(&path("alpha")));

    screen.push_landed(&landing("alpha-worktree", 'e'));
    let reads = read_requests(&mut screen);
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert_eq!(reads[0].source, project_source(&path("alpha-worktree")));
    assert_eq!(
        screen.sections[0].pushed_tip(),
        Some(&id('a')),
        "the worktree's landing leaves the checkout's mark"
    );
    assert_eq!(screen.sections[1].pushed_tip(), Some(&id('e')));
}

#[test]
fn a_landing_rereads_a_section_whose_read_had_not_finished_or_failed() {
    let mut screen = unpinned();
    assert!(screen.take_listing_request().is_some());
    screen.listing_loaded(Ok(listing(vec![
        pending_project("AA", "alpha"),
        pending_project("BB", "beta"),
    ])));
    let alpha = screen.take_read_request().unwrap();
    let beta = screen.take_read_request().unwrap();
    assert_eq!(alpha.source, project_source(&path("alpha")));

    screen.push_landed(&landing("alpha", 'a'));
    assert!(
        screen.take_read_request().is_none(),
        "a section runs one read at a time"
    );
    answer(&mut screen, &alpha, seeded(&path("alpha")));
    let alpha = screen.take_read_request().unwrap();
    assert_eq!(alpha.comparison, project_source(&path("alpha")));

    screen.section_loaded(&beta, Err("unavailable".into()));
    screen.push_landed(&landing("beta", 'b'));
    let beta = screen.take_read_request().unwrap();
    assert_eq!(beta.source, project_source(&path("beta")));
}

#[test]
fn a_landing_without_a_matching_section_reads_nothing() {
    let mut screen = unpinned();
    assert!(screen.take_listing_request().is_some());
    screen.push_landed(&landing("alpha", 'a'));
    assert!(
        screen.take_read_request().is_none(),
        "the Overview listed nothing yet"
    );
    assert!(screen.take_listing_request().is_none());
    screen.listing_loaded(Ok(three_pending()));
    assert_eq!(
        read_requests(&mut screen)[1].comparison,
        project_source(&path("alpha")),
        "a section listed after the landing reads its unpushed comparison"
    );

    let mut screen = listed(unpinned(), three_pending());
    screen.push_landed(&landing("delta", 'd'));
    assert!(
        read_requests(&mut screen).is_empty(),
        "delta has no section"
    );
    assert!(screen.take_listing_request().is_none());
}

#[test]
fn a_listing_reads_the_next_page_until_its_scope_ends_or_the_page_cap() {
    let page = |count_before, total| {
        let projects = vec![
            project("AA", "alpha", ProjectStatus::Active),
            project("BB", "beta", ProjectStatus::Active),
        ];
        ViewerProjectPage::try_new(projects, total, count_before).unwrap()
    };
    let after_beta = ListingStep::Read(ViewerProjectsCursor::After(
        ProjectId::try_new("BB".to_owned()).unwrap(),
    ));
    assert_eq!(listing_step(&page(0, 5), 1), after_beta);
    assert_eq!(listing_step(&page(0, 5), LISTING_PAGES_MAX - 1), after_beta);
    assert_eq!(
        listing_step(&page(0, 5), LISTING_PAGES_MAX),
        ListingStep::Stop(ListingExtent::Cut { total: 5 })
    );
    assert_eq!(
        listing_step(&page(3, 5), LISTING_PAGES_MAX),
        ListingStep::Stop(ListingExtent::Complete),
        "the last page completes the listing even at the cap"
    );
    assert_eq!(
        listing_step(&page(3, 5), 1),
        ListingStep::Stop(ListingExtent::Complete)
    );
    let empty = ViewerProjectPage::try_new(Vec::new(), 5, 3).unwrap();
    assert_eq!(
        listing_step(&empty, 1),
        ListingStep::Stop(ListingExtent::Complete)
    );
}

#[test]
fn a_listing_cut_at_the_page_cap_says_how_many_projects_it_listed() {
    let mut cut = listed(unpinned(), cut_listing(three_pending().projects, 1500));
    let rendered = screen_rows(&mut cut, 140, 30).join("\n");
    assert!(
        rendered.contains("3 projects · 3 commits · default scope · listed 4 of 1500"),
        "{rendered}"
    );
    let mut complete = listed(unpinned(), three_pending());
    let rendered = screen_rows(&mut complete, 140, 30).join("\n");
    assert!(
        rendered.contains("3 projects · 3 commits · default scope"),
        "{rendered}"
    );
    assert!(!rendered.contains("listed "), "{rendered}");

    let clean = vec![clean_project("AA", "alpha"), clean_project("BB", "beta")];
    let mut empty = listed(unpinned(), cut_listing(clean, 1500));
    let rendered = screen_rows(&mut empty, 140, 30).join("\n");
    assert!(
        rendered.contains("Nothing pending in the first 2 of 1500 projects; press P for Projects"),
        "{rendered}"
    );
}

#[test]
fn the_pending_header_and_toolbar_fit_desktop_and_phone_widths() {
    let mut screen = listed(unpinned(), three_pending());
    let desktop = screen_rows(&mut screen, 140, 30).join("\n");
    for expected in [
        " PENDING ",
        "3 projects · 3 commits · default scope",
        "gamma app · feature · 1 commit · +2 −1",
        "Enter Diff",
        "D All diffs",
        "[ ] Project",
        "p Push",
        "r Refresh",
        "P Projects",
        "? Help",
        "q Quit",
    ] {
        assert!(desktop.contains(expected), "{expected}\n{desktop}");
    }
    let phone = screen_rows(&mut screen, 45, 30);
    assert!(phone.iter().all(|row| row.width() == 45));
    let phone = phone.join("\n");
    assert!(phone.contains("3 projects · 3 commits"), "{phone}");
    assert!(phone.contains("Project ›"), "{phone}");
    assert!(phone.contains("alpha app"), "{phone}");
}

fn app() -> crate::app::App {
    crate::app::App::new(
        crate::backend::UserSettingsRead::Valid(Box::new(crate::tests::user_settings())),
        crate::Launch::Pending { pinned: None },
        ProjectScopeFilter::DefaultScope,
        crate::Presentation {
            describe_failure: |error| error.to_string(),
            push_confirmation: |_| crate::Confirmation {
                heading: String::new(),
                details: Vec::new(),
                question: String::new(),
            },
        },
        true,
    )
}

#[test]
fn brackets_in_a_diff_open_the_adjacent_projects_diff_in_the_same_mode() {
    use ratatui::crossterm::event::{Event, KeyEvent, KeyModifiers};

    use crate::{
        app::AppCommand, input::Action, motion::Direction, overview::DiffOpening, views::View,
    };

    let mut app = app();
    app.overview = listed(unpinned(), three_pending());
    let comparison =
        |name: &str| project_source(&path(name)).diff_request(TerminalChanges::Comparison);
    app.open_diff(DiffOpening {
        request: comparison("gamma"),
        file: Some("src/c.rs".into()),
        section: project_source(&path("gamma")),
    });
    let (command, _) = app.handle(&Event::Key(KeyEvent::new(
        KeyCode::Char(']'),
        KeyModifiers::NONE,
    )));
    assert!(matches!(
        command,
        AppCommand::Diff(Action::Project(Direction::Forward))
    ));
    assert!(app.open_project_diff(Direction::Forward));
    let diff = app.diff.as_ref().unwrap();
    assert_eq!(diff.request, comparison("alpha"));
    assert!(diff.pager.shows_one_file(), "one-file mode stays one file");
    assert_eq!(app.views.top(), View::Diff);
    assert_eq!(app.overview.row_key(), Some(header("alpha")));

    app.open_diff(DiffOpening {
        request: comparison("alpha"),
        file: None,
        section: project_source(&path("alpha")),
    });
    assert!(app.open_project_diff(Direction::Backward));
    assert!(app.open_project_diff(Direction::Backward));
    let diff = app.diff.as_ref().unwrap();
    assert_eq!(diff.request, comparison("beta"), "wraps before the first");
    assert!(!diff.pager.shows_one_file(), "every file stays every file");
    app.handle(&Event::Key(KeyEvent::new(
        KeyCode::Char('q'),
        KeyModifiers::NONE,
    )));
    assert_eq!(app.views.top(), View::Overview);
    assert_eq!(app.overview.row_key(), Some(header("beta")));
}

/// Loads alpha's comparison into the open diff, showing commit `a`.
fn load_alpha_diff(app: &mut crate::app::App) {
    let commits = TerminalCommits::try_new(
        vec![commit('a', "Work a", "", Vec::new()).into_parts().0],
        TerminalChanges::Commit(id('a')),
    )
    .unwrap();
    let diff = TerminalDiff::try_new(
        "alpha · feature · 1 unpushed commit(s)".into(),
        Vec::new(),
        Some(TerminalCheckout {
            repository: path("alpha").try_into().unwrap(),
            branch: "feature".to_owned().try_into().unwrap(),
        }),
        commits,
        Vec::new(),
    )
    .unwrap();
    if let Some(slot) = &mut app.diff {
        slot.pager.replace(Document::from(diff));
    }
}

#[test]
fn a_landed_push_keeps_the_open_diff_and_its_rereads_on_the_pushed_commits()
-> Result<(), &'static str> {
    let mut app = app();
    app.overview = listed(unpinned(), three_pending());
    press(&mut app.overview, KeyCode::Char(']'));
    press(&mut app.overview, KeyCode::Char('j'));
    let OverviewCommand::OpenDiff(opening) = press(&mut app.overview, KeyCode::Char('D')) else {
        return Err("D opens the commit's diff");
    };
    assert_eq!(opening.section, project_source(&path("alpha")));
    app.open_diff(opening);
    load_alpha_diff(&mut app);
    app.push_landed(&landing("alpha", 'a'));
    let diff = app.diff.as_ref().ok_or("the diff stays open")?;
    assert_eq!(diff.pager.pushed_label().as_deref(), Some(" ✓ pushed"));
    assert_eq!(
        diff.request,
        kept("alpha", 'a').diff_request(TerminalChanges::Commit(id('a'))),
        "refreshing the diff reads the pushed commit"
    );
    let read = app
        .overview
        .take_read_request()
        .ok_or("alpha reads again")?;
    assert_eq!(read.comparison, kept("alpha", 'a'));
    assert!(
        app.overview.take_read_request().is_none(),
        "only alpha reads again"
    );
    answer(&mut app.overview, &read, seeded(&path("alpha")));

    app.show(View::Overview);
    let OverviewCommand::OpenDiff(opening) = press(&mut app.overview, KeyCode::Char('D')) else {
        return Err("D opens the pushed commit's diff again");
    };
    assert_eq!(
        opening.request,
        kept("alpha", 'a').diff_request(TerminalChanges::Commit(id('a')))
    );
    app.open_diff(opening);
    load_alpha_diff(&mut app);
    let diff = app.diff.as_ref().ok_or("the diff opens")?;
    assert_eq!(diff.pager.pushed_label().as_deref(), Some(" ✓ pushed"));
    Ok(())
}

#[test]
fn a_landing_under_the_catalogue_path_marks_the_open_diff_of_the_resolved_root()
-> Result<(), &'static str> {
    use crate::overview::DiffOpening;

    let mut app = app();
    app.overview = listed_through_link(unpinned());
    let section = project_source(&path("alpha-link"));
    app.open_diff(DiffOpening {
        request: section.diff_request(TerminalChanges::Comparison),
        file: None,
        section,
    });
    load_alpha_diff(&mut app);
    app.push_landed(&landing("alpha-link", 'a'));
    let diff = app.diff.as_ref().ok_or("the diff stays open")?;
    assert_eq!(diff.pager.pushed_label().as_deref(), Some(" ✓ pushed"));
    assert_eq!(
        diff.request,
        kept("alpha-link", 'a').diff_request(TerminalChanges::Comparison),
        "refreshing the diff reads the pushed commits"
    );
    Ok(())
}

#[test]
fn enter_in_projects_shows_the_overview_with_that_project_pinned() {
    let mut app = app();
    app.overview = listed(unpinned(), three_pending());
    app.show(crate::views::View::Projects);
    app.pin_project(&project("BB", "beta", ProjectStatus::Active));
    assert_eq!(app.views.top(), crate::views::View::Overview);
    assert_eq!(names(&app.overview), ["beta app", "gamma app", "alpha app"]);
    assert_eq!(app.overview.row_key(), Some(header("beta")));
}
