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
fn worktree_status_uses_local_history_filters_and_alphabetical_groups() -> Result<()> {
    let fixture = Fixture::new()?;
    let _server = common::ServerHarness::start(None, None)?;
    assert_default_and_all(&fixture)?;
    assert_current_branch_fallback(&fixture)?;
    assert_remote_independence(&fixture)?;
    assert_project_comparison(&fixture)?;
    assert_invalid_requests(&fixture)?;
    assert_warmed_status_mutations(&fixture)?;
    Ok(())
}

fn assert_default_and_all(fixture: &Fixture) -> Result<()> {
    let report = status(&fixture.repository, &["s", "-w", "--json"])?;
    assert_eq!(report["Comparison"], "trunk");
    assert_eq!(
        names(&report)?,
        [
            "alpha",
            "detached",
            "zulu",
            "dirty-staged",
            "dirty-unstaged",
            "dirty-untracked",
            "equal",
            "repo",
            "unavailable",
            "with space"
        ]
    );
    for (name, ahead, behind) in [("alpha", 1, 1), ("zulu", 3, 1), ("equal", 0, 0)] {
        assert_eq!(row(&report, name)?["Ahead"], ahead);
        assert_eq!(row(&report, name)?["Behind"], behind);
    }
    for name in ["dirty-staged", "dirty-unstaged", "dirty-untracked"] {
        assert_eq!(row(&report, name)?["Dirty"], true);
        assert_eq!(row(&report, name)?["Ahead"], 0);
        assert_eq!(row(&report, name)?["Behind"], 1);
    }
    assert_eq!(row(&report, "detached")?["Branch"], "detached");
    assert!(row(&report, "unavailable")?["Ahead"].is_null());
    assert!(row(&report, "unavailable")?["Dirty"].is_null());
    let all = status(
        &fixture.repository,
        &["status", "--worktree", "--all", "--json"],
    )?;
    assert_eq!(
        names(&all)?,
        [
            "alpha",
            "detached",
            "zulu",
            "behind",
            "dirty-staged",
            "dirty-unstaged",
            "dirty-untracked",
            "equal",
            "repo",
            "unavailable",
            "with space"
        ]
    );
    assert_eq!(row(&all, "behind")?["Ahead"], 0);
    assert_eq!(row(&all, "behind")?["Behind"], 1);
    command(&fixture.repository, &["s", "-w", "--color", "never"])
        .assert()
        .success()
        .stderr("")
        .stdout(contains(
            "Compared with local trunk\n[⇡1 ⇣1]  alpha alpha\n",
        ))
        .stdout(contains("[⇣1!]  dirty-staged dirty-staged"));
    command(&fixture.repository, &["s", "-w", "--color", "always"])
        .assert()
        .success()
        .stdout(contains("\u{1b}["));
    Ok(())
}

fn assert_current_branch_fallback(fixture: &Fixture) -> Result<()> {
    let nested = fixture.path("alpha").join("nested");
    fs::create_dir(&nested)?;
    let report = status(&nested, &["s", "-w", "--json"])?;
    assert_eq!(report["Comparison"], "alpha");
    assert_eq!(row(&report, "alpha")?["Ahead"], 0);
    assert_eq!(row(&report, "repo")?["Ahead"], 1);
    assert_eq!(row(&report, "repo")?["Behind"], 1);
    let detached = status(&fixture.path("detached"), &["s", "-w", "--json"])?;
    assert_eq!(detached["Comparison"], "HEAD");
    assert_eq!(row(&detached, "detached")?["Ahead"], 0);
    Ok(())
}

fn assert_remote_independence(fixture: &Fixture) -> Result<()> {
    let expected = status(&fixture.repository, &["s", "-w", "--json"])?;
    git(
        &fixture.repository,
        &[
            "remote",
            "add",
            "origin",
            &fixture.path("missing-remote").to_string_lossy(),
        ],
    )?;
    for branch in ["trunk", "alpha", "zulu"] {
        git(
            &fixture.repository,
            &[
                "update-ref",
                &format!("refs/remotes/origin/{branch}"),
                branch,
            ],
        )?;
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
        )?;
    }
    assert_eq!(
        status(&fixture.path("alpha"), &["s", "--json"])?[0]["Ahead"],
        0
    );
    assert_eq!(
        status(&fixture.repository, &["s", "-w", "--json"])?,
        expected
    );
    git(
        &fixture.repository,
        &["update-ref", "refs/remotes/origin/trunk", "zulu"],
    )?;
    git(
        &fixture.repository,
        &["update-ref", "-d", "refs/remotes/origin/alpha"],
    )?;
    assert_eq!(
        status(&fixture.repository, &["s", "-w", "--json"])?,
        expected
    );
    git(&fixture.repository, &["remote", "remove", "origin"])?;
    assert_eq!(
        status(&fixture.repository, &["s", "-w", "--json"])?,
        expected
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
    command(&fixture.path("alpha"), &["s", "-w"])
        .assert()
        .code(3)
        .stdout("")
        .stderr(contains("main"));
    set_comparison(&fixture.repository, "main", "trunk")?;
    let primary = status(&fixture.repository, &["s", "-w", "--json"])?;
    let linked = status(&fixture.path("alpha"), &["s", "-w", "--json"])?;
    assert_eq!(linked, primary);
    assert_eq!(linked["Comparison"], "trunk");
    common::register_project("LN", "linked", &fixture.path("alpha"))?;
    set_comparison(&fixture.path("alpha"), "main", "zulu")?;
    let separate = status(&fixture.path("alpha"), &["s", "-w", "--json"])?;
    assert_eq!(separate["Comparison"], "zulu");
    assert_eq!(row(&separate, "zulu")?["Ahead"], 0);
    assert_eq!(
        status(&fixture.repository, &["s", "-w", "--json"])?,
        primary
    );
    Ok(())
}

fn assert_invalid_requests(fixture: &Fixture) -> Result<()> {
    for arguments in [&["s", "--all"][..], &["s", "-r", "-w"]] {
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
        .stdout(contains("--worktree"))
        .stdout(contains("--all"));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime
        .block_on(async {
            let client = gtl_client::GtlClient::connect_local().await?;
            let result = client
                .get_worktree_statuses(gtl_wire::v1::GetWorktreeStatusesRequest {
                    repository_path: "relative".into(),
                    include_inactive: false,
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
    let arguments = &["s", "-w", "--all", "--json"];
    let path = fixture.add_worktree("cache-check", "trunk")?;
    let clean = status(&fixture.repository, arguments)?;
    assert_eq!(row(&clean, "cache-check")?["Dirty"], false);
    assert_eq!(row(&clean, "cache-check")?["Ahead"], 0);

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
    assert_eq!(row(&advanced, "cache-check")?["Ahead"], 1);
    assert_eq!(row(&advanced, "cache-check")?["Behind"], 0);
    git(&fixture.repository, &["pack-refs", "--all"])?;
    assert_eq!(status(&fixture.repository, arguments)?, advanced);
    git(
        &fixture.repository,
        &["commit", "--allow-empty", "-m", "advance comparison"],
    )?;
    let comparison = status(&fixture.repository, arguments)?;
    assert_eq!(row(&comparison, "cache-check")?["Ahead"], 1);
    assert_eq!(row(&comparison, "cache-check")?["Behind"], 1);

    set_comparison(&fixture.repository, "trunk", "cache-check")?;
    let configured = status(&fixture.repository, arguments)?;
    assert_eq!(configured["Comparison"], "cache-check");
    assert_eq!(row(&configured, "cache-check")?["Ahead"], 0);
    assert_eq!(row(&configured, "cache-check")?["Behind"], 0);
    set_comparison(&fixture.repository, "cache-check", "trunk")?;
    assert_eq!(status(&fixture.repository, arguments)?, comparison);

    let added = fixture.add_worktree("cache-added", "trunk")?;
    let with_added = status(&fixture.repository, arguments)?;
    assert_eq!(row(&with_added, "cache-added")?["Dirty"], false);
    git(
        &fixture.repository,
        &["worktree", "remove", &added.to_string_lossy()],
    )?;
    assert_eq!(status(&fixture.repository, arguments)?, comparison);

    fs::remove_dir_all(&path)?;
    let missing = status(&fixture.repository, arguments)?;
    assert!(row(&missing, "cache-check")?["Dirty"].is_null());
    assert!(row(&missing, "cache-check")?["Ahead"].is_null());
    git(&fixture.repository, &["worktree", "prune"])?;
    let pruned = status(&fixture.repository, arguments)?;
    assert!(!names(&pruned)?.contains(&"cache-check"));
    Ok(())
}
