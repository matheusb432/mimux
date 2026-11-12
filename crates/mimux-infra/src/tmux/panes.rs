//! Lists, reads, and types into the panes of this machine's tmux sessions.

use std::{collections::HashMap, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::TerminalPaneClient;
use mimux_models::{
    SessionName,
    files::AbsolutePath,
    terminal::{
        TerminalCaptureLineCount, TerminalPane, TerminalPaneForegroundGroup, TerminalPaneInput,
        TerminalSessionPanes,
    },
    terminal_activity::{TerminalPaneId, TerminalTitle},
};

use super::{
    Tmux,
    activity::{run_inspection, run_inspection_within},
};
use crate::multiplexer::driver::MultiplexerDriver as _;

const LISTING_DURATION_MAX: Duration = Duration::from_secs(2);
const LISTING_PANES_MAX: usize = 8192;
const CAPTURE_DURATION_MAX: Duration = Duration::from_secs(5);
/// Bounds what a capture prints, above what callers keep of it once they trim line ends and
/// earlier lines.
const CAPTURE_OUTPUT_BYTES_MAX: u64 = 16 * 1024 * 1024;
const SEND_DURATION_MAX: Duration = Duration::from_secs(2);
/// Claude Code's question dialog misreads keys that arrive together, so each keystroke goes in
/// its own `send-keys` this long after the one before; 50 ms sufficed in a disposable session.
pub(super) const KEYSTROKE_INTERVAL: Duration = Duration::from_millis(80);
/// Lists every pane, ending with its directory, which may hold tabs, after its title, which tmux
/// keeps free of them. tmux titles an untitled pane with the host name, which names no program.
const LISTING_FORMAT: &str = "#{pane_id}\t#{session_name}\t#{session_attached}\t\
     #{window_index}\t#{&&:#{window_active},#{pane_active}}\t#{pane_pid}\t\
     #{pane_current_command}\t#{default-shell}\t\
     #{?#{==:#{pane_title},#{host}},,#{pane_title}}\t#{pane_current_path}";
const LISTING_FIELDS: usize = 10;

/// Reads every session's panes from `list-panes -a` lines in [`LISTING_FORMAT`], grouping them
/// by session in the order tmux lists them and skipping sessions whose names Mimux cannot
/// address.
fn parse_listing(output: &[u8]) -> anyhow::Result<Vec<TerminalSessionPanes>> {
    let output = std::str::from_utf8(output).context("tmux listed panes in non-UTF-8 text")?;
    let mut sessions: Vec<TerminalSessionPanes> = Vec::new();
    let mut positions: HashMap<SessionName, usize> = HashMap::new();
    for (index, line) in output.lines().enumerate() {
        anyhow::ensure!(
            index < LISTING_PANES_MAX,
            "tmux listed more than {LISTING_PANES_MAX} panes"
        );
        let fields = line.splitn(LISTING_FIELDS, '\t').collect::<Vec<_>>();
        let &[
            pane_id,
            session_name,
            attached_clients,
            window_index,
            active,
            pid,
            foreground_command,
            default_shell,
            title,
            current_directory,
        ] = fields.as_slice()
        else {
            anyhow::bail!("tmux listed a pane without every field: {line:?}");
        };
        let Ok(session_name) = SessionName::try_new(session_name.to_owned()) else {
            continue;
        };
        let pane = TerminalPane {
            id: pane_id
                .strip_prefix('%')
                .and_then(|digits| super::parse_pane_number(digits.as_bytes()))
                .with_context(|| format!("tmux listed an invalid pane id {pane_id:?}"))?,
            window_index: window_index
                .parse()
                .with_context(|| format!("tmux listed an invalid window index {window_index:?}"))?,
            active: match active {
                "1" => true,
                "0" => false,
                _ => anyhow::bail!("tmux listed an invalid active flag {active:?}"),
            },
            pid: pid
                .parse()
                .with_context(|| format!("tmux listed an invalid pane pid {pid:?}"))?,
            foreground_command: foreground_command.to_owned(),
            current_directory: AbsolutePath::try_new(current_directory.into()).ok(),
            title: TerminalTitle::from_text(title),
            default_shell: AbsolutePath::try_new(default_shell.into()).ok(),
            foreground_group: TerminalPaneForegroundGroup::Unknown,
        };
        let attached_clients = attached_clients.parse().with_context(|| {
            format!("tmux listed an invalid attached-client count {attached_clients:?}")
        })?;
        if let Some(session) = positions
            .get(&session_name)
            .and_then(|position| sessions.get_mut(*position))
        {
            session.panes.push(pane);
            continue;
        }
        positions.insert(session_name.clone(), sessions.len());
        sessions.push(TerminalSessionPanes {
            session_name,
            attached_clients,
            panes: vec![pane],
        });
    }
    Ok(sessions)
}

/// Tells each pane's foreground group from `/proc/<pid>/stat`, whose `tpgid` names the process
/// group leading the terminal of the pane's process.
#[cfg(target_os = "linux")]
fn read_foreground_groups(sessions: &mut [TerminalSessionPanes]) {
    for pane in sessions.iter_mut().flat_map(|session| &mut session.panes) {
        let group = std::fs::read_to_string(format!("/proc/{}/stat", pane.pid))
            .ok()
            .and_then(|stat| stat_terminal_group(&stat));
        pane.foreground_group = match group {
            Some(group) if group == pane.pid => TerminalPaneForegroundGroup::Pane,
            Some(_) => TerminalPaneForegroundGroup::Other,
            None => TerminalPaneForegroundGroup::Unknown,
        };
    }
}

/// The `tpgid` of a `/proc/<pid>/stat` line: the sixth field after the command, whose last `)`
/// ends it since the command may hold spaces and parentheses. A process without a terminal has
/// none.
#[cfg(any(target_os = "linux", test))]
fn stat_terminal_group(stat: &str) -> Option<u32> {
    let (_, fields) = stat.rsplit_once(')')?;
    let group: i64 = fields.split_whitespace().nth(5)?.parse().ok()?;
    u32::try_from(group).ok().filter(|group| *group > 0)
}

fn pane_target(pane: TerminalPaneId) -> String {
    format!("%{}", pane.get())
}

/// The tmux client arguments that print `pane`'s text without escape sequences, joining wrapped
/// lines, from `history_lines` up its history or from its screen's top.
fn capture_arguments(
    pane: TerminalPaneId,
    history_lines: Option<TerminalCaptureLineCount>,
) -> Vec<String> {
    let mut arguments = ["-u", "capture-pane", "-p", "-J", "-t"]
        .map(str::to_owned)
        .to_vec();
    arguments.push(pane_target(pane));
    if let Some(lines) = history_lines {
        arguments.extend(["-S".to_owned(), format!("-{}", lines.get())]);
    }
    arguments
}

/// The tmux client arguments of each `send-keys` that types `input` into `pane`, in order. Each
/// part goes in its own `send-keys`, as answers do, so a program that reads input arriving
/// together as one paste still reads the keys and Enter after the text as keys.
fn input_arguments(pane: TerminalPaneId, input: &TerminalPaneInput) -> Vec<Vec<String>> {
    let target = pane_target(pane);
    let send = |keys: &[&str]| {
        ["send-keys", "-t", target.as_str()]
            .iter()
            .chain(keys)
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    let mut invocations = Vec::new();
    if let Some(text) = input.text() {
        invocations.push(send(&[
            "-l",
            "--",
            &escape_trailing_semicolon(text.as_ref()),
        ]));
    }
    for key in input.keys() {
        invocations.push(send(&[&key.to_string()]));
    }
    if input.submit() {
        invocations.push(send(&["Enter"]));
    }
    invocations
}

/// Runs one tmux client with `arguments` on the default server.
pub(super) async fn send(tmux: &Tmux, arguments: Vec<String>) -> anyhow::Result<()> {
    // Dropping the caller's nested `TMUX` keeps this on the server the panes run on.
    let mut command = tokio::process::Command::from(tmux.command(None));
    command.args(arguments);
    let output = run_inspection(command, SEND_DURATION_MAX, |_, _| false)
        .await
        .context("running tmux send-keys")?;
    anyhow::ensure!(
        output.status.success(),
        "tmux send-keys failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// tmux ends a command at an argument's trailing `;` unless a backslash precedes it, and then
/// keeps the `;` in place of the backslash.
pub(super) fn escape_trailing_semicolon(text: &str) -> String {
    text.strip_suffix(';')
        .map_or_else(|| text.to_owned(), |head| format!("{head}\\;"))
}

impl TerminalPaneClient for Tmux {
    async fn list_panes(&self) -> anyhow::Result<Vec<TerminalSessionPanes>> {
        // Dropping the caller's nested `TMUX` keeps this on the socket the no-server rule probes.
        let mut command = tokio::process::Command::from(self.command(None));
        command
            .args(["-N", "-u", "list-panes", "-a", "-F", LISTING_FORMAT])
            .env("LC_ALL", "C");
        let output = run_inspection(command, LISTING_DURATION_MAX, |status, _| {
            self.exit_means_no_server(status)
        })
        .await
        .context("running tmux list-panes")?;
        if output.failure_expected {
            return Ok(Vec::new());
        }
        anyhow::ensure!(
            output.status.success(),
            "tmux list-panes failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let sessions = parse_listing(&output.stdout)?;
        #[cfg(target_os = "linux")]
        let sessions = tokio::task::spawn_blocking(move || {
            let mut sessions = sessions;
            read_foreground_groups(&mut sessions);
            sessions
        })
        .await
        .context("reading the panes' foreground groups")?;
        Ok(sessions)
    }

    async fn capture_pane(
        &self,
        pane: TerminalPaneId,
        history_lines: Option<TerminalCaptureLineCount>,
    ) -> anyhow::Result<String> {
        let mut command = tokio::process::Command::from(self.command(None));
        command
            .args(capture_arguments(pane, history_lines))
            .env("LC_ALL", "C");
        let output = run_inspection_within(
            command,
            CAPTURE_DURATION_MAX,
            CAPTURE_OUTPUT_BYTES_MAX,
            |_, _| false,
        )
        .await
        .context("running tmux capture-pane")?;
        anyhow::ensure!(
            output.status.success(),
            "tmux capture-pane failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    async fn send_input(
        &self,
        pane: TerminalPaneId,
        input: &TerminalPaneInput,
    ) -> anyhow::Result<()> {
        for (index, arguments) in input_arguments(pane, input).into_iter().enumerate() {
            if index > 0 {
                tokio::time::sleep(KEYSTROKE_INTERVAL).await;
            }
            send(self, arguments).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::terminal::{TerminalCommandLine, TerminalInputKey, TerminalInputText};

    use super::*;

    #[test]
    fn listings_group_panes_by_session_and_skip_names_mimux_cannot_address() {
        let listing = "%0\twork\t1\t0\t0\t11\tzsh\t/usr/bin/zsh\t\t/home/ana/projects\n\
                       %3\twork\t1\t1\t1\t12\tcargo\t/usr/bin/zsh\tbuild all\t/home/ana/my\twork\n\
                       %4\tbad.name\t0\t0\t1\t13\tzsh\t/usr/bin/zsh\t\t/home/ana\n\
                       %9\tother\t0\t2\t1\t14\t\t\t\t\n";
        let sessions = parse_listing(listing.as_bytes()).unwrap();
        let names = sessions
            .iter()
            .map(|session| (session.session_name.as_ref(), session.attached_clients))
            .collect::<Vec<_>>();
        assert_eq!(names, [("work", 1), ("other", 0)]);
        let build = &sessions[0].panes[1];
        assert_eq!(
            (build.id.get(), build.window_index, build.active, build.pid),
            (3, 1, true, 12)
        );
        assert_eq!(build.foreground_command, "cargo");
        assert_eq!(
            build.title.as_ref().map(TerminalTitle::as_ref),
            Some("build all")
        );
        assert_eq!(
            build.current_directory.as_ref().map(AbsolutePath::as_path),
            Some(std::path::Path::new("/home/ana/my\twork"))
        );
        assert_eq!(
            build.default_shell.as_ref().map(AbsolutePath::as_path),
            Some(std::path::Path::new("/usr/bin/zsh"))
        );
        let bare = &sessions[1].panes[0];
        assert_eq!(
            (&bare.current_directory, &bare.title, &bare.default_shell),
            (&None, &None, &None)
        );
        for invalid in [
            "%0\twork\t1\t0\t0\t11\tzsh\t/usr/bin/zsh\t\n",
            "0\twork\t1\t0\t0\t11\tzsh\t/usr/bin/zsh\t\t/\n",
            "%0\twork\tmany\t0\t0\t11\tzsh\t/usr/bin/zsh\t\t/\n",
            "%0\twork\t1\t0\tyes\t11\tzsh\t/usr/bin/zsh\t\t/\n",
        ] {
            assert!(parse_listing(invalid.as_bytes()).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn stat_lines_name_the_group_leading_the_terminal() {
        assert_eq!(
            stat_terminal_group("41 (zsh) S 40 41 41 34817 41 4194560 0 0"),
            Some(41)
        );
        assert_eq!(
            stat_terminal_group("41 (a) b) (c) S 40 41 41 34817 57 4194560"),
            Some(57)
        );
        for invalid in ["41 (zsh) S 40 41 41 0 -1 0", "41 (zsh) S 40 41", "41 zsh S"] {
            assert_eq!(stat_terminal_group(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn captures_read_plain_joined_text_from_the_screen_or_up_the_history() {
        let pane = TerminalPaneId::new(7);
        assert_eq!(
            capture_arguments(pane, None),
            ["-u", "capture-pane", "-p", "-J", "-t", "%7"]
        );
        assert_eq!(
            capture_arguments(pane, Some(TerminalCaptureLineCount::try_new(120).unwrap())),
            ["-u", "capture-pane", "-p", "-J", "-t", "%7", "-S", "-120"]
        );
    }

    #[test]
    fn input_types_literal_text_then_each_key_then_enter() {
        let input = TerminalPaneInput::try_new(
            Some(TerminalInputText::try_new("-n;".to_owned()).unwrap()),
            vec![
                "C-c".parse::<TerminalInputKey>().unwrap(),
                "PageUp".parse().unwrap(),
            ],
            true,
        )
        .unwrap();
        assert_eq!(
            input_arguments(TerminalPaneId::new(12), &input),
            [
                vec!["send-keys", "-t", "%12", "-l", "--", r"-n\;"],
                vec!["send-keys", "-t", "%12", "C-c"],
                vec!["send-keys", "-t", "%12", "PPage"],
                vec!["send-keys", "-t", "%12", "Enter"],
            ]
        );
        let command =
            TerminalPaneInput::command(TerminalCommandLine::try_new("make".to_owned()).unwrap());
        assert_eq!(
            input_arguments(TerminalPaneId::new(1), &command),
            [
                vec!["send-keys", "-t", "%1", "-l", "--", "make"],
                vec!["send-keys", "-t", "%1", "Enter"],
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_real_pane_lists_runs_typed_commands_and_reads_back_their_output() {
        use crate::tmux::private_server::PrivateTmux;

        let Some(private) = PrivateTmux::new() else {
            eprintln!("skipping native tmux panes: tmux is not installed");
            return;
        };
        private.command(&[
            "new-session",
            "-d",
            "-s",
            "work",
            "-x",
            "60",
            "-y",
            "8",
            "sh",
        ]);
        let (_fixture, tmux) = private.client();
        let foreground = || async {
            let pane = tmux.list_panes().await.unwrap()[0].panes[0].clone();
            (pane.foreground_command.clone(), pane.runs_shell())
        };
        let sessions = tmux.list_panes().await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].session_name.as_ref(), "work");
        assert_eq!(sessions[0].attached_clients, 0);
        let pane = &sessions[0].panes[0];
        assert!(pane.active && pane.runs_shell(), "{pane:?}");
        let pane = pane.id;

        let line = |text: &str| {
            TerminalPaneInput::command(TerminalCommandLine::try_new(text.to_owned()).unwrap())
        };
        for index in 1..=12 {
            tmux.send_input(pane, &line(&format!("echo row-{index}")))
                .await
                .unwrap();
        }
        tmux.send_input(pane, &line("echo mimux-$((6 * 7))"))
            .await
            .unwrap();
        let screen = within_two_seconds(|| async {
            let screen = tmux.capture_pane(pane, None).await.unwrap();
            screen
                .lines()
                .any(|line| line == "mimux-42")
                .then_some(screen)
        })
        .await;
        assert!(!screen.contains("row-1\n"), "{screen}");
        let history = tmux
            .capture_pane(pane, Some(TerminalCaptureLineCount::try_new(40).unwrap()))
            .await
            .unwrap();
        assert!(history.lines().any(|line| line == "row-1"), "{history}");

        // Only Linux tells a script that a shell runs apart from the shell itself.
        let script_runs = || async {
            let (command, shell) = foreground().await;
            (command == "sh" && !shell).then_some(())
        };
        let shell_waits = || async { foreground().await.1.then_some(()) };
        if cfg!(target_os = "linux") {
            tmux.send_input(pane, &line("sh -c 'read answer'"))
                .await
                .unwrap();
            within_two_seconds(script_runs).await;
            tmux.send_input(pane, &line("done")).await.unwrap();
            within_two_seconds(shell_waits).await;
        }

        tmux.send_input(pane, &line("sleep 30")).await.unwrap();
        within_two_seconds(|| async {
            let (command, shell) = foreground().await;
            (command == "sleep" && !shell).then_some(())
        })
        .await;
        let interrupt =
            TerminalPaneInput::try_new(None, vec!["C-c".parse().unwrap()], false).unwrap();
        tmux.send_input(pane, &interrupt).await.unwrap();
        within_two_seconds(|| async {
            let (command, shell) = foreground().await;
            (command == "sh" && shell).then_some(())
        })
        .await;
    }

    /// Polls `check` until it returns a value, for at most two seconds.
    #[cfg(unix)]
    async fn within_two_seconds<T, F: Future<Output = Option<T>>>(check: impl Fn() -> F) -> T {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(value) = check().await {
                return value;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the pane did not reach the expected state in time"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}
