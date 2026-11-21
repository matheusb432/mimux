use crate::support::{assert_failure, command};

#[test]
fn redirected_tui_rejects_before_connecting_or_writing_terminal_escapes() {
    let root = tempfile::tempdir().unwrap();
    let output = command()
        .arg("tui")
        .env("PWF_RUNTIME_DIR", root.path())
        .output()
        .unwrap();
    assert_failure(output, &["interactive terminal", "pwf task list"]).unwrap();
}

#[cfg(target_os = "linux")]
mod terminal {
    use std::{
        fs,
        os::unix::fs::PermissionsExt as _,
        time::{Duration, Instant},
    };

    use expectrl::{Expect as _, session::OsSession};

    use crate::support::{DatabaseFixture, assert_success, task_id, task_json};

    struct Fixture {
        database: DatabaseFixture,
        directory: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let database = DatabaseFixture::new(directory.path().join("tui.sqlite3")).unwrap();
            let source = directory.path().join("source");
            let tasks = directory.path().join("tasks");
            fs::create_dir_all(&source).unwrap();
            fs::create_dir_all(&tasks).unwrap();
            database.add_directory_project(
                &"foo".parse().unwrap(),
                "tui-contract",
                &source,
                &tasks,
            );
            let output = database
                .command()
                .args(["task", "add", "FOO", "Existing task / Saved search marker"])
                .output()
                .unwrap();
            assert_success(&output, "create terminal fixture task");
            Self {
                database,
                directory,
            }
        }

        fn spawn(&self, editor: Option<&std::path::Path>) -> Terminal {
            let mut command = self.database.command();
            command.args(["tui", "FOO"]);
            if let Some(editor) = editor {
                let editor = format!("'{}'", editor.display());
                command.env("VISUAL", &editor).env("EDITOR", editor);
            }
            let mut terminal = Terminal::spawn(command);
            terminal.expect_records(1);
            terminal
        }
    }

    /// The search prompt's footer hint.
    const SEARCH_HINT: &str = "enter keep query";

    /// The TUI wraps each frame in a synchronized update, which vt100 does not track.
    const FRAME_BEGIN: &[u8] = b"\x1b[?2026h";
    const FRAME_END: &[u8] = b"\x1b[?2026l";

    struct Terminal {
        session: OsSession,
        parser: vt100::Parser,
        bytes_read: usize,
        /// A frame's writes can reach the PTY in several reads, and its upper rows can already
        /// match while its lower rows still show the previous frame.
        frame_open: bool,
        /// The end of the last read, which can hold the start of a split frame marker.
        frame_marker_tail: Vec<u8>,
        _tools: Option<tempfile::TempDir>,
    }

    impl Terminal {
        /// The TUI starts nvim in the background, so a command without its own `PATH` gets one
        /// whose nvim exits at once instead of the host editor and configuration.
        fn spawn(mut command: std::process::Command) -> Self {
            command.env("TERM", "xterm-256color");
            // Remembered view choices stay inside the fixture home.
            let home = command
                .get_envs()
                .find_map(|(key, value)| (key == "HOME").then_some(value).flatten())
                .map(std::path::PathBuf::from)
                .unwrap();
            command.env("XDG_STATE_HOME", home.join(".local/state"));
            let tools = command.get_envs().all(|(key, _)| key != "PATH").then(|| {
                let tools = tempfile::tempdir().unwrap();
                let nvim = tools.path().join("nvim");
                fs::write(&nvim, "#!/bin/sh\nexit 0\n").unwrap();
                fs::set_permissions(&nvim, fs::Permissions::from_mode(0o755)).unwrap();
                command.env(
                    "PATH",
                    format!(
                        "{}:{}",
                        tools.path().display(),
                        std::env::var("PATH").unwrap()
                    ),
                );
                tools
            });
            let mut session = expectrl::Session::spawn(command).unwrap();
            session.set_expect_timeout(Some(Duration::from_secs(10)));
            session.get_process_mut().set_window_size(140, 40).unwrap();
            Self {
                session,
                parser: vt100::Parser::new(40, 140, 0),
                bytes_read: 0,
                frame_open: false,
                frame_marker_tail: Vec::new(),
                _tools: tools,
            }
        }

        fn send(&mut self, input: &str) {
            self.session.send(input).unwrap();
        }

        fn click(&mut self, text: &str) {
            self.expect(text);
            assert!(text.is_ascii());
            let text_width = u16::try_from(text.len()).unwrap();
            let screen = self.parser.screen();
            let (rows, columns) = screen.size();
            let (row, column) = (0..rows)
                .flat_map(|row| (0..columns).map(move |column| (row, column)))
                .find(|(row, column)| {
                    screen.contents_between(
                        *row,
                        *column,
                        *row,
                        column.saturating_add(text_width).min(columns),
                    ) == text
                })
                .unwrap();
            let (x, y) = (column + 1, row + 1);
            self.send(&format!("\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m"));
        }

        fn expect(&mut self, text: &str) {
            let deadline = Instant::now() + Duration::from_secs(10);
            self.read_available().unwrap();
            while !(self.screen_shows(text) && !self.frame_open) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                self.read_available().unwrap();
            }
            let screen = self.parser.screen().contents();
            assert!(
                screen.contains(text) && !self.frame_open,
                "Terminal did not finish a frame showing {text:?}:\n{screen}"
            );
        }

        fn expect_absent(&mut self, text: &str) {
            let deadline = Instant::now() + Duration::from_secs(10);
            self.read_available().unwrap();
            while (self.screen_shows(text) || self.frame_open) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                self.read_available().unwrap();
            }
            let screen = self.parser.screen().contents();
            assert!(
                !screen.contains(text) && !self.frame_open,
                "Terminal did not finish a frame without {text:?}:\n{screen}"
            );
        }

        /// The colors of the first two cells of `text`, searched from `first_column`.
        fn foreground(&self, text: &str, first_column: u16) -> [vt100::Color; 2] {
            let screen = self.parser.screen();
            let (row, line) = screen
                .rows(first_column, screen.size().1 - first_column)
                .enumerate()
                .find(|(_, line)| line.contains(text))
                .unwrap();
            let row = u16::try_from(row).unwrap();
            let column = first_column
                + u16::try_from(line[..line.find(text).unwrap()].chars().count()).unwrap();
            [0, 1].map(|offset| screen.cell(row, column + offset).unwrap().fgcolor())
        }

        /// Waits for the header to count every loaded record.
        fn expect_records(&mut self, count: usize) {
            self.expect(&format!(
                " {count} {}",
                if count == 1 { "record " } else { "records" }
            ));
        }

        fn expect_record_order(&mut self, ids: &[&str]) {
            let deadline = Instant::now() + Duration::from_secs(10);
            self.read_available().unwrap();
            let mut actual = self.record_ids();
            while (actual != ids || self.frame_open) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                self.read_available().unwrap();
                actual = self.record_ids();
            }
            assert_eq!(actual, ids, "{}", self.parser.screen().contents());
        }

        /// Reads the identifiers in the list pane, between the header and footer rows and after
        /// the marker gutter.
        fn record_ids(&self) -> Vec<String> {
            let screen = self.parser.screen();
            screen
                .rows(1, 57)
                .take(usize::from(screen.size().0) - 1)
                .skip(1)
                .filter_map(|row| row.split_whitespace().next().map(str::to_string))
                .filter(|id| {
                    id.contains('-') && id.starts_with(|first: char| first.is_ascii_uppercase())
                })
                .collect()
        }

        fn read_available(&mut self) -> anyhow::Result<()> {
            let mut bytes = [0; 8192];
            for _ in 0..256 {
                match self.session.try_read(&mut bytes) {
                    Ok(0) => anyhow::bail!("Terminal closed: {}", self.parser.screen().contents()),
                    Ok(count) => self.process_bytes(&bytes[..count]),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                    Err(error) => return Err(error.into()),
                }
            }
            Ok(())
        }

        fn screen_shows(&self, text: &str) -> bool {
            self.parser.screen().contents().contains(text)
        }

        /// Waits until the TUI finishes a frame written after `bytes_before` had been read.
        fn expect_frame_after(&mut self, bytes_before: usize) {
            let deadline = Instant::now() + Duration::from_secs(10);
            self.read_available().unwrap();
            while (self.bytes_read == bytes_before || self.frame_open) && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
                self.read_available().unwrap();
            }
            assert!(
                self.bytes_read > bytes_before && !self.frame_open,
                "Terminal did not finish a new frame:\n{}",
                self.parser.screen().contents()
            );
        }

        fn process_bytes(&mut self, bytes: &[u8]) {
            self.bytes_read += bytes.len();
            self.parser.process(bytes);
            let mut window = std::mem::take(&mut self.frame_marker_tail);
            window.extend_from_slice(bytes);
            let marker_last = |marker: &[u8]| {
                window
                    .windows(marker.len())
                    .rposition(|candidate| candidate == marker)
            };
            match (marker_last(FRAME_BEGIN), marker_last(FRAME_END)) {
                (Some(begin), end) => self.frame_open = end.is_none_or(|end| end < begin),
                (None, Some(_)) => self.frame_open = false,
                (None, None) => {}
            }
            let tail_start = window.len().saturating_sub(FRAME_BEGIN.len() - 1);
            self.frame_marker_tail = window.split_off(tail_start);
        }
    }

    #[test]
    fn input_bursts_deliver_the_following_quit_command() {
        let fixture = Fixture::new();
        let mut terminal = fixture.spawn(None);
        terminal.send(&"j".repeat(4096));
        quit(&mut terminal);
    }

    #[test]
    fn idle_terminal_stays_quiet_and_resizing_redraws_the_current_screen() {
        let fixture = Fixture::new();
        let mut terminal = fixture.spawn(None);
        // A change feed that connects after the first load reloads once more; "live" without the
        // loading spinner follows that reload.
        terminal.expect("1 record  live");
        let bytes = terminal.bytes_read;
        // Spans several frames of a pending load's spinner animation.
        std::thread::sleep(Duration::from_millis(360));
        terminal.read_available().unwrap();
        assert_eq!(
            terminal.bytes_read,
            bytes,
            "An idle TUI must not redraw:\n{}",
            terminal.parser.screen().contents()
        );
        terminal
            .session
            .get_process_mut()
            .set_window_size(60, 30)
            .unwrap();
        terminal.parser.screen_mut().set_size(30, 60);
        terminal.expect_frame_after(bytes);
        terminal.expect("FOO  active");
        terminal.expect("FOO-0001");
        terminal.send("?");
        terminal.expect("Keyboard");
        terminal.send("\x1b");
        terminal.expect("o actions");
        quit(&mut terminal);
    }

    #[test]
    fn configured_keys_drive_hints_and_an_invalid_file_keeps_the_defaults() -> anyhow::Result<()> {
        let fixture = Fixture::new();
        let keys = fixture
            .database
            .write_user_config("")?
            .with_file_name("keys.toml");
        fs::write(&keys, "status = \"ctrl-t\"\nhelp = \"H\"\n")?;
        let mut terminal = fixture.spawn(None);
        terminal.expect("H keys");
        terminal.send("\x14");
        terminal.expect_records(0);
        terminal.send("S");
        terminal.expect_records(0);
        quit(&mut terminal);

        fs::write(&keys, "up = \"q\"\n")?;
        let mut terminal = fixture.spawn(None);
        terminal.expect("`q` is bound to both `up` and `quit`");
        terminal.expect("? keys");
        quit(&mut terminal);
        Ok(())
    }

    #[tokio::test]
    async fn running_task_rows_use_the_configured_color() -> anyhow::Result<()> {
        let fixture = Fixture::new();
        fixture
            .database
            .write_user_config("[colors.task]\nrunning = '#123456'\n")?;
        let _claim = fixture.database.claim_task("FOO-0001").await?;
        let output = fixture
            .database
            .command_args(&["task", "add", "FOO", "Idle task"])
            .output()?;
        assert_success(&output, "create idle task for selected row");
        let mut command = fixture.database.command();
        command.args(["tui", "FOO"]).env_remove("NO_COLOR");
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(2);
        terminal.expect("●  FOO-0001");
        terminal.expect_record_order(&["FOO-0001", "FOO-0002"]);
        terminal.send("j");
        terminal.expect_absent("running claude@desktop since ");
        // The list starts at the first column and the preview after the 58-column list.
        let running = vt100::Color::Rgb(18, 52, 86);
        assert_eq!(terminal.foreground("●  FOO-0001", 0)[0], running);
        assert_eq!(
            terminal.foreground("FOO-0001  Existing task", 0),
            [running; 2]
        );
        terminal.send("k");
        terminal.expect("running claude@desktop since ");
        assert_eq!(
            terminal.foreground("FOO-0001  Existing task", 59),
            [running; 2]
        );
        quit(&mut terminal);
        Ok(())
    }

    #[test]
    fn tui_follows_task_changes_and_marks_a_lost_change_feed_stale() {
        let mut fixture = Fixture::new();
        let mut terminal = fixture.spawn(None);
        terminal.expect(" record  live");
        let output = fixture
            .database
            .command()
            .args(["task", "add", "FOO", "Added from another client"])
            .output()
            .unwrap();
        assert_success(&output, "create task outside the terminal");
        terminal.expect("Added from another client");
        fixture.database.stop_server();
        terminal.expect("STALE");
        quit(&mut terminal);
    }

    #[test]
    fn startup_outside_project_directories_uses_the_default_scope_until_all_is_chosen() {
        let fixture = Fixture::new();
        let root = fixture.directory.path();
        let other_tasks = root.join("other-tasks");
        fs::create_dir_all(&other_tasks).unwrap();
        fixture.database.add_directory_project(
            &"BAR".parse().unwrap(),
            "other-contract",
            &root.join("other-source"),
            &other_tasks,
        );
        let output = fixture
            .database
            .command()
            .args(["task", "add", "BAR", "Outside the default scope"])
            .output()
            .unwrap();
        assert_success(&output, "create task outside the scope");
        fixture
            .database
            .set_default_scope(Some(("work", &["FOO"])))
            .unwrap();

        let mut command = fixture.database.command();
        command.arg("tui").current_dir(root);
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(1);
        terminal.expect("default scope FOO  active");
        terminal.send("p");
        terminal.expect("Project · Enter selects");
        terminal.send("\r");
        terminal.expect_records(2);
        terminal.expect("all projects  active");
        quit(&mut terminal);
    }

    #[test]
    fn hidden_record_list_is_remembered_across_starts() {
        let fixture = Fixture::new();
        let mut terminal = fixture.spawn(None);
        terminal.expect("l hide list");
        terminal.send("l");
        terminal.expect("l show list");
        quit(&mut terminal);

        let mut terminal = fixture.spawn(None);
        terminal.expect("l show list");
        quit(&mut terminal);

        // The divider points from the selected row to its preview only while the list shows.
        let mut terminal = task_terminal(&fixture);
        terminal.expect("l show list");
        assert!(!terminal.parser.screen().contents().contains('▶'));
        terminal.send("/");
        terminal.expect("▶ FOO-0001");
        terminal.send("\x1b");
        terminal.expect("l hide list");
        quit(&mut terminal);

        let mut terminal = task_terminal(&fixture);
        terminal.expect("l hide list");
        quit(&mut terminal);
    }

    #[test]
    fn phone_width_shows_the_list_or_one_task_and_keeps_that_choice_to_the_session() {
        let fixture = Fixture::new();
        let output = fixture
            .database
            .command_args(&[
                "task",
                "add",
                "FOO",
                "Measure the render thread against the phase one baselines after the freeze",
            ])
            .output()
            .unwrap();
        assert_success(&output, "create a long-titled task");
        let mut command = fixture.database.command();
        command.args(["tui", "FOO"]);
        let mut terminal = Terminal::spawn(command);
        terminal
            .session
            .get_process_mut()
            .set_window_size(61, 40)
            .unwrap();
        terminal.parser.screen_mut().set_size(40, 61);
        terminal.expect_records(2);
        terminal.expect("   FOO-0002 Measure the render thread against the phase one");
        terminal.expect("\n            baselines after the freeze");
        terminal.expect("⏎ edit  / search  o actions  ? keys");
        terminal.click("FOO-0002");
        terminal.expect("‹ list  FOO-0002");
        terminal.expect("⏎ edit  ← list  o actions  ? keys");
        terminal.send("\x1b[B");
        terminal.expect("‹ list  FOO-0001");
        terminal.click(" list");
        terminal.expect("⏎ edit  / search  o actions  ? keys");
        terminal.send("l");
        terminal.expect("‹ list  FOO-0001");
        terminal.send("\x1b");
        terminal.expect("/ search");
        terminal.send("l");
        terminal.expect("← list");
        quit(&mut terminal);

        let mut command = fixture.database.command();
        command.args(["tui", "FOO"]);
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(2);
        terminal.expect("l hide list");
        quit(&mut terminal);
    }

    /// Opens the fixture task, whose inline edit cannot start without a usable nvim.
    fn task_terminal(fixture: &Fixture) -> Terminal {
        let mut command = fixture.database.command();
        command.args(["tui", "FOO-0001"]);
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(1);
        terminal
    }

    fn quit(terminal: &mut Terminal) {
        terminal.send("q");
        let output = terminal.session.expect(expectrl::Eof).unwrap();
        terminal.parser.process(output.as_bytes());
        assert!(
            !terminal.parser.screen().alternate_screen(),
            "quit must restore the normal screen"
        );
        assert_eq!(
            terminal.parser.screen().mouse_protocol_mode(),
            vt100::MouseProtocolMode::None
        );
        assert!(matches!(
            terminal.session.get_process().wait().unwrap(),
            expectrl::process::unix::WaitStatus::Exited(_, 0)
        ));
    }

    #[test]
    fn folded_rows_expand_collapse_and_reveal_search_matches() {
        let fixture = Fixture::new();
        for arguments in [
            &[
                "task",
                "add",
                "FOO",
                "Draft the notes",
                "--group",
                "release_prep",
            ][..],
            &[
                "task",
                "add",
                "FOO",
                "Tag the build",
                "--group",
                "release_prep",
            ],
            &[
                "task",
                "add",
                "FOO",
                "Follow the existing task",
                "-b",
                "FOO-0001",
            ],
        ] {
            let output = fixture.database.command_args(arguments).output().unwrap();
            assert_success(&output, "create folded fixture task");
        }
        let mut command = fixture.database.command();
        command.args(["tui", "FOO"]);
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(4);
        terminal.expect("⏵ release_prep 2  FOO-0002 Draft the notes");
        terminal.expect("⏵ FOO-0001  Existing task +1");
        terminal.expect_absent("FOO-0004");
        terminal.send("/foo2");
        terminal.expect("⏷ release_prep 2");
        terminal.expect("FOO-0002  Draft the notes");
        terminal.expect_absent("FOO-0002 Draft the notes");
        terminal.send("\x1b");
        terminal.expect_absent(SEARCH_HINT);
        terminal.send("\x1b");
        terminal.expect("FOO-0003  Tag the build");
        terminal.expect(" 4 records");
        terminal.send("r");
        terminal.send("r");
        terminal.expect("⏵ release_prep 2");
        terminal.expect_absent("FOO-0003");
        terminal.send("\x1b[H");
        terminal.send("t");
        terminal.expect("⏷ FOO-0001");
        terminal.expect("   FOO-0004  Follow the existing task");
        quit(&mut terminal);
    }

    #[test]
    fn grouping_review_applies_accepted_proposals_and_refolds_the_list() {
        let mut fixture = Fixture::new();
        for arguments in [
            &["task", "add", "FOO", "Draft the notes"][..],
            &["task", "add", "FOO", "Tag the build"],
            &["task", "add", "FOO", "Write the importer", "-b", "FOO-0001"],
        ] {
            let output = fixture.database.command_args(arguments).output().unwrap();
            assert_success(&output, "create grouping fixture task");
        }
        // A hermetic model answers every proposal the same way.
        let tools = fixture.directory.path().join("tools");
        fs::create_dir(&tools).unwrap();
        let claude = tools.join("claude");
        fs::write(
            &claude,
            r#"#!/bin/sh
cat >/dev/null
printf '%s\n' '{"groups":[{"name":"release_prep","members":["FOO-0002","FOO-0003"],"reason":"Both prepare the release."}],"folds":[{"task":"FOO-0004","choice":"independent","reason":"New work that only waits on the parser."}]}'
"#,
        )
        .unwrap();
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", tools.display(), std::env::var("PATH").unwrap());
        fixture
            .database
            .restart_server_with_env(&[("PATH", &path)])
            .unwrap();
        let mut command = fixture.database.command();
        command.args(["tui", "FOO"]);
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(4);
        terminal.expect("⏵ FOO-0001  Existing task +1");
        terminal.send("G");
        terminal.expect("Ask the grouping model about FOO?");
        terminal.send("y\r");
        terminal.expect("Grouping proposals · FOO");
        terminal.expect("2 of 2 accepted");
        terminal.expect("[x] new group release_prep · 2 tasks");
        terminal.expect("Both prepare the release.");
        terminal.expect("FOO-0003  Tag the build");
        terminal.expect("[x] FOO-0004 keeps its own row (independent)");
        terminal.send("\x13");
        terminal.expect("Apply 1 group and 1 fold choice to FOO?");
        terminal.send("y\r");
        terminal.expect("Applied 1 group and 1 fold choice in FOO.");
        terminal.expect("⏵ release_prep 2  FOO-0002 Draft the notes");
        terminal.expect_absent("Existing task +1");
        terminal.expect("FOO-0004  Write the importer");
        quit(&mut terminal);
    }

    #[tokio::test]
    async fn task_cap_applies_after_status_and_order_and_refreshes_each_filter() {
        let fixture = Fixture::new();
        for (number, status) in (2..=60)
            .map(|number| (number, "active"))
            .chain((61..=70).map(|number| (number, "done")))
        {
            fs::write(fixture.directory.path().join(format!("tasks/FOO-{number:04}.md")), format!("---\nid: FOO-{number:04}\ntitle: Task {number}\nstatus: {status}\n---\nSaved body\n")).unwrap();
        }
        let _claim = fixture.database.claim_task("FOO-0001").await.unwrap();
        let mut command = fixture.database.command();
        command.args(["tui", "FOO"]);
        let mut terminal = Terminal::spawn(command);
        terminal.expect("50 records  +10 hidden");
        terminal.expect("●  FOO-0001");
        terminal.expect("FOO-0060");
        terminal.send("\x1b[F");
        terminal.expect("FOO-0012");
        terminal.send("S");
        terminal.expect_records(0);
        terminal.send("S");
        terminal.expect_records(10);
        terminal.expect("FOO-0070");
        terminal.send("S");
        terminal.expect_records(0);
        terminal.send("S");
        terminal.expect("50 records  +20 hidden");
        fixture
            .database
            .write_user_config("default_sort_order = \"id:asc\"\n")
            .unwrap();
        terminal.send("R");
        terminal.expect("FOO-0001");
        terminal.send("\x1b[F");
        terminal.expect("FOO-0050");
        terminal
            .session
            .get_process_mut()
            .set_window_size(45, 30)
            .unwrap();
        terminal.parser.screen_mut().set_size(30, 45);
        terminal.expect("50/50  +20  live");
        quit(&mut terminal);
    }

    #[test]
    fn startup_infers_project_directories_and_respects_explicit_scope() {
        let fixture = Fixture::new();
        let root = fixture.directory.path();
        let other_source = root.join("other-source");
        let other_tasks = root.join("other-tasks");
        fs::create_dir_all(&other_source).unwrap();
        fs::create_dir_all(&other_tasks).unwrap();
        fs::create_dir_all(root.join("source/nested")).unwrap();
        fixture.database.add_directory_project(
            &"BAR".parse().unwrap(),
            "other-contract",
            &other_source,
            &other_tasks,
        );
        let output = fixture
            .database
            .command()
            .args(["task", "add", "BAR", "Other project task"])
            .output()
            .unwrap();
        assert_success(&output, "create other project task");
        for (directory, argument, expected, count) in [
            ("tasks", None, "FOO", 1),
            ("source", None, "FOO", 1),
            ("source/nested", None, "FOO", 1),
            ("", None, "all projects", 2),
            ("source", Some("BAR"), "BAR", 1),
        ] {
            let mut command = fixture.database.command();
            command.arg("tui").current_dir(root.join(directory));
            if let Some(project) = argument {
                command.arg(project);
            }
            let mut terminal = Terminal::spawn(command);
            terminal.expect_records(count);
            terminal.expect(&format!("{expected}  active"));
            quit(&mut terminal);
        }

        let mut command = fixture.database.command();
        command.arg("tui").current_dir(root.join("source"));
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(1);
        terminal.send("p");
        terminal.expect("Project · Enter selects");
        terminal.send("\r");
        terminal.expect_records(2);
        terminal.expect("all projects  active");
        let output = fixture
            .database
            .command()
            .args(["task", "add", "BAR", "New task after opening the TUI"])
            .output()
            .unwrap();
        assert_success(&output, "create task for global refresh");
        terminal.expect("New task after opening the TUI");
        terminal.send("R");
        terminal.expect_records(3);
        terminal.expect("all projects  active");
        quit(&mut terminal);
    }

    #[test]
    fn launching_without_a_task_starts_browsing_until_search_is_requested() {
        let fixture = Fixture::new();
        let output = fixture
            .database
            .command_args(&["task", "add", "FOO", "Second task"])
            .output()
            .unwrap();
        assert_success(&output, "create a second task");
        for target in [None, Some("FOO")] {
            let mut command = fixture.database.command();
            command
                .arg("tui")
                .current_dir(fixture.directory.path().join("source"));
            if let Some(target) = target {
                command.arg(target);
            }
            let mut terminal = Terminal::spawn(command);
            terminal.expect_records(2);
            terminal.expect("o actions");
            terminal.expect_absent(SEARCH_HINT);
            terminal.send("jo");
            terminal.expect("Actions · FOO-0001");
            terminal.send("\x1b");
            terminal.expect("o actions");
            terminal.send("/foo2");
            terminal.expect(SEARCH_HINT);
            terminal.expect("1 of 2");
            terminal.send("\r");
            terminal.expect_absent(SEARCH_HINT);
            terminal.send("o");
            terminal.expect("Actions · FOO-0002");
            terminal.send("\x1b");
            terminal.expect("o actions");
            quit(&mut terminal);
        }
    }

    #[test]
    fn compact_task_search_selects_the_exact_id_and_keeps_content_search() {
        let fixture = Fixture::new();
        for _ in 2..=12 {
            let output = fixture
                .database
                .command()
                .args(["task", "add", "FOO", "foo1 unrelated title"])
                .output()
                .unwrap();
            assert_success(&output, "create similar task IDs");
        }
        let mut command = fixture.database.command();
        command.args(["tui", "FOO"]);
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(12);
        terminal.send("j/foo1\ro");
        terminal.expect("Actions · FOO-0001");
        terminal.send("\x1b");
        terminal.expect("o actions");
        terminal.send("/\x01\x0bSaved search marker");
        terminal.expect("No matching records");
        terminal.send("\x07");
        terminal.expect("contents / ");
        terminal.expect("1 of 12");
        terminal.send("\r");
        quit(&mut terminal);
    }

    /// Stays resident like nvim: after the UI attaches, each `nvim_exec_lua` open shows one grid
    /// line, and each `<C-q>` sent through `nvim_input` appends to `FAKE_NVIM_RECORD` and reports
    /// the edit done. `qall!` exits. Every step is logged beside the script.
    const FAKE_NVIM: &str = r#"#!/bin/bash
set -u
export LC_ALL=C
log="$(dirname "$0")/nvim-log"
printf 'started %s\n' "$*" >> "$log"
wait_for() {
  local needle=$1 window='' character
  while IFS= read -r -N 1 -d '' character; do
    window="$window$character"
    (( ${#window} > 64 )) && window="${window: -32}"
    if [[ $window == *'qall!'* ]]; then
      printf 'quit\n' >> "$log"
      exit 0
    fi
    [[ $window == *"$needle"* ]] && return 0
  done
  exit 3
}
wait_for nvim_ui_attach
while true; do
  wait_for nvim_exec_lua
  printf 'opened\n' >> "$log"
  printf '\x93\x02\xa6redraw\x93\x92\xabgrid_resize\x93\x01\x14\x01\x92\xa9grid_line\x94\x01\x00\x00\x91\x91\xa9fake nvim\x92\xa5flush\x90'
  wait_for $'\xa5<C-q>'
  printf '\n- saved inline\n' >> "$FAKE_NVIM_RECORD"
  printf '\x93\x02\xb0inline_edit_done\x90'
done
"#;

    #[test]
    fn resident_nvim_keeps_escape_in_the_editor_and_control_q_saves_and_returns() {
        let fixture = Fixture::new();
        let tools = fixture.directory.path().join("tools");
        fs::create_dir(&tools).unwrap();
        let nvim = tools.join("nvim");
        fs::write(&nvim, FAKE_NVIM).unwrap();
        fs::set_permissions(&nvim, fs::Permissions::from_mode(0o755)).unwrap();
        let record = fixture.directory.path().join("tasks/FOO-0001.md");
        let mut command = fixture.database.command();
        command
            .args(["tui", "FOO"])
            .env("FAKE_NVIM_RECORD", &record)
            .env(
                "PATH",
                format!("{}:{}", tools.display(), std::env::var("PATH").unwrap()),
            );
        let mut terminal = Terminal::spawn(command);
        terminal.expect_records(1);
        terminal.send("l");
        terminal.expect("l show list");
        for iteration in 0..2 {
            terminal.send("\r");
            terminal.expect("Ctrl-q in normal mode saves and returns");
            terminal.expect("fake nvim");
            terminal.expect("editing FOO-0001");
            if iteration == 1 {
                terminal
                    .session
                    .get_process_mut()
                    .set_window_size(45, 18)
                    .unwrap();
                terminal.parser.screen_mut().set_size(18, 45);
                terminal.expect("ctrl-q normal: save/return");
                terminal.click("Editing FOO-0001");
                terminal.expect("Message");
                terminal.expect("Editing FOO-0001 in nvim. Ctrl-q in normal");
                terminal.expect("mode saves and returns; :q! discards.");
                terminal.send("\x1b");
                terminal.expect("ctrl-q normal: save/return");
            }
            terminal.send("q\x1b[27u\x1b[27u\x1b[27u");
            terminal.expect("editing FOO-0001");
            terminal.send("\x11");
            terminal.expect("Finished editing FOO-0001");
        }
        terminal
            .session
            .get_process_mut()
            .set_window_size(140, 40)
            .unwrap();
        terminal.parser.screen_mut().set_size(40, 140);
        terminal.expect("- saved inline");
        let task = task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap();
        assert_eq!(
            task["body"]
                .as_str()
                .unwrap()
                .matches("- saved inline")
                .count(),
            2
        );
        quit(&mut terminal);
        assert_eq!(
            fs::read_to_string(tools.join("nvim-log")).unwrap(),
            "started --embed\nopened\nopened\nquit\n"
        );
    }

    #[test]
    fn task_argument_edits_that_task_inline_and_browses_its_status() {
        let fixture = Fixture::new();
        for arguments in [
            &["task", "add", "FOO", "Second task"][..],
            &["task", "backlog", "FOO-0001"],
        ] {
            let output = fixture.database.command().args(arguments).output().unwrap();
            assert_success(&output, "prepare the task argument fixture");
        }
        let tools = fixture.directory.path().join("tools");
        fs::create_dir(&tools).unwrap();
        let nvim = tools.join("nvim");
        fs::write(&nvim, FAKE_NVIM).unwrap();
        fs::set_permissions(&nvim, fs::Permissions::from_mode(0o755)).unwrap();
        let mut command = fixture.database.command();
        command
            .args(["tui", "foo1"])
            .env(
                "FAKE_NVIM_RECORD",
                fixture.directory.path().join("tasks/FOO-0001.md"),
            )
            .env(
                "PATH",
                format!("{}:{}", tools.display(), std::env::var("PATH").unwrap()),
            );
        let mut terminal = Terminal::spawn(command);
        terminal.expect("Ctrl-q in normal mode saves and returns");
        terminal.expect("fake nvim");
        terminal.expect("editing FOO-0001");
        terminal.send("\x11");
        terminal.expect("Finished editing FOO-0001");
        terminal.expect("- saved inline");
        terminal.expect_record_order(&["FOO-0001"]);
        quit(&mut terminal);
    }

    #[test]
    fn former_editor_shortcuts_keep_tasks_notes_and_drafts_in_the_tui() {
        let fixture = Fixture::new();
        let editor = fixture.directory.path().join("test editor");
        fs::write(&editor, "#!/bin/sh\ntouch \"$0-started\"\n").unwrap();
        fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
        let mut terminal = fixture.spawn(Some(&editor));
        terminal.send("eo");
        terminal.expect("Change effort");
        assert!(
            !terminal
                .parser
                .screen()
                .contents()
                .contains("external editor")
        );
        terminal.send("\x1b");
        terminal.expect("o actions");
        terminal.send("n");
        terminal.expect("New note");
        terminal.send("Terminal note\x05\tSaved note body\x05\x13");
        terminal.expect("Created note FOO-NOTE-0001");
        terminal.expect_records(2);
        terminal.send("/FOO-NOTE-0001\r");
        terminal.expect("1 of 2");
        terminal.send("e?");
        terminal.expect("Keyboard");
        terminal.send("\x1b");
        terminal.expect("o actions");
        quit(&mut terminal);
        assert!(!editor.with_file_name("test editor-started").exists());
        let note =
            fs::read_to_string(fixture.directory.path().join("tasks/FOO-NOTE-0001.md")).unwrap();
        assert!(note.contains("# Terminal note"));
        assert!(note.contains("Saved note body"));
    }

    #[test]
    fn creates_template_task_and_note_and_completes_with_report() {
        let fixture = Fixture::new();
        fixture.database.write_user_config("[task_body]\npreset = 'contract'\n[task_body.presets.contract]\nsections = [{marker='/g', title='Terminal goals', level=3}]\n").unwrap();
        let mut session = fixture.spawn(None);
        session.send("T");
        session.expect("New task");
        session.send("Created through TUI\tWritten in the TUI\r");
        session.send("\x13");
        session.expect("Created FOO-0002");
        session.expect_records(2);
        let task = task_json(&fixture.database, &task_id("FOO-0002").unwrap()).unwrap();
        let body = task["body"].as_str().unwrap();
        assert!(body.contains("### Terminal goals"));
        assert!(body.contains("Written in the TUI"));
        session.send("/foo2\rD");
        session.expect("Complete FOO-0002");
        session.send("Verified terminal workflow\tbase..tip\x13");
        session.expect("Completed FOO-0002");
        session.expect("0 of 1");
        let task = task_json(&fixture.database, &task_id("FOO-0002").unwrap()).unwrap();
        assert_eq!(task["status"], "done");
        assert!(
            task["body"]
                .as_str()
                .unwrap()
                .contains("Verified terminal workflow")
        );
        assert_eq!(task["commits"], "base..tip");
        session.send("n");
        session.expect("New note");
        session.send("Terminal note\tSaved note body\x13");
        session.expect("Created note FOO-NOTE-0001");
        let note =
            fs::read_to_string(fixture.directory.path().join("tasks/FOO-NOTE-0001.md")).unwrap();
        assert!(note.contains("# Terminal note"));
        assert!(note.contains("Saved note body"));
        quit(&mut session);
    }

    #[test]
    fn metadata_conflict_retains_edits_and_refresh_preserves_concurrent_title() {
        let fixture = Fixture::new();
        let mut session = fixture.spawn(None);
        session.send("m");
        session.expect("Edit FOO-0001");
        let output = fixture
            .database
            .command()
            .args([
                "task",
                "edit",
                "FOO-0001",
                "--title",
                "Changed outside the TUI",
            ])
            .output()
            .unwrap();
        assert_success(&output, "concurrent title edit");
        session.send("\tretained_tag\x13");
        session.expect("Draft retained");
        let task = task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap();
        assert_eq!(task["title"], "Changed outside the TUI");
        assert!(task["tags"].is_null());
        session.send("\x1b[15~");
        session.expect("Saved FOO-0001 is active");
        session.expect("Changed outside the TUI");
        session.send("\r");
        session.expect("Saved state inspected");
        session.send("\x13");
        session.expect("Updated FOO-0001");
        let task = task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap();
        assert_eq!(task["title"], "Changed outside the TUI");
        assert_eq!(task["tags"], serde_json::json!(["retained_tag"]));
        quit(&mut session);
    }

    #[test]
    fn exports_marked_references_after_the_server_stops() {
        let fixture = Fixture::new();
        let path = fixture.directory.path().join("references.md");
        let existing = fixture.directory.path().join("existing.md");
        fs::write(&existing, "keep existing text").unwrap();
        let mut terminal = fixture.spawn(None);
        drop(fixture.database);
        terminal.send(" x");
        terminal.expect("Export task references");
        terminal.send(&format!("{}\x13", existing.display()));
        terminal.expect("Draft retained. Choose a new path");
        terminal.send("\x01\x0b");
        terminal.send(&format!("{}\x13", path.display()));
        terminal.expect("Exported references");
        assert_eq!(fs::read_to_string(path).unwrap(), "[[FOO-0001]]\n");
        assert_eq!(fs::read_to_string(existing).unwrap(), "keep existing text");
        quit(&mut terminal);
    }
}
