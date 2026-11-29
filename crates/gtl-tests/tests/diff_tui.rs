#![cfg(unix)]

use std::{
    fmt::Write as _,
    os::{fd::AsRawFd as _, unix::fs::PermissionsExt as _},
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use expectrl::Expect as _;
use predicates::{prelude::PredicateBooleanExt as _, str::contains};
use unicode_width::UnicodeWidthStr as _;

use crate::common;

/// How long the pager may take to show what a step waits for: on a loaded machine that includes
/// loading a ten-thousand-row diff, and it stays well under the test runner's three-minute limit.
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(45);

fn pager_command() -> Command {
    let mut command = Command::new(common::cli_binary());
    command
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env("VISUAL", "true")
        .env("EDITOR", "true");
    command
}

fn git(path: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()?;
    ensure!(
        output.status.success(),
        "git failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn reviews_refreshes_and_restores_the_terminal_through_the_cli() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let repo = directory.path();
    let original = prepare_repository(repo)?;
    let settings_directory = tempfile::tempdir()?;
    let settings_path = settings_directory.path().join("config.toml");
    std::fs::write(&settings_path, "theme = \"mirage\"\n")?;
    let _server = common::ServerHarness::start(Some(&settings_path), Some(repo))?;
    assert_invocations(repo);

    let mut command = pager_command();
    command
        .args(["tui", "HEAD", "--id", "RP"])
        .current_dir(repo)
        .env_remove("NO_COLOR")
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    let mut parser = vt100::Parser::new(12, 40, 0);
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(40, 12)?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    wait_screen(&mut session, &mut parser, "▸ FILES +")?;
    session.send("D")?;
    wait_screen(&mut session, &mut parser, "code.rs")?;
    session.send("]")?;
    wait_screen(&mut session, &mut parser, "Only one comparison")?;
    session.send(")")?;
    wait_screen(&mut session, &mut parser, "changed_thirty")?;
    assert_theme_colors(&parser, "pub", (255, 173, 102), (20, 24, 32), (26, 32, 42))?;
    session.send("c")?;
    session.send("g")?;
    wait_screen(&mut session, &mut parser, "unchanged 1")?;
    session.send("/unchanged\r")?;
    wait_screen(&mut session, &mut parser, "Match 1/50: unchanged")?;
    session.send("n".repeat(8192))?;
    wait_screen(&mut session, &mut parser, "Match 43/50: unchanged")?;
    wait_screen(&mut session, &mut parser, "unchanged 43")?;
    session.send("/CAFÉ\r")?;
    wait_screen(&mut session, &mut parser, "Match 1/1: CAFÉ")?;
    wait_screen(&mut session, &mut parser, "café e\u{301} 😀 界")?;
    session.send("/changed_thirty\r")?;
    wait_screen(&mut session, &mut parser, "Match 1/1")?;
    std::fs::write(
        repo.join("code.rs"),
        original.replace("// unchanged 30", "pub fn refreshed_thirty() -> u32 { 42 }"),
    )?;
    std::fs::write(&settings_path, "theme = \"carbon\"\n")?;
    session.send("r")?;
    wait_screen(&mut session, &mut parser, "refreshed_thirty")?;
    assert_theme_colors(&parser, "pub", (101, 193, 255), (32, 38, 44), (37, 46, 54))?;
    parser.screen_mut().set_size(30, 100);
    session.get_process_mut().set_window_size(100, 30)?;
    wait_screen(&mut session, &mut parser, " { } File ")?;
    session.send("g")?;
    let started = Instant::now();
    session.send(format!(
        "{}{}",
        "\u{1b}[<35;75;10M".repeat(256),
        click_sequence(&parser, "File ")?,
    ))?;
    wait_screen(&mut session, &mut parser, "review from mouse")?;
    ensure!(
        started.elapsed() < Duration::from_secs(2),
        "mouse movement delayed the next file click"
    );
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    session.send("h\r")?;
    wait_screen(&mut session, &mut parser, " DIFF  M code.rs +1 −1")?;
    wait_screen(&mut session, &mut parser, "File 1/2")?;
    ensure!(
        !parser.screen().contents().contains("review from mouse"),
        "one-file mode showed another file"
    );
    session.send("}")?;
    wait_screen(&mut session, &mut parser, " DIFF  A notes.md +1 −0")?;
    wait_screen(&mut session, &mut parser, "review from mouse")?;
    session.send("}")?;
    wait_screen(&mut session, &mut parser, "This is the last file")?;
    session.send("{")?;
    wait_screen(&mut session, &mut parser, "refreshed_thirty")?;
    session.send("\u{3}")?;
    session.expect("\u{1b}[?1006l")?;
    session.expect("\u{1b}[?1049l")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)?;
    reads_patch_text_without_a_repository(directory.path())?;
    pages_large_patch_text()?;
    pages_long_source_lines()?;
    searches_pushed_commits_and_restores_the_comparison(&settings_path)?;
    pushes_the_newest_shown_commit(&settings_path)?;
    remembers_the_layout_across_launches(repo, &settings_path)?;
    rebinds_keys_and_reports_conflicting_bindings(repo, &settings_path)?;
    browses_projects_and_edits_settings(&settings_path)?;
    lists_pending_projects_and_steps_between_them(&settings_path)?;
    pushes_several_projects_at_once(&settings_path)
}

fn searches_pushed_commits_and_restores_the_comparison(settings_path: &Path) -> Result<()> {
    std::fs::write(settings_path, "")?;
    let directory = tempfile::tempdir()?;
    let repo = directory.path();
    git(repo, &["init", "-q", "-b", "main"])?;
    for (key, value) in [
        ("user.name", "Example Author"),
        ("user.email", "author@example.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(repo, &["config", key, value])?;
    }
    std::fs::write(repo.join("history.txt"), "archived_history_change\n")?;
    git(repo, &["add", "history.txt"])?;
    git(
        repo,
        &[
            "commit",
            "-qm",
            "feat(vfx): give daylight golden highlights across the forest canopy and preserve distant mountain silhouettes",
            "-m",
            "Searchable legacy marker.",
        ],
    )?;
    git(repo, &["remote", "add", "origin", &repo.to_string_lossy()])?;
    git(repo, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    git(repo, &["branch", "--set-upstream-to=origin/main"])?;
    std::fs::write(repo.join("current.txt"), "pending_review_change\n")?;
    git(repo, &["add", "current.txt"])?;
    git(repo, &["commit", "-qm", "Current unpushed work"])?;
    std::fs::write(repo.join("local.txt"), "local_only_change\n")?;

    let mut command = pager_command();
    command
        .args(["tui"])
        .current_dir(repo)
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    let mut parser = vt100::Parser::new(30, 140, 0);
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(140, 30)?;
    wait_screen(&mut session, &mut parser, "Current unpushed work")?;
    session.send("]")?;
    wait_screen(&mut session, &mut parser, "Only one comparison")?;
    session.send("j")?;
    wait_screen(&mut session, &mut parser, "A local.txt")?;
    session.send("\r")?;
    wait_screen(&mut session, &mut parser, "local_only_change")?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    session.send("j\r")?;
    wait_screen(&mut session, &mut parser, "pending_review_change")?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    session.send("H")?;
    wait_screen(&mut session, &mut parser, "COMMITS 2 · ALL")?;
    session.send("/legacy\u{1b}")?;
    wait_screen(&mut session, &mut parser, "COMMITS 1 · ALL")?;
    wait_screen(&mut session, &mut parser, "silhouettes")?;
    wait_screen(&mut session, &mut parser, "Searchable legacy marker.")?;
    wait_screen(&mut session, &mut parser, "A history.txt")?;
    session.send("D")?;
    wait_screen(&mut session, &mut parser, "archived_history_change")?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    session.send("H")?;
    wait_screen(&mut session, &mut parser, "COMMITS 0/1")?;
    wait_screen_without(&mut session, &mut parser, "silhouettes")?;

    git(repo, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    session.send("r")?;
    wait_screen(&mut session, &mut parser, "COMMITS 0/0")?;
    session.send("H")?;
    wait_screen(&mut session, &mut parser, "COMMITS 1 · ALL")?;
    wait_screen(&mut session, &mut parser, "silhouettes")?;
    session.send("\u{3}")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

fn remembers_the_layout_across_launches(repo: &Path, settings_path: &Path) -> Result<()> {
    std::fs::write(settings_path, "# kept\nwrap_lines = true\n")?;
    let pager = || {
        let mut command = pager_command();
        command
            .args(["diff", "tui", "HEAD"])
            .current_dir(repo)
            .env("TERM", "xterm-256color");
        let mut session = expectrl::Session::spawn(command)?;
        session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
        session.get_process_mut().set_window_size(120, 30)?;
        Ok::<_, anyhow::Error>((session, vt100::Parser::new(30, 120, 0)))
    };
    let (mut session, mut parser) = pager()?;
    wait_screen(&mut session, &mut parser, " FILES 3/3 ")?;
    session.send("D")?;
    wait_screen(&mut session, &mut parser, " DIFF ")?;
    wait_screen(&mut session, &mut parser, "code.rs  +")?;
    session.send("w")?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " FILES 3/3 ")?;
    session.send("s")?;
    wait_screen(&mut session, &mut parser, " FILES 3/3 · by changes ")?;
    session.send("q")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)?;
    let saved = std::fs::read_to_string(settings_path)?;
    for line in [
        "# kept",
        "wrap_lines = true\n",
        "[tui]",
        "wrap_lines = false",
        "files_sort = \"changes\"",
    ] {
        ensure!(saved.contains(line), "{line} missing from {saved}");
    }

    let (mut session, mut parser) = pager()?;
    wait_screen(&mut session, &mut parser, " FILES 3/3 · by changes ")?;
    session.send("D")?;
    wait_screen(&mut session, &mut parser, " DIFF ")?;
    wait_screen(&mut session, &mut parser, "code.rs  +")?;
    ensure!(
        !parser.screen().contents().contains(" FILES "),
        "the diff showed a files panel"
    );
    session.send("qq")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

fn rebinds_keys_and_reports_conflicting_bindings(repo: &Path, settings_path: &Path) -> Result<()> {
    std::fs::write(
        settings_path,
        "[tui_keybindings]\nquit = \"x\"\nnext_file = []\nhelp = [\"F1\", \"?\"]\n",
    )?;
    let pager = || {
        let mut command = pager_command();
        command
            .args(["diff", "tui", "HEAD"])
            .current_dir(repo)
            .env("TERM", "xterm-256color");
        let mut session = expectrl::Session::spawn(command)?;
        session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
        session.get_process_mut().set_window_size(120, 30)?;
        Ok::<_, anyhow::Error>(session)
    };
    let mut session = pager()?;
    let mut parser = vt100::Parser::new(30, 120, 0);
    wait_screen(&mut session, &mut parser, " x Quit")?;
    session.send("D")?;
    wait_screen(
        &mut session,
        &mut parser,
        " ‹ File ›   / Find   [ ] Project   x Back ",
    )?;
    session.send("q")?;
    session.send("\u{1b}OP")?;
    wait_screen(&mut session, &mut parser, "Previous hunk")?;
    session.send("x")?;
    wait_screen_without(&mut session, &mut parser, "(unbound)")?;
    session.send("x")?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    session.send("x")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)?;

    std::fs::write(settings_path, "[tui_keybindings]\nsearch = \"w\"\n")?;
    let mut session = pager()?;
    let mut parser = vt100::Parser::new(30, 120, 0);
    wait_screen(&mut session, &mut parser, "Settings are invalid")?;
    wait_screen(
        &mut session,
        &mut parser,
        "`tui_keybindings.search` and `tui_keybindings.toggle_wrap` both bind `w`",
    )?;
    session.send("X")?;
    wait_screen(
        &mut session,
        &mut parser,
        "Replace the invalid settings with defaults?",
    )?;
    session.send("\r")?;
    wait_screen(&mut session, &mut parser, "Reset settings to defaults")?;
    wait_screen(&mut session, &mut parser, "APPEARANCE")?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    session.send("q")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)?;
    let backups = std::fs::read_dir(settings_path.parent().unwrap_or(settings_path))?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .ends_with("-backup.toml")
        })
        .count();
    ensure!(
        backups == 1,
        "expected one settings backup, found {backups}"
    );
    Ok(())
}

fn browses_projects_and_edits_settings(settings_path: &Path) -> Result<()> {
    std::fs::write(settings_path, "")?;
    let outside = tempfile::tempdir()?;
    let mut command = pager_command();
    command
        .args(["tui", "--all"])
        .current_dir(outside.path())
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(100, 30)?;
    let mut parser = vt100::Parser::new(30, 100, 0);
    wait_screen(&mut session, &mut parser, " PENDING ")?;
    session.send("P")?;
    wait_screen(&mut session, &mut parser, " PROJECTS ")?;
    wait_screen(&mut session, &mut parser, "RP · ")?;
    session.send("\r")?;
    wait_screen(&mut session, &mut parser, " PENDING ")?;
    wait_screen(
        &mut session,
        &mut parser,
        " no upstream; comparing branch changes against main",
    )?;
    ensure!(
        !parser.screen().contents().contains("diff-artifact"),
        "terminal notes carry the artifact label"
    );
    wait_screen(&mut session, &mut parser, "q Back")?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " PROJECTS ")?;
    session.send(",")?;
    wait_screen(&mut session, &mut parser, "‹ Built-in default (Dark) ›")?;
    session.send("\r")?;
    wait_screen(&mut session, &mut parser, "‹ Dark ›")?;
    let saved = std::fs::read_to_string(settings_path)?;
    ensure!(
        saved.contains("theme = \"dark\""),
        "theme missing from {saved}"
    );
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " PROJECTS ")?;
    session.send("q")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

/// Lists synthetic managed projects, some pending and some clean or paused, from outside any
/// repository, in reverse name order, and steps between their sections and diffs.
fn lists_pending_projects_and_steps_between_them(settings_path: &Path) -> Result<()> {
    std::fs::write(settings_path, "projects_sort = \"name_descending\"\n")?;
    let catalogue = tempfile::tempdir()?;
    for (id, name, feature, dirty) in [
        ("AS", "alpha-service", true, false),
        ("BD", "beta-docs", false, false),
        ("GT", "gamma-tool", true, true),
        ("DP", "delta-paused", true, true),
    ] {
        let repo = catalogue.path().join(name);
        std::fs::create_dir(&repo)?;
        git(&repo, &["init", "-q", "-b", "main"])?;
        for (key, value) in [
            ("user.name", "Example Author"),
            ("user.email", "author@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&repo, &["config", key, value])?;
        }
        std::fs::write(repo.join("README.md"), format!("# {name}\n"))?;
        git(&repo, &["add", "README.md"])?;
        git(&repo, &["commit", "-qm", "Initial commit"])?;
        if feature {
            let file = format!("{}.rs", &name[..name.find('-').unwrap_or(name.len())]);
            git(&repo, &["checkout", "-q", "-b", "feature"])?;
            std::fs::write(repo.join(&file), format!("// {name}_feature_change\n"))?;
            git(&repo, &["add", &file])?;
            git(
                &repo,
                &["commit", "-qm", &format!("Add the {name} feature")],
            )?;
        }
        if dirty {
            std::fs::write(repo.join("README.md"), format!("# {name}, edited\n"))?;
        }
        common::register_project(id, name, &repo)?;
    }
    assert_cmd::Command::new(common::cli_binary())
        .args(["project", "pause", "DP"])
        .assert()
        .success();

    let outside = tempfile::tempdir()?;
    let mut command = pager_command();
    command
        .args(["tui", "--all"])
        .current_dir(outside.path())
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(120, 40)?;
    let mut parser = vt100::Parser::new(40, 120, 0);
    wait_screen(&mut session, &mut parser, " PENDING ")?;
    wait_screen(&mut session, &mut parser, "3 projects · 2 commits")?;
    wait_screen(&mut session, &mut parser, "Add the alpha-service feature")?;
    // Sections load independently, and one still shows `Loading…` instead of its summary.
    for section in ["repo · ", "gamma-tool · ", "alpha-service · "] {
        wait_screen(&mut session, &mut parser, section)?;
    }
    let screen = parser.screen().contents();
    let position = |text: &str| screen.find(text);
    ensure!(
        position("repo · ") < position("gamma-tool · ")
            && position("gamma-tool · ") < position("alpha-service · ")
            && position("repo · ").is_some(),
        "sections are not in reverse name order:\n{screen}"
    );
    for absent in ["beta-docs", "delta-paused"] {
        ensure!(!screen.contains(absent), "{absent} is listed:\n{screen}");
    }

    session.send("]")?;
    wait_screen(&mut session, &mut parser, "A gamma.rs")?;
    session.send("h\r")?;
    wait_screen(&mut session, &mut parser, " DIFF  A gamma.rs")?;
    wait_screen(&mut session, &mut parser, "gamma-tool_feature_change")?;
    session.send("]")?;
    wait_screen(&mut session, &mut parser, " DIFF  A alpha.rs")?;
    wait_screen(&mut session, &mut parser, "alpha-service_feature_change")?;
    session.send("]]")?;
    wait_screen(&mut session, &mut parser, "gamma-tool_feature_change")?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " PENDING ")?;
    wait_screen(&mut session, &mut parser, "A gamma.rs")?;
    session.send("[[")?;
    wait_screen_without(&mut session, &mut parser, "A gamma.rs")?;
    wait_screen(&mut session, &mut parser, "A alpha.rs")?;

    session.send("a")?;
    wait_screen(
        &mut session,
        &mut parser,
        "3 projects · 2 commits · default scope",
    )?;
    session.send("q")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

fn reads_patch_text_without_a_repository(directory: &Path) -> Result<()> {
    let patch = directory.join("review.diff");
    std::fs::write(
        &patch,
        "# Review\ndiff --git a/plan.md b/plan.md\n--- a/plan.md\n+++ b/plan.md\n@@ -1 +1 @@\n-status: draft\n+status: final_from_patch\n",
    )?;
    let mut command = pager_command();
    command
        .args(["diff", "tui", "--patch"])
        .arg(&patch)
        .current_dir(directory)
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    let mut parser = vt100::Parser::new(12, 60, 0);
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(60, 12)?;
    wait_screen(&mut session, &mut parser, "review.diff · 1 file +1 −1")?;
    session.send("p")?;
    wait_screen(
        &mut session,
        &mut parser,
        "Text and remote diffs cannot push",
    )?;
    session.send("\r")?;
    wait_screen(&mut session, &mut parser, "final_from_patch")?;
    copies_selection(&mut session, &mut parser)?;
    for (row, column) in [(0, 1), (0, 12), (1, 0)] {
        let cell = parser
            .screen()
            .cell(row, column)
            .ok_or_else(|| anyhow::anyhow!("NO_COLOR cell at {row},{column}"))?;
        ensure!(
            cell.fgcolor() == vt100::Color::Default && cell.bgcolor() == vt100::Color::Default,
            "NO_COLOR did not disable the viewer palette"
        );
    }
    session.send("p")?;
    wait_screen(
        &mut session,
        &mut parser,
        "Text and remote diffs cannot push",
    )?;
    session.send("q")?;
    wait_screen(&mut session, &mut parser, " OVERVIEW ")?;
    session.send("q")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

fn pages_large_patch_text() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let directory = fixture.path();
    let patch = directory.join("large.diff");
    let mut source = "diff --git a/large.txt b/large.txt\n--- a/large.txt\n+++ b/large.txt\n@@ -0,0 +1,10000 @@\n".to_owned();
    for row in 1..=10_000 {
        use std::fmt::Write as _;
        writeln!(
            source,
            "+row_{row:05} café 界 é source that wraps across a narrow terminal"
        )?;
    }
    std::fs::write(&patch, source)?;
    let mut command = pager_command();
    command
        .args(["tui", "--patch"])
        .arg(patch)
        .current_dir(directory)
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(45, 30)?;
    let mut parser = vt100::Parser::new(30, 45, 0);
    wait_screen(&mut session, &mut parser, "large.txt")?;
    session.send("D")?;
    wait_screen(&mut session, &mut parser, "row_00001")?;
    session.send("G")?;
    wait_screen(&mut session, &mut parser, "row_10000")?;
    session.send("/row_05000\r")?;
    wait_screen(&mut session, &mut parser, "Match 1/1")?;
    wait_screen(&mut session, &mut parser, "row_05000 café")?;
    session.send("\x1b[5~".repeat(10))?;
    wait_screen(&mut session, &mut parser, "row_048")?;
    session.send("g")?;
    wait_screen(&mut session, &mut parser, "row_00001")?;
    parser.screen_mut().set_size(36, 120);
    session.get_process_mut().set_window_size(120, 36)?;
    wait_screen(
        &mut session,
        &mut parser,
        "source that wraps across a narrow terminal",
    )?;
    session.send("G")?;
    wait_screen(&mut session, &mut parser, "row_10000")?;
    session.send("\x1b[5~".repeat(500))?;
    wait_screen(&mut session, &mut parser, "row_00001")?;
    session.send("G")?;
    wait_screen(&mut session, &mut parser, "row_10000")?;
    session.send("\x03")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

fn pages_long_source_lines() -> Result<()> {
    use std::fmt::Write as _;

    let fixture = tempfile::tempdir()?;
    let directory = fixture.path();

    let patch = directory.join("wide.diff");
    let mut source =
        "diff --git a/wide.txt b/wide.txt\n--- a/wide.txt\n+++ b/wide.txt\n@@ -0,0 +1,64 @@\n"
            .to_owned();
    let padding = "x".repeat(240_000);
    for row in 1..=64 {
        writeln!(source, "+wide_{row:02} {padding}")?;
    }
    std::fs::write(&patch, source)?;
    let mut command = pager_command();
    command
        .args(["tui", "--patch"])
        .arg(patch)
        .current_dir(directory);
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(120, 36)?;
    let mut parser = vt100::Parser::new(36, 120, 0);
    wait_screen(&mut session, &mut parser, "wide.txt")?;
    session.send("D")?;
    wait_screen(&mut session, &mut parser, "wide_01")?;
    session.send("wG")?;
    wait_screen(&mut session, &mut parser, "wide_64")?;
    session.send("g")?;
    wait_screen(&mut session, &mut parser, "wide_01")?;
    session.send("w\x03")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

fn pushes_the_newest_shown_commit(settings_path: &Path) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let origin = directory.path().join("origin.git");
    let repo = directory.path().join("example-project");
    std::fs::create_dir(&repo)?;
    git(directory.path(), &["init", "-q", "--bare", "origin.git"])?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    for (key, value) in [
        ("user.name", "Example Author"),
        ("user.email", "author@example.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(&repo, &["config", key, value])?;
    }
    let commit = |file: &str, contents: &str| -> Result<String> {
        std::fs::write(repo.join(file), contents)?;
        git(&repo, &["add", "--", file])?;
        git(&repo, &["commit", "-qm", file])?;
        rev_parse(&repo, "HEAD")
    };
    commit("base.txt", "base\n")?;
    git(
        &repo,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    )?;
    git(&repo, &["push", "-q", "-u", "origin", "main"])?;
    let reviewed = commit("reviewed.txt", "reviewed_change\n")?;
    std::fs::write(repo.join("local.txt"), "stays local\n")?;

    let mut command = pager_command();
    command
        .args(["diff", "tui"])
        .current_dir(&repo)
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    let mut parser = vt100::Parser::new(20, 45, 0);
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(45, 20)?;
    wait_screen(&mut session, &mut parser, "reviewed.txt")?;
    session.send("p")?;
    wait_screen(&mut session, &mut parser, "Uncommitted files")?;
    wait_screen(&mut session, &mut parser, "Esc Cancel")?;
    click_text(&mut session, &parser, "Esc Cancel")?;
    wait_screen_without(&mut session, &mut parser, "Confirm push")?;
    ensure!(rev_parse(&origin, "main")? != reviewed, "cancel pushed");

    confirm_delayed_push(&repo, &mut session, &mut parser)?;
    ensure!(
        rev_parse(&origin, "main")? == reviewed,
        "confirm did not push"
    );
    ensure!(repo.join("local.txt").exists(), "push changed local files");
    wait_screen(&mut session, &mut parser, "✓ pushed")?;
    ensure!(
        parser.screen().contents().contains("reviewed.txt"),
        "the pushed commit left the overview"
    );
    session.send("p")?;
    wait_screen(&mut session, &mut parser, "Already up to date")?;

    let first = commit("first.txt", "first\n")?;
    let latest = commit("second.txt", "second_change\n")?;
    std::fs::write(settings_path, "[tui_push]\nconfirm = false\n")?;
    session.send("r")?;
    wait_screen(&mut session, &mut parser, "second.txt")?;
    session.send("gjjj")?;
    session.send("p")?;
    wait_screen(&mut session, &mut parser, "Pushed 1 commit")?;
    ensure!(
        rev_parse(&origin, "main")? == first,
        "the highlighted commit was not the one pushed"
    );
    wait_until(&mut session, &mut parser, "two pushed commits", |screen| {
        screen.matches("✓ pushed").count() == 2
    })?;
    session.send("\r")?;
    wait_screen(&mut session, &mut parser, " DIFF ")?;
    wait_screen(&mut session, &mut parser, "✓ pushed")?;
    session.send("r")?;
    wait_screen(&mut session, &mut parser, "first.txt")?;
    session.send("q")?;
    session.send("gj")?;
    session.send("p")?;
    wait_screen(&mut session, &mut parser, "cannot push")?;
    session.send("g")?;
    session.send("p")?;
    wait_screen_without(&mut session, &mut parser, "cannot push")?;
    wait_screen(&mut session, &mut parser, "Pushed 1 commit")?;
    ensure!(
        rev_parse(&origin, "main")? == latest,
        "skipped confirmation did not push the newest commit"
    );
    session.send("q")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

/// Pushes two projects from Projects while both pushes wait in their pre-push hooks, one of them
/// registered through a symlink, then finds both pushes marked in the Overview.
fn pushes_several_projects_at_once(settings_path: &Path) -> Result<()> {
    std::fs::write(
        settings_path,
        "projects_sort = \"name\"\n\n[tui_push]\nconfirm = false\n",
    )?;
    let catalogue = tempfile::tempdir()?;
    let links = catalogue.path().join("links");
    std::fs::create_dir(&links)?;
    let mut pushed = Vec::new();
    for (id, name, through_link) in [("PA", "aa-push-one", false), ("PB", "aa-push-two", true)] {
        let origin = catalogue.path().join(format!("{name}.git"));
        let repo = catalogue.path().join(name);
        std::fs::create_dir(&repo)?;
        git(
            catalogue.path(),
            &["init", "-q", "--bare", &format!("{name}.git")],
        )?;
        git(&repo, &["init", "-q", "-b", "main"])?;
        for (key, value) in [
            ("user.name", "Example Author"),
            ("user.email", "author@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            git(&repo, &["config", key, value])?;
        }
        for file in ["base.txt", "change.txt"] {
            std::fs::write(repo.join(file), format!("{name} {file}\n"))?;
            git(&repo, &["add", "--", file])?;
            git(&repo, &["commit", "-qm", file])?;
            if file == "base.txt" {
                git(
                    &repo,
                    &["remote", "add", "origin", &origin.to_string_lossy()],
                )?;
                git(&repo, &["push", "-q", "-u", "origin", "main"])?;
            }
        }
        let hook = repo.join(".git/hooks/pre-push");
        std::fs::write(
            &hook,
            "#!/bin/sh\nattempt=0\nwhile test ! -e .git/push-continue; do\n  attempt=$((attempt + 1))\n  test \"$attempt\" -lt 150 || exit 1\n  sleep 0.1\ndone\n",
        )?;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))?;
        let registered = if through_link {
            let link = links.join(name);
            std::os::unix::fs::symlink(&repo, &link)?;
            link
        } else {
            repo.clone()
        };
        common::register_project(id, name, &registered)?;
        pushed.push((origin, rev_parse(&repo, "HEAD")?, repo));
    }

    let mut command = pager_command();
    command
        .args(["tui", "--all"])
        .current_dir(catalogue.path())
        .env("TERM", "xterm-256color");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(SCREEN_WAIT_MAX));
    session.get_process_mut().set_window_size(120, 40)?;
    let mut parser = vt100::Parser::new(40, 120, 0);
    wait_screen(&mut session, &mut parser, " PENDING ")?;
    wait_screen(&mut session, &mut parser, "aa-push-one · main · 1 commit")?;
    wait_screen(&mut session, &mut parser, "aa-push-two · main · 1 commit")?;
    session.send("P")?;
    wait_screen(&mut session, &mut parser, "aa-push-two")?;
    wait_until(
        &mut session,
        &mut parser,
        "two pushable projects",
        |screen| screen.matches("1 unpushed commit").count() >= 2,
    )?;
    session.send("gp")?;
    wait_screen(&mut session, &mut parser, "Pushing 1 commit…")?;
    session.send("jp")?;
    wait_screen(&mut session, &mut parser, "Pushing 2 commits in 2 pushes…")?;
    for (_, _, repo) in &pushed {
        std::fs::write(repo.join(".git/push-continue"), "")?;
    }
    wait_screen(&mut session, &mut parser, "Pushed 1 commit from aa-push-")?;
    wait_screen_without(&mut session, &mut parser, "PUSHING")?;
    for (origin, head, _) in &pushed {
        ensure!(
            rev_parse(origin, "main")? == *head,
            "{} was not pushed",
            origin.display()
        );
    }
    session.send("D")?;
    wait_screen(&mut session, &mut parser, " PENDING ")?;
    wait_until(
        &mut session,
        &mut parser,
        "both pushed commits marked in the Overview",
        |screen| screen.matches("✓ pushed").count() == 2,
    )?;
    session.send("\u{3}")?;
    session.expect(expectrl::Eof)?;
    assert_terminal_restored(&mut session)
}

fn confirm_delayed_push(
    repo: &Path,
    session: &mut expectrl::session::OsSession,
    parser: &mut vt100::Parser,
) -> Result<()> {
    let hook = repo.join(".git/hooks/pre-push");
    std::fs::write(
        &hook,
        "#!/bin/sh\nattempt=0\nwhile test ! -e .git/push-continue; do\n  attempt=$((attempt + 1))\n  test \"$attempt\" -lt 150 || exit 1\n  sleep 0.1\ndone\n",
    )?;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))?;
    session.send("p")?;
    wait_screen(session, parser, "Push these commits?")?;
    session.send("\r")?;
    wait_screen(session, parser, "Pushing 1 commit")?;
    wait_screen(session, parser, "0:01")?;
    std::fs::write(repo.join(".git/push-continue"), "")?;
    wait_screen(session, parser, "Pushed 1 commit")?;
    wait_screen_without(session, parser, "PUSHING")?;
    std::fs::remove_file(hook)?;
    Ok(())
}

fn rev_parse(repository: &Path, revision: &str) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["rev-parse", revision])
        .output()?;
    ensure!(output.status.success(), "rev-parse {revision} failed");
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

fn prepare_repository(repo: &Path) -> Result<String> {
    git(repo, &["init", "-q", "-b", "main"])?;
    git(repo, &["config", "user.name", "Example Author"])?;
    git(repo, &["config", "user.email", "author@example.invalid"])?;
    let mut original = String::new();
    for line in 1..=50 {
        let suffix = if line == 10 {
            " café e\u{301} 😀 界"
        } else {
            ""
        };
        writeln!(original, "// unchanged {line}{suffix}")?;
    }
    std::fs::write(repo.join("code.rs"), &original)?;
    git(repo, &["add", "."])?;
    git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "Initial code",
        ],
    )?;
    std::fs::write(
        repo.join("code.rs"),
        original.replace("// unchanged 30", "pub fn changed_thirty() -> u32 { 42 }"),
    )?;
    std::fs::write(repo.join("notes.md"), "# review from mouse\n")?;
    Ok(original)
}

fn assert_invocations(repo: &Path) {
    for command in [&["tui"][..], &["diff", "tui"], &["d", "tui"]] {
        assert_cmd::Command::new(common::cli_binary())
            .args(command)
            .arg("HEAD")
            .current_dir(repo)
            .assert()
            .code(2)
            .stdout("")
            .stderr(contains("interactive terminal"));
        for arguments in [
            vec!["--recursive"],
            vec!["--raw"],
            vec!["HEAD", "--last"],
            vec!["--patch", "-"],
        ] {
            assert_cmd::Command::new(common::cli_binary())
                .args(command)
                .args(arguments)
                .current_dir(repo)
                .assert()
                .code(2)
                .stdout("")
                .stderr(contains("error:"));
        }
        assert_cmd::Command::new(common::cli_binary())
            .args(command)
            .arg("--help")
            .assert()
            .success()
            .stderr("")
            .stdout(
                contains("--last")
                    .and(contains("--id"))
                    .and(contains("[tui_keybindings]")),
            );
    }
    assert_cmd::Command::new(common::cli_binary())
        .arg("--help")
        .assert()
        .success()
        .stdout(contains("  tui "));
}

fn copies_selection(
    session: &mut expectrl::session::OsSession,
    parser: &mut vt100::Parser,
) -> Result<()> {
    let (column, row) = text_position(parser, "final_from_patch")?;
    let first = column + 1;
    let last = first + 15;
    let mouse_row = row + 1;
    session.send(format!(
        "\x1b[<0;{first};{mouse_row}M\x1b[<32;{last};{mouse_row}M\x1b[<0;{last};{mouse_row}m"
    ))?;
    let output = session.expect("\x1b]52;c;ZmluYWxfZnJvbV9wYXRjaA==\x1b\\")?;
    parser.process(output.before());
    wait_screen(session, parser, "Selection sent to terminal clipboard")?;
    // Without colors, as this journey runs, a selection is drawn in reverse video.
    let highlighted =
        |screen: &vt100::Screen| screen.cell(row, column).is_some_and(vt100::Cell::inverse);
    wait_until_screen(session, parser, "the highlighted selection", highlighted)?;
    session.send("\x1b")?;
    // A key sent before the terminal UI reads Esc would arrive with it as an Alt chord.
    wait_until_screen(session, parser, "the selection cleared", |screen| {
        !highlighted(screen)
    })?;
    session.send("?")?;
    wait_screen(session, parser, "KEYS")?;
    session.send("?")?;
    wait_screen(session, parser, "final_from_patch")
}

fn text_position(parser: &vt100::Parser, text: &str) -> Result<(u16, u16)> {
    for (row, line) in parser.screen().contents().lines().enumerate() {
        if let Some(byte) = line.find(text) {
            return Ok((u16::try_from(line[..byte].width())?, u16::try_from(row)?));
        }
    }
    anyhow::bail!("missing {text:?}:\n{}", parser.screen().contents())
}

fn click_text(
    session: &mut expectrl::session::OsSession,
    parser: &vt100::Parser,
    text: &str,
) -> Result<()> {
    session.send(click_sequence(parser, text)?)?;
    Ok(())
}

fn click_sequence(parser: &vt100::Parser, text: &str) -> Result<String> {
    let (column, row) = text_position(parser, text)?;
    Ok(format!(
        "\u{1b}[<0;{};{}M\u{1b}[<0;{};{}m",
        column + 1,
        row + 1,
        column + 1,
        row + 1
    ))
}

fn assert_theme_colors(
    parser: &vt100::Parser,
    keyword: &str,
    syntax: (u8, u8, u8),
    background: (u8, u8, u8),
    surface: (u8, u8, u8),
) -> Result<()> {
    let (column, row) = text_position(parser, keyword)?;
    let cell = parser
        .screen()
        .cell(row, column)
        .ok_or_else(|| anyhow::anyhow!("keyword cell"))?;
    ensure!(
        cell.fgcolor() == vt100::Color::Rgb(syntax.0, syntax.1, syntax.2),
        "keyword does not use the viewer's syntax palette: {:?}",
        cell.fgcolor()
    );
    ensure!(
        parser
            .screen()
            .cell(1, 0)
            .ok_or_else(|| anyhow::anyhow!("background cell"))?
            .bgcolor()
            == vt100::Color::Rgb(background.0, background.1, background.2),
        "background does not use the viewer's palette"
    );
    ensure!(
        parser
            .screen()
            .cell(0, 12)
            .ok_or_else(|| anyhow::anyhow!("header cell"))?
            .bgcolor()
            == vt100::Color::Rgb(surface.0, surface.1, surface.2),
        "header does not use the viewer's surface"
    );
    Ok(())
}

fn assert_terminal_restored(session: &mut expectrl::session::OsSession) -> Result<()> {
    let handle = session.get_process().get_raw_handle()?;
    let mut restored = std::mem::MaybeUninit::<libc::termios>::uninit();
    // tcgetattr initializes the complete value when it succeeds.
    ensure!(
        unsafe { libc::tcgetattr(handle.as_raw_fd(), restored.as_mut_ptr()) } == 0,
        "read restored terminal flags"
    );
    let restored = unsafe { restored.assume_init() };
    ensure!(
        restored.c_lflag & (libc::ICANON | libc::ISIG) == libc::ICANON | libc::ISIG,
        "terminal canonical input and signals were not restored"
    );
    ensure!(
        !session.get_process().get_echo()?,
        "the PTY starts with echo disabled"
    );
    ensure!(
        matches!(
            session.get_process().wait()?,
            expectrl::process::unix::WaitStatus::Exited(_, 0)
        ),
        "pager failed"
    );
    Ok(())
}

fn wait_screen(
    session: &mut expectrl::session::OsSession,
    parser: &mut vt100::Parser,
    text: &str,
) -> Result<()> {
    wait_until(session, parser, &format!("{text:?}"), |screen| {
        screen.contains(text)
    })
}

fn wait_screen_without(
    session: &mut expectrl::session::OsSession,
    parser: &mut vt100::Parser,
    text: &str,
) -> Result<()> {
    wait_until(session, parser, &format!("no {text:?}"), |screen| {
        !screen.contains(text)
    })
}

fn wait_until(
    session: &mut expectrl::session::OsSession,
    parser: &mut vt100::Parser,
    text: &str,
    shown: impl Fn(&str) -> bool,
) -> Result<()> {
    wait_until_screen(session, parser, text, |screen| shown(&screen.contents()))
}

fn wait_until_screen(
    session: &mut expectrl::session::OsSession,
    parser: &mut vt100::Parser,
    text: &str,
    shown: impl Fn(&vt100::Screen) -> bool,
) -> Result<()> {
    let deadline = Instant::now() + SCREEN_WAIT_MAX;
    let mut buffer = [0; 8192];
    loop {
        match session.try_read(&mut buffer) {
            Ok(0) => anyhow::bail!(
                "pager exited before {text}:\n{}",
                parser.screen().contents()
            ),
            Ok(length) => parser.process(&buffer[..length]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
        let screen = parser.screen().contents();
        if shown(parser.screen()) {
            println!("Screen showing {text}:\n{screen}");
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "pager did not show {text}:\n{screen}"
        );
    }
}
