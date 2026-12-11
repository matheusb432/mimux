//! The JSON that `hc --json` prints, decoded at the adapter's boundary.

use std::{
    path::{Path, PathBuf},
    process::Output,
};

use mimux_models::{
    SessionName,
    files::AbsolutePath,
    resource_monitors::{
        ProcessId,
        reading::{HerdrCoreReading, PaneReading},
    },
    terminal::{TerminalPane, TerminalPaneForegroundGroup, TerminalSessionPanes},
    terminal_activity::{TerminalPaneId, TerminalTitle},
};
use serde::{Deserialize, de::DeserializeOwned};

use super::terminal_name::HerdrTerminalName;

/// What one `hc` command answered: its result, or the failure it printed instead.
#[derive(Debug)]
pub(super) enum HerdrCoreReply<T> {
    Answered(T),
    Failed(HerdrCoreFailure),
}

/// A failure `hc` reported as `{"error": {"kind": ..., "message": ...}}`.
#[derive(Debug, Deserialize)]
pub(super) struct HerdrCoreFailure {
    kind: HerdrCoreFailureKind,
    message: String,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum HerdrCoreFailureKind {
    NotFound,
    #[serde(other)]
    Other,
}

impl HerdrCoreFailure {
    pub(super) fn is_not_found(&self) -> bool {
        self.kind == HerdrCoreFailureKind::NotFound
    }

    pub(super) fn message(&self) -> &str {
        &self.message
    }
}

#[derive(Deserialize)]
struct FailureEnvelope {
    error: HerdrCoreFailure,
}

/// Decodes a finished `hc --json` command, which prints its answer on stdout and, when it exits
/// unsuccessfully, its failure on stderr.
pub(super) fn decode_reply<T: DeserializeOwned>(
    output: &Output,
) -> Result<HerdrCoreReply<T>, serde_json::Error> {
    if output.status.success() {
        return serde_json::from_slice(&output.stdout).map(HerdrCoreReply::Answered);
    }
    serde_json::from_slice::<FailureEnvelope>(&output.stderr)
        .map(|envelope| HerdrCoreReply::Failed(envelope.error))
}

/// `hc ls --json`: the live terminals of this core and of the machines it added.
#[derive(Debug, Deserialize)]
pub(super) struct TerminalListing {
    terminals: Vec<ListedTerminal>,
}

#[derive(Debug, Deserialize)]
struct ListedTerminal {
    /// `t7` for this machine's terminals, `machine/t7` for another machine's.
    address: String,
    name: Option<String>,
    state: TerminalState,
    /// The directory it started in.
    cwd: Option<PathBuf>,
    /// The program it started, usually the configured shell.
    pid: Option<u32>,
    #[serde(default)]
    argv: Vec<String>,
    title: Option<String>,
    foreground: Option<ForegroundProcess>,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum TerminalState {
    Live,
    #[serde(other)]
    Ended,
}

impl TerminalListing {
    /// The names of this machine's live, named terminals.
    pub(super) fn local_live_names(self) -> Vec<String> {
        self.terminals
            .into_iter()
            .filter(|terminal| terminal.state == TerminalState::Live)
            .filter(|terminal| !terminal.address.contains('/'))
            .filter_map(|terminal| terminal.name)
            .collect()
    }

    /// One session per live terminal of this machine that a session name addresses, in
    /// herdr-core's order, each with its terminal as its one pane.
    pub(super) fn local_panes(self) -> Vec<TerminalSessionPanes> {
        self.terminals
            .into_iter()
            .filter_map(ListedTerminal::into_session_panes)
            .collect()
    }

    /// The program each live terminal of this machine that a session name addresses started, in
    /// herdr-core's order, leaving out those still starting it.
    pub(super) fn local_programs(self) -> Vec<PaneReading> {
        self.terminals
            .into_iter()
            .filter_map(|terminal| {
                let (_, session) = terminal.local_session()?;
                Some(PaneReading {
                    session,
                    pid: ProcessId::new(terminal.pid?),
                })
            })
            .collect()
    }
}

impl ListedTerminal {
    /// Its address and the session naming it, when it is a live terminal of this machine that a
    /// session name addresses.
    fn local_session(&self) -> Option<(TerminalPaneId, SessionName)> {
        if self.state != TerminalState::Live {
            return None;
        }
        let id = TerminalPaneId::from_herdr_core_address(&self.address)?;
        let session_name = SessionName::try_new(self.name.clone()?).ok()?;
        HerdrTerminalName::try_from(&session_name).ok()?;
        Some((id, session_name))
    }

    fn into_session_panes(self) -> Option<TerminalSessionPanes> {
        let (id, session_name) = self.local_session()?;
        let program = launched_program(&self.argv);
        let launched_name = || program.map(|program| program_name(program).to_owned());
        // hc reads a terminal's foreground about twice a second, so a new one has none yet, and
        // one it read while a launcher ran keeps that launcher's name after the launcher ran the
        // program in the terminal's own process; either way the terminal runs that program.
        let foreground = match self.foreground {
            None => ForegroundProcess {
                name: launched_name(),
                ..ForegroundProcess::default()
            },
            Some(foreground) if foreground.is_launcher_of(self.pid) => ForegroundProcess {
                name: launched_name().or(foreground.name),
                ..foreground
            },
            Some(foreground) => foreground,
        };
        let foreground_group = match (foreground.pid, self.pid) {
            (Some(group), Some(pid)) if u32::try_from(group).is_ok_and(|group| group == pid) => {
                TerminalPaneForegroundGroup::Pane
            }
            (Some(_), Some(_)) => TerminalPaneForegroundGroup::Other,
            _ => TerminalPaneForegroundGroup::Unknown,
        };
        let pane = TerminalPane {
            id,
            window_index: 0,
            active: true,
            pid: self.pid.unwrap_or_default(),
            foreground_command: foreground.name.unwrap_or_default(),
            current_directory: foreground
                .cwd
                .or(self.cwd)
                .and_then(|directory| AbsolutePath::try_new(directory).ok()),
            title: self.title.as_deref().and_then(TerminalTitle::from_text),
            default_shell: program.and_then(|program| AbsolutePath::try_new(program.into()).ok()),
            foreground_group,
        };
        Some(TerminalSessionPanes {
            session_name,
            // herdr-core does not count a terminal's viewers.
            attached_clients: 0,
            panes: vec![pane],
        })
    }
}

/// Programs that run the program their arguments name in their own process, as
/// `systemd-run --scope -- zsh` runs zsh, so a terminal started through one runs that program.
const PROGRAM_LAUNCHERS: [&str; 4] = ["env", "nohup", "setsid", "systemd-run"];

/// The program a terminal's `argv` runs once its launchers ran it: past each of
/// [`PROGRAM_LAUNCHERS`], the argument after the launcher's `--`, or without one its first
/// argument that is neither an option nor an `env` assignment. herdr-core's `shell` setting starts
/// the shell through `systemd-run` to place it in Mimux's slice.
fn launched_program(argv: &[String]) -> Option<&str> {
    let mut rest = argv;
    loop {
        let (program, arguments) = rest.split_first()?;
        if !PROGRAM_LAUNCHERS.contains(&program_name(program)) {
            return Some(program);
        }
        let start = match arguments.iter().position(|argument| argument == "--") {
            Some(separator) => separator + 1,
            None => arguments
                .iter()
                .position(|argument| !argument.starts_with('-') && !argument.contains('='))?,
        };
        rest = &arguments[start..];
    }
}

/// The file name of `program`, a path or a bare name.
fn program_name(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
}

/// The API's `server.status`, reduced to the core's process and its holders'.
#[derive(Debug, Deserialize)]
pub(super) struct CoreStatus {
    pid: u32,
    /// Every holder: after an update, older ones run their terminals to the end.
    holders: Vec<HolderStatus>,
}

#[derive(Debug, Deserialize)]
struct HolderStatus {
    pid: u32,
}

impl CoreStatus {
    /// The core and its holders, with the programs `listing` names.
    pub(super) fn into_resource_reading(self, listing: TerminalListing) -> HerdrCoreReading {
        HerdrCoreReading {
            core_pid: ProcessId::new(self.pid),
            holder_pids: self
                .holders
                .into_iter()
                .map(|holder| ProcessId::new(holder.pid))
                .collect(),
            terminals: listing.local_programs(),
        }
    }
}

/// `hc read <terminal> --json`: the terminal's text, wrapped rows joined.
#[derive(Debug, Deserialize)]
pub(super) struct TerminalText {
    pub(super) text: String,
}

/// `hc get <terminal> --json`, reduced to where and what it runs.
#[derive(Debug, Deserialize)]
pub(super) struct TerminalRecord {
    /// The directory the terminal started in.
    cwd: PathBuf,
    /// The program it started, usually the configured shell.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "only Linux reads the program's process groups")
    )]
    pid: Option<u32>,
    /// What runs in the terminal now, absent while nothing does.
    foreground: Option<ForegroundProcess>,
}

#[derive(Debug, Default, Deserialize)]
struct ForegroundProcess {
    cwd: Option<PathBuf>,
    /// Its name as the OS has it, such as `zsh` or `claude`.
    name: Option<String>,
    /// The foreground process group's leader.
    pid: Option<i64>,
}

impl ForegroundProcess {
    /// Whether this is one of [`PROGRAM_LAUNCHERS`] leading the process `terminal_pid` that the
    /// terminal started, which then runs the program the launcher runs.
    fn is_launcher_of(&self, terminal_pid: Option<u32>) -> bool {
        let leads_terminal_process = matches!(
            (self.pid, terminal_pid),
            (Some(leader), Some(pid)) if u32::try_from(leader).is_ok_and(|leader| leader == pid)
        );
        leads_terminal_process
            && self
                .name
                .as_deref()
                .is_some_and(|name| PROGRAM_LAUNCHERS.contains(&name))
    }
}

impl TerminalRecord {
    /// The foreground program's directory, or the start directory while herdr-core has not read
    /// one.
    pub(super) fn working_directory(self) -> anyhow::Result<AbsolutePath> {
        let directory = self
            .foreground
            .and_then(|foreground| foreground.cwd)
            .unwrap_or(self.cwd);
        AbsolutePath::try_new(directory)
            .map_err(|error| anyhow::anyhow!("herdr-core reported a relative directory: {error:?}"))
    }

    /// The names of the processes in the terminal's foreground, as the OS names them: on Linux,
    /// every process of the group that the terminal's own program reports in the foreground of
    /// its terminal, read now, and otherwise the name herdr-core last read of that group's
    /// leader.
    pub(super) fn foreground_process_names(self) -> Vec<String> {
        #[cfg(target_os = "linux")]
        if let Some(group) = self
            .pid
            .and_then(crate::process_stat::read_process_stat)
            .and_then(|line| crate::process_stat::ProcessStat::parse(&line)?.terminal_group)
        {
            return crate::process_stat::process_group_names(group);
        }
        self.foreground
            .and_then(|foreground| foreground.name)
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings_keep_this_machines_live_named_terminals() {
        let listing: TerminalListing = serde_json::from_str(
            r#"{"hidden_finished":1,"machines":[],"terminals":[
                {"address":"t1","agent":"sh","cwd":"/w","name":"work","state":"live","turn":0},
                {"address":"t2","agent":"sh","cwd":"/w","state":"live","turn":0},
                {"address":"t3","cwd":"/w","name":"done","state":"finished","reason":"exited"},
                {"address":"box/t1","cwd":"/w","name":"far","state":"live"}
            ]}"#,
        )
        .unwrap();

        assert_eq!(listing.local_live_names(), ["work"]);
    }

    #[test]
    fn resource_readings_name_the_core_its_holders_and_each_session_terminals_program() {
        let status: CoreStatus = serde_json::from_str(
            r#"{"core":{"id":"c","name":"box"},"finished":0,"holder":{"current":true,"instance":"a","pid":21,"terminals":2},
                "holders":[{"current":true,"instance":"a","pid":21,"terminals":2},{"current":false,"instance":"b","pid":22,"terminals":1}],
                "live":3,"pid":20,"uptime_ms":5,"version":"0.1.21"}"#,
        )
        .unwrap();
        let listing: TerminalListing = serde_json::from_str(
            r#"{"hidden_finished":0,"machines":[],"terminals":[
                {"address":"t1","name":"work","state":"live","pid":31},
                {"address":"t2","name":"pending","state":"live","pid":null},
                {"address":"t3","state":"live","pid":33},
                {"address":"t4","name":"Upper","state":"live","pid":34},
                {"address":"t5","name":"done","state":"finished","pid":35},
                {"address":"box/t1","name":"far","state":"live","pid":36}
            ]}"#,
        )
        .unwrap();

        let reading = status.into_resource_reading(listing);
        assert_eq!(reading.core_pid, ProcessId::new(20));
        assert_eq!(
            reading.holder_pids,
            [ProcessId::new(21), ProcessId::new(22)]
        );
        assert_eq!(
            reading.terminals,
            [PaneReading {
                session: SessionName::try_new("work".to_owned()).unwrap(),
                pid: ProcessId::new(31),
            }]
        );
    }

    #[test]
    fn panes_are_this_machines_live_terminals_a_session_name_addresses() {
        let listing: TerminalListing = serde_json::from_str(
            r#"{"hidden_finished":0,"machines":[],"terminals":[
                {"address":"t1b","argv":["/usr/bin/zsh","-l"],"cwd":"/w","name":"work","pid":40,
                 "state":"live","title":"✳ Fix","foreground":{"argv":["cargo"],"cwd":"/w/src","name":"cargo","pid":41}},
                {"address":"t2","argv":["zsh"],"cwd":"/home/ana","name":"idle","pid":50,
                 "state":"live","title":"","foreground":{"argv":["zsh"],"cwd":"/home/ana","name":"zsh","pid":50}},
                {"address":"t3","cwd":"/w","name":"Upper","pid":60,"state":"live"},
                {"address":"t4","cwd":"/w","state":"live"},
                {"address":"t5","cwd":"/w","name":"done","state":"finished"},
                {"address":"box/t1","cwd":"/w","name":"far","state":"live"}
            ]}"#,
        )
        .unwrap();

        let sessions = listing.local_panes();
        let names = sessions
            .iter()
            .map(|session| session.session_name.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(names, ["work", "idle"]);
        let work = &sessions[0].panes[0];
        assert_eq!((work.id.get(), work.active, work.pid), (20, true, 40));
        assert_eq!(work.foreground_command, "cargo");
        assert_eq!(work.foreground_group, TerminalPaneForegroundGroup::Other);
        assert_eq!(
            work.current_directory.as_ref().map(AbsolutePath::as_path),
            Some(std::path::Path::new("/w/src"))
        );
        assert_eq!(work.title.as_ref().map(AsRef::as_ref), Some("✳ Fix"));
        assert_eq!(
            work.default_shell.as_ref().map(AbsolutePath::as_path),
            Some(std::path::Path::new("/usr/bin/zsh"))
        );
        assert!(!work.runs_shell());
        let idle = &sessions[1].panes[0];
        assert_eq!(idle.foreground_group, TerminalPaneForegroundGroup::Pane);
        assert_eq!((&idle.title, &idle.default_shell), (&None, &None));
        assert!(idle.runs_shell());
    }

    #[test]
    fn a_terminal_whose_foreground_is_unread_runs_the_program_it_started() {
        let listing: TerminalListing = serde_json::from_str(
            r#"{"terminals":[{"address":"t1","argv":["/bin/sh"],"cwd":"/w","name":"new","pid":7,
                "state":"live","title":"","foreground":null}]}"#,
        )
        .unwrap();

        let pane = &listing.local_panes()[0].panes[0];
        assert_eq!(pane.foreground_command, "sh");
        assert_eq!(pane.foreground_group, TerminalPaneForegroundGroup::Unknown);
        assert!(pane.runs_shell());
    }

    #[test]
    fn a_shell_started_through_a_launcher_is_the_terminals_shell() {
        let listing: TerminalListing = serde_json::from_str(
            r#"{"terminals":[{"address":"t1","argv":["/usr/bin/systemd-run","--user","--scope",
                "--slice=mimux.slice","--property=CPUWeight=100","--","/usr/bin/zsh","-l"],
                "cwd":"/w","name":"new","pid":7,"state":"live","title":"","foreground":null}]}"#,
        )
        .unwrap();

        let pane = &listing.local_panes()[0].panes[0];
        assert_eq!(pane.foreground_command, "zsh");
        assert_eq!(
            pane.default_shell.as_ref().map(AbsolutePath::as_path),
            Some(std::path::Path::new("/usr/bin/zsh"))
        );
        assert!(pane.runs_shell());
        assert!(pane.has_posix_shell());
    }

    #[test]
    fn a_terminal_still_named_after_its_launcher_runs_the_program_it_launches() {
        let listing: TerminalListing = serde_json::from_str(
            r#"{"terminals":[{"address":"t1","argv":["/usr/bin/env","PS1=$ ","/bin/sh"],
                "cwd":"/w","name":"new","pid":7,"state":"live","title":"",
                "foreground":{"cwd":"/w","name":"env","pid":7}}]}"#,
        )
        .unwrap();

        let pane = &listing.local_panes()[0].panes[0];
        assert_eq!(pane.foreground_command, "sh");
        assert_eq!(pane.foreground_group, TerminalPaneForegroundGroup::Pane);
        assert!(pane.runs_shell());
    }

    #[test]
    fn a_launcher_another_process_group_runs_stays_in_the_foreground() {
        let listing: TerminalListing = serde_json::from_str(
            r#"{"terminals":[{"address":"t1","argv":["/bin/sh"],"cwd":"/w","name":"new","pid":7,
                "state":"live","title":"","foreground":{"cwd":"/w","name":"nohup","pid":9}}]}"#,
        )
        .unwrap();

        let pane = &listing.local_panes()[0].panes[0];
        assert_eq!(pane.foreground_command, "nohup");
        assert!(!pane.runs_shell());
    }

    #[test]
    fn launched_programs_are_found_past_each_launcher() {
        let launched = |argv: &[&str]| {
            let argv = argv
                .iter()
                .map(|&argument| argument.to_owned())
                .collect::<Vec<_>>();
            launched_program(&argv).map(str::to_owned)
        };

        assert_eq!(launched(&["/bin/sh", "-l"]).as_deref(), Some("/bin/sh"));
        assert_eq!(
            launched(&["systemd-run", "--user", "--", "/usr/bin/zsh", "-l"]).as_deref(),
            Some("/usr/bin/zsh")
        );
        assert_eq!(
            launched(&["/usr/bin/env", "LANG=C", "-i", "setsid", "fish"]).as_deref(),
            Some("fish")
        );
        assert_eq!(
            launched(&["nohup", "/usr/bin/systemd-run", "--scope", "--", "bash"]).as_deref(),
            Some("bash")
        );
        assert_eq!(launched(&["systemd-run", "--user"]), None);
        assert_eq!(launched(&["systemd-run", "--user", "--"]), None);
        assert_eq!(launched(&[]), None);
    }

    #[test]
    fn working_directory_follows_the_foreground_program() {
        let record = |json: &str| serde_json::from_str::<TerminalRecord>(json).unwrap();

        assert_eq!(
            record(r#"{"cwd":"/start","foreground":{"cwd":"/now","name":"sh","pid":7}}"#)
                .working_directory()
                .unwrap()
                .as_path(),
            std::path::Path::new("/now")
        );
        assert_eq!(
            record(r#"{"cwd":"/start","foreground":null}"#)
                .working_directory()
                .unwrap()
                .as_path(),
            std::path::Path::new("/start")
        );
        assert!(record(r#"{"cwd":"start"}"#).working_directory().is_err());
    }

    #[test]
    fn foreground_names_fall_back_to_the_leader_herdr_core_read() {
        let record = |json: &str| serde_json::from_str::<TerminalRecord>(json).unwrap();

        assert_eq!(
            record(r#"{"cwd":"/w","foreground":{"cwd":"/w","name":"node","pid":7}}"#)
                .foreground_process_names(),
            ["node"]
        );
        assert_eq!(
            record(r#"{"cwd":"/w","foreground":null}"#).foreground_process_names(),
            Vec::<String>::new()
        );
    }

    fn failure_of(reply: HerdrCoreReply<serde_json::Value>) -> Option<HerdrCoreFailure> {
        match reply {
            HerdrCoreReply::Failed(failure) => Some(failure),
            HerdrCoreReply::Answered(_) => None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn failed_commands_carry_the_failure_they_printed() {
        use std::os::unix::process::ExitStatusExt as _;

        let output = |code: i32, stderr: &str| Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        };
        let missing = r#"{"error":{"hint":"see `hc ls --all`","kind":"not_found","message":"no terminal \"w\""}}"#;
        let failure = failure_of(decode_reply(&output(3, missing)).unwrap()).unwrap();
        assert!(failure.is_not_found());
        assert_eq!(failure.message(), "no terminal \"w\"");

        let taken = r#"{"error":{"kind":"name_taken","message":"taken"}}"#;
        let failure = failure_of(decode_reply(&output(1, taken)).unwrap()).unwrap();
        assert!(!failure.is_not_found());
        assert!(decode_reply::<serde_json::Value>(&output(1, "core crashed")).is_err());
    }
}
