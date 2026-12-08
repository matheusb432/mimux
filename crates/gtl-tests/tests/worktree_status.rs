use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use assert_cmd::Command;
use predicates::str::contains;
use serde_json::Value;

use crate::common;

struct Fixture {
    directory: tempfile::TempDir,
    repository: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let repository = directory.path().join("repo");
        fs::create_dir(&repository)?;
        git(&repository, &["init", "--template=", "-b", "trunk"])?;
        git(&repository, &["config", "user.name", "Example"])?;
        git(
            &repository,
            &["config", "user.email", "example@example.invalid"],
        )?;
        git(&repository, &["config", "commit.gpgsign", "false"])?;
        fs::write(repository.join("base.txt"), "base\n")?;
        git(&repository, &["add", "."])?;
        git(&repository, &["commit", "-m", "base"])?;
        let fixture = Self {
            directory,
            repository,
        };
        for (name, count) in [
            ("alpha", 1),
            ("zulu", 3),
            ("behind", 0),
            ("dirty-staged", 0),
            ("dirty-unstaged", 0),
            ("dirty-untracked", 0),
        ] {
            let path = fixture.add_worktree(name, "trunk")?;
            for _ in 0..count {
                git(&path, &["commit", "--allow-empty", "-m", "feature"])?;
            }
        }
        fs::write(fixture.path("dirty-staged").join("base.txt"), "staged\n")?;
        git(&fixture.path("dirty-staged"), &["add", "."])?;
        fs::write(
            fixture.path("dirty-unstaged").join("base.txt"),
            "unstaged\n",
        )?;
        fs::write(fixture.path("dirty-untracked").join("new.txt"), "new\n")?;
        git(
            &fixture.repository,
            &["commit", "--allow-empty", "-m", "advance trunk"],
        )?;
        fixture.add_worktree("equal", "trunk")?;
        fixture.add_worktree("with space", "trunk")?;
        let detached = fixture.path("detached");
        git(
            &fixture.repository,
            &[
                "worktree",
                "add",
                "--detach",
                &detached.to_string_lossy(),
                "alpha",
            ],
        )?;
        fixture.add_worktree("unavailable", "trunk")?;
        fs::remove_dir_all(fixture.path("unavailable"))?;
        Ok(fixture)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn add_worktree(&self, name: &str, start: &str) -> Result<PathBuf> {
        let path = self.path(name);
        let branch = name.replace(' ', "-");
        git(
            &self.repository,
            &[
                "worktree",
                "add",
                "-b",
                &branch,
                &path.to_string_lossy(),
                start,
            ],
        )?;
        Ok(path)
    }
}

fn git(path: &Path, arguments: &[&str]) -> Result<()> {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["-c", "core.hooksPath=", "-c", "protocol.allow=never"])
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .timeout(Duration::from_secs(15))
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

fn command(path: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new(common::cli_binary());
    command
        .current_dir(path)
        .args(arguments)
        .env("NO_COLOR", "1")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .timeout(Duration::from_secs(20));
    command
}

fn status(path: &Path, arguments: &[&str]) -> Result<Value> {
    let output = command(path, arguments)
        .assert()
        .success()
        .stderr("")
        .get_output()
        .stdout
        .clone();
    Ok(serde_json::from_slice(&output)?)
}

fn names(statuses: &Value) -> Result<Vec<&str>> {
    statuses["Worktrees"]
        .as_array()
        .context("worktree status rows")?
        .iter()
        .map(|status| status["Name"].as_str().context("worktree name"))
        .collect()
}

fn row<'a>(statuses: &'a Value, name: &str) -> Result<&'a Value> {
    statuses["Worktrees"]
        .as_array()
        .context("worktree status rows")?
        .iter()
        .find(|status| status["Name"] == name)
        .with_context(|| format!("missing worktree {name}"))
}

#[test]
fn worktree_status_compares_with_the_primary_branch_and_upstreams() -> Result<()> {
    let fixture = Fixture::new()?;
    let _server = common::ServerHarness::start(None, None)?;
    let initial = assert_base_and_order(&fixture)?;
    assert_same_report_from_any_worktree(&fixture, &initial)?;
    assert_upstreams(&fixture, &initial)?;
    assert_project_comparison(&fixture)?;
    assert_bare_repository_without_comparison_branch(&fixture)?;
    assert_invalid_requests(&fixture)?;
    assert_warmed_status_mutations(&fixture)?;
    Ok(())
}

fn base(statuses: &Value, name: &str) -> Result<(Value, Value)> {
    let base = &row(statuses, name)?["Base"];
    anyhow::ensure!(base["State"] == "Counted", "{name} base: {base}");
    Ok((base["Ahead"].clone(), base["Behind"].clone()))
}

fn assert_base_and_order(fixture: &Fixture) -> Result<Value> {
    let report = status(&fixture.repository, &["s", "-w", "--json"])?;
    assert_eq!(report["Base"]["Kind"], "PrimaryBranch");
    assert_eq!(report["Base"]["Branch"], "trunk");
    assert_eq!(
        report["PrimaryComparison"],
        serde_json::json!({"State": "Unregistered"})
    );
    assert_eq!(
        names(&report)?,
        [
            "repo",
            "alpha",
            "behind",
            "detached",
            "dirty-staged",
            "dirty-unstaged",
            "dirty-untracked",
            "equal",
            "with space",
            "zulu",
            "unavailable",
        ]
    );
    for (name, ahead, behind) in [
        ("alpha", 1, 1),
        ("zulu", 3, 1),
        ("equal", 0, 0),
        ("behind", 0, 1),
        ("detached", 1, 1),
    ] {
        assert_eq!(base(&report, name)?, (ahead.into(), behind.into()));
    }
    for name in ["dirty-staged", "dirty-unstaged", "dirty-untracked"] {
        assert_eq!(row(&report, name)?["Dirty"], true);
        assert_eq!(base(&report, name)?, (0.into(), 1.into()));
    }
    assert_eq!(row(&report, "repo")?["Base"]["State"], "NoBase");
    assert_eq!(
        row(&report, "zulu")?["Upstream"],
        serde_json::json!({"State": "NoUpstream", "LocalOnly": 4})
    );
    assert_eq!(row(&report, "detached")?["Branch"], "detached");
    assert_eq!(row(&report, "unavailable")?["Base"]["State"], "Unavailable");
    assert_eq!(
        row(&report, "unavailable")?["Upstream"]["State"],
        "Unavailable"
    );
    assert!(row(&report, "unavailable")?["Dirty"].is_null());
    command(&fixture.repository, &["s", "-w", "--color", "never"])
        .assert()
        .success()
        .stderr("")
        .stdout(contains(
            "Base: trunk, checked out in repo; repo has no comparison branch\nBase ",
        ))
        .stdout(contains("[⇡1 ⇣1]"))
        .stdout(contains("[no upstream, 1 local!]"));
    command(&fixture.repository, &["s", "-w", "--color", "always"])
        .assert()
        .success()
        .stdout(contains("\u{1b}["));
    Ok(report)
}

fn assert_same_report_from_any_worktree(fixture: &Fixture, initial: &Value) -> Result<()> {
    let nested = fixture.path("alpha").join("nested");
    fs::create_dir(&nested)?;
    assert_eq!(&status(&nested, &["s", "-w", "--json"])?, initial);
    assert_eq!(
        &status(&fixture.path("detached"), &["s", "-w", "--json"])?,
        initial
    );
    git(&fixture.repository, &["checkout", "-q", "--detach"])?;
    let detached = status(&fixture.path("alpha"), &["s", "-w", "--json"])?;
    assert_eq!(detached["Base"]["Kind"], "PrimaryDetached");
    assert_eq!(base(&detached, "alpha")?, (1.into(), 1.into()));
    git(&fixture.repository, &["checkout", "-q", "trunk"])?;
    Ok(())
}

fn track(fixture: &Fixture, branch: &str) -> Result<()> {
    git(
        &fixture.repository,
        &["config", &format!("branch.{branch}.remote"), "origin"],
    )?;
    git(
        &fixture.repository,
        &[
            "config",
            &format!("branch.{branch}.merge"),
            &format!("refs/heads/{branch}"),
        ],
    )
}

fn assert_upstreams(fixture: &Fixture, initial: &Value) -> Result<()> {
    git(
        &fixture.repository,
        &[
            "remote",
            "add",
            "origin",
            &fixture.path("missing-remote").to_string_lossy(),
        ],
    )?;
    for (branch, tip) in [("trunk", "trunk"), ("alpha", "alpha~1")] {
        git(
            &fixture.repository,
            &["update-ref", &format!("refs/remotes/origin/{branch}"), tip],
        )?;
    }
    for branch in ["trunk", "alpha", "zulu"] {
        track(fixture, branch)?;
    }
    let tracked = status(&fixture.repository, &["s", "-w", "--json"])?;
    assert_eq!(
        row(&tracked, "repo")?["Upstream"],
        serde_json::json!({"State": "Tracked", "Name": "origin/trunk", "Ahead": 0, "Behind": 0})
    );
    assert_eq!(row(&tracked, "alpha")?["Upstream"]["Ahead"], 1);
    assert_eq!(
        row(&tracked, "zulu")?["Upstream"],
        serde_json::json!({"State": "Gone", "Name": "origin/zulu", "LocalOnly": 3})
    );
    assert_eq!(
        row(&tracked, "behind")?["Upstream"],
        serde_json::json!({"State": "NoUpstream", "LocalOnly": 0})
    );
    assert_eq!(
        names(&tracked)?,
        [
            "repo",
            "alpha",
            "detached",
            "zulu",
            "behind",
            "dirty-staged",
            "dirty-unstaged",
            "dirty-untracked",
            "equal",
            "unavailable",
            "with space",
        ]
    );
    for name in ["alpha", "zulu", "behind", "equal"] {
        assert_eq!(base(&tracked, name)?, base(initial, name)?);
    }
    command(&fixture.repository, &["s", "-w", "--color", "never"])
        .assert()
        .success()
        .stdout(contains("[gone, 3 local]"));

    git(
        &fixture.repository,
        &["update-ref", "refs/remotes/origin/trunk", "zulu"],
    )?;
    let moved = status(&fixture.repository, &["s", "-w", "--json"])?;
    assert_eq!(row(&moved, "repo")?["Upstream"]["Ahead"], 1);
    assert_eq!(row(&moved, "repo")?["Upstream"]["Behind"], 3);
    assert_eq!(row(&moved, "zulu")?["Upstream"]["LocalOnly"], 0);

    git(&fixture.repository, &["remote", "remove", "origin"])?;
    assert_eq!(
        &status(&fixture.repository, &["s", "-w", "--json"])?,
        initial
    );
    Ok(())
}

fn set_comparison(path: &Path, previous: &str, branch: &str) -> Result<()> {
    use gtl_wire::viewer::{FieldUpdate, projects::UpdateViewerProject};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut client = gtl_client::ViewerClient::connect_local().await?;
        client
            .update_project(UpdateViewerProject {
                path: gtl_models::paths::RepositoryRoot::try_new(path.into())?,
                comparison_branch: FieldUpdate::Update(branch.to_owned().try_into()?),
                expected_comparison_branch: previous.to_owned().try_into()?,
            })
            .await?;
        Ok(())
    })
}

fn assert_project_comparison(fixture: &Fixture) -> Result<()> {
    common::register_project("WT", "worktrees", &fixture.repository)?;
    let missing = status(&fixture.path("alpha"), &["s", "-w", "--json"])?;
    assert_eq!(
        missing["PrimaryComparison"],
        serde_json::json!({"State": "Missing", "Branch": "main"})
    );
    assert_eq!(row(&missing, "repo")?["Base"]["State"], "NoBase");
    assert_eq!(base(&missing, "alpha")?, (1.into(), 1.into()));
    command(&fixture.path("alpha"), &["s", "-w", "--color", "never"])
        .assert()
        .success()
        .stderr("")
        .stdout(contains(
            "Base: trunk, checked out in repo; repo's comparison branch main is missing\n",
        ));
    set_comparison(&fixture.repository, "main", "trunk")?;
    let primary = status(&fixture.repository, &["s", "-w", "--json"])?;
    assert_eq!(
        primary["PrimaryComparison"],
        serde_json::json!({"State": "Branch", "Branch": "trunk"})
    );
    assert_eq!(base(&primary, "repo")?, (0.into(), 0.into()));
    assert_eq!(
        status(&fixture.path("alpha"), &["s", "-w", "--json"])?,
        primary
    );
    common::register_project("LN", "linked", &fixture.path("alpha"))?;
    set_comparison(&fixture.path("alpha"), "main", "zulu")?;
    assert_eq!(
        status(&fixture.path("alpha"), &["s", "-w", "--json"])?,
        primary
    );
    Ok(())
}

fn assert_bare_repository_without_comparison_branch(fixture: &Fixture) -> Result<()> {
    let bare = fixture.path("bare.git");
    let linked = fixture.path("bare-linked");
    git(
        fixture.directory.path(),
        &[
            "init",
            "-q",
            "--bare",
            "--template=",
            &bare.to_string_lossy(),
        ],
    )?;
    git(
        &bare,
        &[
            "worktree",
            "add",
            "-q",
            "--orphan",
            "-b",
            "trunk",
            &linked.to_string_lossy(),
        ],
    )?;
    git(
        &linked,
        &[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ],
    )?;
    let report = status(&linked, &["s", "-w", "--json"])?;
    assert_eq!(
        report["Base"],
        serde_json::json!({"Kind": "MissingComparison", "Branch": "main"})
    );
    assert_eq!(names(&report)?, ["bare-linked"]);
    assert_eq!(row(&report, "bare-linked")?["Base"]["State"], "NoBase");
    Ok(())
}

fn assert_invalid_requests(fixture: &Fixture) -> Result<()> {
    for arguments in [
        &["s", "--all"][..],
        &["s", "-r", "-w"],
        &["s", "-w", "--all"],
    ] {
        command(&fixture.repository, arguments)
            .assert()
            .code(2)
            .stdout("");
    }
    command(fixture.directory.path(), &["s", "-w"])
        .assert()
        .code(3)
        .stdout("")
        .stderr(contains("not inside a Git repository"));
    let empty = fixture.path("empty");
    fs::create_dir(&empty)?;
    git(&empty, &["init", "--template=", "-b", "trunk"])?;
    command(&empty, &["s", "-w"])
        .assert()
        .code(3)
        .stdout("")
        .stderr(contains("no commits"));
    command(&fixture.repository, &["s", "--help"])
        .assert()
        .success()
        .stdout(contains("--worktree"));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime
        .block_on(async {
            let client = gtl_client::GtlClient::connect_local().await?;
            let result = client
                .get_worktree_statuses(gtl_wire::v1::GetWorktreeStatusesRequest {
                    repository_path: "relative".into(),
                })
                .await;
            let gtl_client::ClientError::Rpc(status) =
                result.err().context("relative path was accepted")?;
            assert_eq!(status.code(), tonic::Code::InvalidArgument);
            Ok::<_, anyhow::Error>(())
        })
        .context("validate worktree request")
}

fn assert_warmed_status_mutations(fixture: &Fixture) -> Result<()> {
    let arguments = &["s", "-w", "--json"];
    let path = fixture.add_worktree("cache-check", "trunk")?;
    let clean = status(&fixture.repository, arguments)?;
    assert_eq!(row(&clean, "cache-check")?["Dirty"], false);
    assert_eq!(base(&clean, "cache-check")?, (0.into(), 0.into()));

    fs::write(path.join("base.txt"), "edit\n")?;
    let edited = status(&fixture.repository, arguments)?;
    assert_eq!(row(&edited, "cache-check")?["Dirty"], true);
    git(&path, &["add", "base.txt"])?;
    let staged = status(&fixture.repository, arguments)?;
    assert_eq!(row(&staged, "cache-check")?["Dirty"], true);
    git(&path, &["reset", "--hard", "HEAD"])?;
    assert_eq!(status(&fixture.repository, arguments)?, clean);

    fs::write(path.join("new.txt"), "untracked\n")?;
    let untracked = status(&fixture.repository, arguments)?;
    assert_eq!(row(&untracked, "cache-check")?["Dirty"], true);
    fs::remove_file(path.join("new.txt"))?;
    assert_eq!(status(&fixture.repository, arguments)?, clean);

    git(&path, &["commit", "--allow-empty", "-m", "advance feature"])?;
    let advanced = status(&fixture.repository, arguments)?;
    assert_eq!(base(&advanced, "cache-check")?, (1.into(), 0.into()));
    git(&fixture.repository, &["pack-refs", "--all"])?;
    assert_eq!(status(&fixture.repository, arguments)?, advanced);
    git(
        &fixture.repository,
        &["commit", "--allow-empty", "-m", "advance base"],
    )?;
    let moved_base = status(&fixture.repository, arguments)?;
    assert_eq!(base(&moved_base, "cache-check")?, (1.into(), 1.into()));

    set_comparison(&fixture.repository, "trunk", "cache-check")?;
    let configured = status(&fixture.repository, arguments)?;
    assert_eq!(
        configured["PrimaryComparison"],
        serde_json::json!({"State": "Branch", "Branch": "cache-check"})
    );
    assert_eq!(base(&configured, "repo")?, (1.into(), 1.into()));
    assert_eq!(base(&configured, "cache-check")?, (1.into(), 1.into()));
    set_comparison(&fixture.repository, "cache-check", "trunk")?;
    assert_eq!(status(&fixture.repository, arguments)?, moved_base);

    let added = fixture.add_worktree("cache-added", "trunk")?;
    let with_added = status(&fixture.repository, arguments)?;
    assert_eq!(row(&with_added, "cache-added")?["Dirty"], false);
    git(
        &fixture.repository,
        &["worktree", "remove", &added.to_string_lossy()],
    )?;
    assert_eq!(status(&fixture.repository, arguments)?, moved_base);

    fs::remove_dir_all(&path)?;
    let missing = status(&fixture.repository, arguments)?;
    assert!(row(&missing, "cache-check")?["Dirty"].is_null());
    assert_eq!(
        row(&missing, "cache-check")?["Base"]["State"],
        "Unavailable"
    );
    git(&fixture.repository, &["worktree", "prune"])?;
    let pruned = status(&fixture.repository, arguments)?;
    assert!(!names(&pruned)?.contains(&"cache-check"));
    Ok(())
}
