//! `project clone` and `project export` against the catalogue a real server holds, in a
//! disposable home.

use std::io::Read as _;

use super::*;

fn add_project(
    fixture: &Fixture,
    port: u16,
    id: &str,
    directory: &Path,
    git_remote: Option<&str>,
    include_in_full_export: bool,
) -> TestResult {
    let payload = serde_json::json!({
        "id": id,
        "display_name": id,
        "directory": directory,
        "mux_session_name": id.to_lowercase(),
        "git_remote": git_remote,
        "include_in_full_export": include_in_full_export,
    })
    .to_string();
    let added = fixture.project_command(port, &["add", &payload])?;
    assert!(added.status.success(), "{}", stderr(&added));
    Ok(())
}

fn git(directory: &Path, arguments: &[&str]) -> TestResult {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(arguments)
        .current_dir(directory)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()?;
    assert!(
        status.status.success(),
        "git {arguments:?}: {}",
        stderr(&status)
    );
    Ok(())
}

fn origin(fixture: &Fixture, name: &str) -> TestResult<PathBuf> {
    let origin = fixture.directory.path().join(name);
    fs::create_dir_all(&origin)?;
    git(&origin, &["init", "-q", "-b", "main"])?;
    fs::write(origin.join("README.md"), "# origin\n")?;
    git(&origin, &["add", "README.md"])?;
    git(&origin, &["commit", "-q", "-m", "initial"])?;
    Ok(origin)
}

fn clone_outcomes(outcomes: &serde_json::Value) -> Vec<(String, String)> {
    outcomes
        .as_array()
        .into_iter()
        .flatten()
        .map(|record| {
            (
                record["id"].as_str().unwrap_or_default().to_owned(),
                record["outcome"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn project_clone_restores_missing_managed_checkouts_and_reports_each_outcome() -> TestResult {
    let fixture = Fixture::new()?;
    let home = fixture.directory.path().join("home");
    let upstream = origin(&fixture, "origin")?;
    origin(&fixture, "-dashed")?;
    let present = home.join("projects/present");
    fs::create_dir_all(&present)?;
    let server = fixture.start_server()?;
    let remote = upstream.to_str().ok_or("origin path is not UTF-8")?;
    for (id, directory, git_remote) in [
        ("NEW", home.join("tools/new"), Some(remote)),
        ("DSH", home.join("tools/dashed"), Some("-dashed")),
        ("PAU", home.join("tools/paused"), Some(remote)),
        ("PRE", present.clone(), Some(remote)),
        ("NOR", home.join("tools/none"), None),
        ("BAD", home.join("tools/bad"), Some("/missing")),
        ("OFF", home.join("tools/off"), Some(remote)),
    ] {
        add_project(&fixture, server.port, id, &directory, git_remote, true)?;
    }
    fixture.api_success(server.port, &["project", "pause", "PAU"])?;
    fixture.api_success(server.port, &["project", "unmanage", "OFF"])?;
    let clone = |arguments: &[&str]| -> TestResult<Output> {
        Ok(fixture
            .api(server.port, &[&["project", "clone"], arguments].concat())?
            .current_dir(fixture.directory.path())
            .output()?)
    };

    let refused = clone(&["OFF"])?;
    assert_eq!(refused.status.code(), Some(4), "{}", stderr(&refused));
    let planned = clone(&["--all", "--dry-run", "--json"])?;
    assert!(planned.status.success(), "{}", stderr(&planned));
    let outcomes: serde_json::Value = serde_json::from_slice(&planned.stdout)?;
    let expected = |cloned: &str, failed: &str| {
        [
            ("BAD", failed),
            ("DSH", cloned),
            ("NEW", cloned),
            ("NOR", "no_remote"),
            ("PAU", cloned),
            ("PRE", "present"),
        ]
        .map(|(id, outcome)| (id.to_owned(), outcome.to_owned()))
        .to_vec()
    };
    assert_eq!(
        clone_outcomes(&outcomes),
        expected("would_clone", "would_clone")
    );
    assert!(!home.join("tools").exists());

    let cloned = clone(&["--all"])?;
    assert_eq!(cloned.status.code(), Some(1), "{}", stderr(&cloned));
    let report = String::from_utf8(cloned.stdout)?;
    assert!(report.contains("Skipped NOR: no git remote"), "{report}");
    assert!(report.contains("Failed BAD: git clone failed"), "{report}");
    assert!(
        report.ends_with("Cloned 3 projects, 1 present, 1 without a remote, 1 failed\n"),
        "{report}"
    );
    for directory in ["new", "dashed", "paused"] {
        let readme = home.join("tools").join(directory).join("README.md");
        assert_eq!(fs::read_to_string(readme)?, "# origin\n");
    }
    assert!(!home.join("tools/off").exists());

    let again = clone(&["NEW", "--json"])?;
    assert!(again.status.success(), "{}", stderr(&again));
    let outcomes: serde_json::Value = serde_json::from_slice(&again.stdout)?;
    assert_eq!(
        clone_outcomes(&outcomes),
        [("NEW".to_owned(), "present".to_owned())]
    );
    Ok(())
}

fn archive_entries(path: &Path) -> TestResult<Vec<String>> {
    let decoder = zstd::stream::read::Decoder::new(fs::File::open(path)?)?;
    let mut names = tar::Archive::new(decoder)
        .entries()?
        .map(|entry| Ok(entry?.path()?.to_string_lossy().into_owned()))
        .collect::<TestResult<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

#[test]
fn project_export_archives_one_checkout_within_its_size_limit() -> TestResult {
    let fixture = Fixture::new()?;
    let home = fixture.directory.path().join("home");
    let project = home.join("projects/project");
    fs::create_dir_all(project.join(".git"))?;
    fs::create_dir_all(project.join("target"))?;
    fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n")?;
    fs::write(project.join(".gitignore"), "target/\n")?;
    fs::write(project.join("target/build"), "ignored")?;
    fs::write(project.join("keep.rs"), "fn main() {}\n")?;
    let archive = fixture.directory.path().join("project.tar.zst");
    let archive_text = archive.to_str().ok_or("archive path is not UTF-8")?;
    let server = fixture.start_server()?;
    add_project(&fixture, server.port, "PRJ", &project, None, true)?;
    let export = |arguments: &[&str], directory: &Path| -> TestResult<Output> {
        Ok(fixture
            .api(server.port, &[&["project", "export"], arguments].concat())?
            .current_dir(directory)
            .output()?)
    };

    let outside = export(&["--dry-run"], fixture.directory.path())?;
    assert_eq!(outside.status.code(), Some(6), "{}", stderr(&outside));
    let planned = export(&["PRJ", "--dry-run", "-o", archive_text], &home)?;
    assert!(planned.status.success(), "{}", stderr(&planned));
    assert!(!archive.exists());
    let oversized = export(&["PRJ", "--max-size", "0", "-o", archive_text], &home)?;
    assert_eq!(oversized.status.code(), Some(4), "{}", stderr(&oversized));
    assert!(!archive.exists());
    let forced = export(
        &["PRJ", "--max-size", "0", "--force", "-o", archive_text],
        &home,
    )?;
    assert!(forced.status.success(), "{}", stderr(&forced));
    assert_eq!(
        archive_entries(&archive)?,
        [".git/", ".git/HEAD", ".gitignore", "keep.rs"]
    );

    let defaulted = export(&["--no-git"], &project.join("target"))?;
    assert!(defaulted.status.success(), "{}", stderr(&defaulted));
    let exports = fs::read_dir(home.join("mimux-exports"))?
        .map(|entry| Ok(entry?.path()))
        .collect::<TestResult<Vec<_>>>()?;
    assert_eq!(exports.len(), 1);
    let name = exports[0]
        .file_name()
        .ok_or("export has no name")?
        .to_string_lossy();
    assert!(name.ends_with("-project.tar.zst"), "{name}");
    assert_eq!(archive_entries(&exports[0])?, [".gitignore", "keep.rs"]);
    Ok(())
}

#[test]
fn project_export_all_packs_active_included_checkouts_into_one_tar() -> TestResult {
    let fixture = Fixture::new()?;
    let home = fixture.directory.path().join("home");
    for directory in ["projects/first", "work/second", "projects/excluded", "projects/paused"] {
        fs::create_dir_all(home.join(directory))?;
        fs::write(home.join(directory).join("file.txt"), directory)?;
    }
    let server = fixture.start_server()?;
    add_project(
        &fixture,
        server.port,
        "ONE",
        &home.join("projects/first"),
        None,
        true,
    )?;
    add_project(
        &fixture,
        server.port,
        "TWO",
        &home.join("work/second"),
        None,
        true,
    )?;
    add_project(
        &fixture,
        server.port,
        "EXC",
        &home.join("projects/excluded"),
        None,
        false,
    )?;
    add_project(
        &fixture,
        server.port,
        "PAU",
        &home.join("projects/paused"),
        None,
        true,
    )?;
    add_project(
        &fixture,
        server.port,
        "GON",
        &home.join("projects/missing"),
        None,
        true,
    )?;
    fixture.api_success(server.port, &["project", "pause", "PAU"])?;
    let output = fixture.directory.path().join("all.tar");
    let output_text = output.to_str().ok_or("output path is not UTF-8")?;

    let exported = fixture.api_command(
        server.port,
        &["project", "export", "--all", "-o", output_text],
    )?;
    assert!(exported.status.success(), "{}", stderr(&exported));
    assert!(
        stderr(&exported).contains("skip GON (not cloned"),
        "{}",
        stderr(&exported)
    );
    let report = String::from_utf8(exported.stdout)?;
    assert!(report.starts_with("2 projects (1 skipped)"), "{report}");

    let mut members = Vec::new();
    for entry in tar::Archive::new(fs::File::open(&output)?).entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        let mut inner = Vec::new();
        entry.read_to_end(&mut inner)?;
        let mut files = Vec::new();
        for file in
            tar::Archive::new(zstd::stream::read::Decoder::new(inner.as_slice())?).entries()?
        {
            files.push(file?.path()?.to_string_lossy().into_owned());
        }
        members.push((name, files));
    }
    members.sort();
    assert_eq!(
        members,
        [
            ("projects/first.tar.zst".to_owned(), vec!["file.txt".to_owned()]),
            (
                "work/second.tar.zst".to_owned(),
                vec!["file.txt".to_owned()]
            ),
        ]
    );
    let leftovers = fs::read_dir(fixture.directory.path())?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".mimux-export-")
        })
        .count();
    assert_eq!(leftovers, 0);
    Ok(())
}
