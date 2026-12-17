//! herdr-core (`hc`) commands for the shared multiplexer adapter, one hc terminal per session.
//!
//! A session is a live terminal of this machine's core whose name is the session name, started
//! through the API with the desktop session's current variables; each stream attaches it through
//! the API's attach stream, where Alt+w flips the stream to the session's scratch companion and
//! back and Ctrl+Q quits the coding agent the shown terminal runs.

use std::{
    collections::BTreeMap,
    path::Path,
    process::{Command, Output},
    sync::Arc,
};

use mimux_models::{
    ProjectPath, SessionName,
    files::AbsolutePath,
    terminal::{TerminalInstancePort, TerminalVisibility},
};
use serde::de::DeserializeOwned;
use serde_json::json;

pub use self::{
    activity::{HerdrCoreActivity, HerdrCoreObserver},
    core_socket::default_core_socket_path,
    resource_layout::{HerdrCoreResourceLayoutError, HerdrCoreResources},
};
use self::{
    reply::{HerdrCoreReply, TerminalListing, TerminalRecord, decode_reply},
    terminal_name::HerdrTerminalName,
};
use crate::{
    child_process_log::ChildProcessVerbosity,
    multiplexer::{
        AttachmentRequest, MultiplexerError, driver::MultiplexerDriver, output_failure,
        run_bounded, run_bounded_answer, run_interactive, server_start::MultiplexerServerStart,
    },
};

mod activity;
mod attachment;
mod connection;
mod core_socket;
#[cfg(target_os = "linux")]
mod desktop_environment;
mod events;
mod frame;
#[cfg(unix)]
mod login_environment;
mod panes;
#[cfg(target_os = "linux")]
mod placement;
#[cfg(all(test, unix))]
mod private_core;
mod reply;
mod resource_layout;
mod terminal_name;
mod virtual_images;

/// Drives the `hc` executable of herdr-core.
///
/// # Examples
///
/// ```
/// use mimux_infra::{herdr_core::HerdrCore, multiplexer::MultiplexerAdapter};
///
/// let adapter = MultiplexerAdapter::new(HerdrCore::default(), "/home/user".into());
/// ```
#[derive(Clone, Debug)]
pub struct HerdrCore {
    executable: Arc<str>,
    images: Arc<virtual_images::Cache>,
    viewers: Arc<attachment::viewers::Viewers>,
    /// Reads the user manager's environment; a program name searched on `PATH` unless a test
    /// names its stand-in.
    #[cfg(target_os = "linux")]
    busctl: Arc<str>,
    instance_port: TerminalInstancePort,
}

impl Default for HerdrCore {
    fn default() -> Self {
        Self::at("hc")
    }
}

impl HerdrCore {
    /// Drives `executable`, a path or a program name searched on `PATH`.
    ///
    /// # Examples
    ///
    /// ```
    /// use mimux_infra::{
    ///     herdr_core::HerdrCore,
    ///     multiplexer::{Multiplexer as _, MultiplexerAdapter},
    /// };
    ///
    /// let adapter = MultiplexerAdapter::new(HerdrCore::at("/opt/hc/bin/hc"), "/home/user".into());
    /// assert_eq!(adapter.executable(), "/opt/hc/bin/hc");
    /// ```
    #[must_use]
    pub fn at(executable: impl Into<Arc<str>>) -> Self {
        Self {
            executable: executable.into(),
            images: Arc::default(),
            viewers: Arc::default(),
            #[cfg(target_os = "linux")]
            busctl: "busctl".into(),
            instance_port: TerminalInstancePort::default(),
        }
    }

    /// Starts terminals whose programs reach the server instance `instance_port` names.
    #[must_use]
    pub fn with_instance_port(self, instance_port: TerminalInstancePort) -> Self {
        Self {
            instance_port,
            ..self
        }
    }

    /// Reads the desktop session's variables through `busctl`, a stand-in's path.
    #[cfg(all(test, target_os = "linux"))]
    fn with_busctl(mut self, busctl: impl Into<Arc<str>>) -> Self {
        self.busctl = busctl.into();
        self
    }

    /// Runs `hc <arguments> --json` within the shared command bound and decodes its answer.
    fn query<T: DeserializeOwned>(
        &self,
        action: &str,
        arguments: &[&str],
        verbosity: ChildProcessVerbosity,
    ) -> Result<HerdrCoreReply<T>, String> {
        let output = run_bounded_answer(
            Self::LABEL,
            self.command(None).args(arguments).arg("--json"),
            verbosity,
        )?;
        decode_output(action, &output)
    }

    /// Starts the machine's shell in a new terminal named `terminal` in `directory`, with the
    /// desktop session's current variables and without a parent terminal, so it outlives
    /// whatever asked for it; herdr-core removes it from its records once it ends.
    ///
    /// Returns what failed, which includes another terminal holding the name.
    fn start_terminal(
        &self,
        server_start: MultiplexerServerStart,
        terminal: &HerdrTerminalName,
        directory: &Path,
    ) -> Result<(), String> {
        let directory = directory.to_str().ok_or_else(|| {
            format!(
                "herdr-core cannot start a terminal in {}, which is not UTF-8",
                directory.display()
            )
        })?;
        let started = self
            .call_api_blocking(
                Some(server_start),
                "terminal.run",
                &json!({
                    "name": terminal.as_str(),
                    "cwd": directory,
                    "no_parent": true,
                    "rm": true,
                    "env": self.terminal_variables(),
                }),
            )
            .map_err(|error| format!("{error:#}"))?;
        #[cfg(target_os = "linux")]
        if let Some(pid) = started["pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok())
        {
            placement::watch_terminal_placement(terminal.clone(), pid);
        }
        #[cfg(not(target_os = "linux"))]
        drop(started);
        Ok(())
    }

    /// The variables a new terminal takes: the desktop session's, and the server instance its
    /// clients reach.
    fn terminal_variables(&self) -> BTreeMap<String, String> {
        let mut variables = self.desktop_variables();
        if let Some((name, value)) = self.instance_port.variable() {
            variables.insert(name.to_owned(), value);
        }
        variables
    }

    /// The desktop session's variables a new terminal takes; none off Linux.
    fn desktop_variables(&self) -> BTreeMap<String, String> {
        #[cfg(target_os = "linux")]
        return desktop_environment::DesktopEnvironment::from_user_manager(&self.busctl)
            .into_variables();
        #[cfg(not(target_os = "linux"))]
        BTreeMap::new()
    }

    /// Restarts the core with a clean login's environment when the programs it starts would
    /// carry the session of whatever started it, such as a tmux pane's or a coding agent's;
    /// running terminals keep their programs, and attachments attach again.
    ///
    /// hc gives each program its core's environment, which the core takes from the process that
    /// starts it, and its holders start it again with theirs after it stops.
    ///
    /// Returns what failed when hc cannot report its programs' environment or restart.
    #[cfg(unix)]
    fn ensure_login_environment(&self) -> Result<CoreEnvironment, String> {
        let login = login_environment::LoginEnvironment::from_process();
        if login.admits(&self.program_environment()?) {
            return Ok(CoreEnvironment::Kept);
        }
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .env_clear()
                .envs(login.variables())
                .args(["server", "restart", "--fresh"]),
            ChildProcessVerbosity::Info,
        )?;
        if !output.status.success() {
            return Err(output_failure(Self::LABEL, "restart its core", &output));
        }
        if !login.admits(&self.program_environment()?) {
            return Err(
                "herdr-core's programs still carry another session's environment after a restart"
                    .to_owned(),
            );
        }
        Ok(CoreEnvironment::Restarted)
    }

    /// The environment the core gives the programs it starts, as one of them prints it.
    #[cfg(unix)]
    fn program_environment(&self) -> Result<login_environment::ProgramEnvironment, String> {
        let output = run_bounded(
            Self::LABEL,
            self.command(None)
                .args(["exec", "--", "/usr/bin/env", "-0"]),
            ChildProcessVerbosity::Debug,
        )?;
        if !output.status.success() {
            return Err(output_failure(
                Self::LABEL,
                "report its programs' environment",
                &output,
            ));
        }
        Ok(login_environment::ProgramEnvironment::from_env_output(
            &output.stdout,
        ))
    }

    /// Ensures new terminals start from a clean login environment, logging a failure, after
    /// which they start anyway.
    pub fn prepare_terminal_start(&self) {
        #[cfg(unix)]
        match self.ensure_login_environment() {
            Ok(CoreEnvironment::Kept) => {}
            Ok(CoreEnvironment::Restarted) => tracing::info!(
                "restarted herdr-core so new terminals start from a clean login environment"
            ),
            Err(error) => tracing::warn!(
                %error,
                "new herdr-core terminals may carry another session's environment"
            ),
        }
    }

    /// What `hc get` reports of `terminal`.
    fn terminal_record(&self, terminal: &HerdrTerminalName) -> anyhow::Result<TerminalRecord> {
        match self
            .query::<TerminalRecord>(
                "inspect terminal",
                &["get", terminal.as_str()],
                // At info, viewing the server log feeds each lookup back into quick-read
                // detection.
                ChildProcessVerbosity::Debug,
            )
            .map_err(anyhow::Error::msg)?
        {
            HerdrCoreReply::Answered(record) => Ok(record),
            HerdrCoreReply::Failed(failure) => {
                anyhow::bail!(
                    "herdr-core failed to inspect {}: {}",
                    terminal.as_str(),
                    failure.message()
                )
            }
        }
    }

    /// The names of the processes in `terminal`'s foreground, as the OS names them.
    fn foreground_process_names(
        &self,
        terminal: &HerdrTerminalName,
    ) -> anyhow::Result<Vec<String>> {
        Ok(self.terminal_record(terminal)?.foreground_process_names())
    }

    fn attach_command(&self, name: &HerdrTerminalName) -> Command {
        let mut command = self.command(None);
        command.args(["attach", name.as_str()]);
        command
    }
}

/// What [`HerdrCore::ensure_login_environment`] did to the core.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CoreEnvironment {
    /// Its programs already started from a clean login environment.
    Kept,
    /// It restarted with a clean login environment.
    Restarted,
}

fn decode_output<T: DeserializeOwned>(
    action: &str,
    output: &Output,
) -> Result<HerdrCoreReply<T>, String> {
    decode_reply(output).map_err(|error| {
        format!(
            "{}; its output was not the JSON it prints: {error}",
            output_failure(HerdrCore::LABEL, action, output)
        )
    })
}

fn terminal_name(name: &SessionName) -> anyhow::Result<HerdrTerminalName> {
    Ok(HerdrTerminalName::try_from(name)?)
}

impl MultiplexerDriver for HerdrCore {
    const LABEL: &'static str = "herdr-core";
    const VERSION_FLAG: &'static str = "--version";

    fn executable(&self) -> &str {
        &self.executable
    }

    fn addresses(name: &SessionName) -> bool {
        HerdrTerminalName::try_from(name).is_ok()
    }

    fn list_session_names(&self) -> Result<Vec<String>, String> {
        match self.query::<TerminalListing>(
            "list terminals",
            &["ls"],
            ChildProcessVerbosity::Info,
        )? {
            HerdrCoreReply::Answered(listing) => Ok(listing.local_live_names()),
            HerdrCoreReply::Failed(failure) => Err(format!(
                "herdr-core failed to list terminals: {}",
                failure.message()
            )),
        }
    }

    fn session_working_directory(&self, name: &SessionName) -> anyhow::Result<AbsolutePath> {
        self.terminal_record(&terminal_name(name)?)?
            .working_directory()
    }

    fn attach_args(name: &SessionName, _visibility: TerminalVisibility) -> Vec<String> {
        vec!["attach".to_owned(), name.as_ref().to_owned()]
    }

    fn open_attachment(
        &self,
        request: AttachmentRequest<'_>,
    ) -> anyhow::Result<Box<dyn mimux_application::ports::TerminalSession>> {
        Ok(Box::new(attachment::HerdrCoreAttachment::open(
            self, &request,
        )?))
    }

    fn attach_or_create(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &Path,
    ) -> Result<(), MultiplexerError> {
        let terminal = HerdrTerminalName::try_from(name)
            .map_err(|_| MultiplexerError::Name(mimux_models::SessionNameError))?;
        if !self.session_exists(name).unwrap_or(false) {
            self.prepare_terminal_start();
        }
        // Creation fails when the terminal already runs, which leaves only the attach; after any
        // other failure no terminal holds the name, and the attach reports that.
        let _ = self.start_terminal(server_start, &terminal, directory);
        run_interactive(Self::LABEL, &mut self.attach_command(&terminal))
    }

    fn prepare_session_creation(&self) {
        self.prepare_terminal_start();
    }

    fn create_session(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), String> {
        let terminal = terminal_name(name).map_err(|error| format!("{error:#}"))?;
        self.start_terminal(server_start, &terminal, directory.as_ref())
    }

    fn delete_session_command(&self, name: &SessionName) -> Command {
        let mut command = self.command(None);
        command.args(["kill", name.as_ref(), "--json"]);
        command
    }

    fn delete_session(&self, name: &SessionName) -> anyhow::Result<bool> {
        if !self.session_exists(name).map_err(anyhow::Error::msg)? {
            return Ok(false);
        }
        let output = run_bounded_answer(
            Self::LABEL,
            &mut self.delete_session_command(name),
            ChildProcessVerbosity::Info,
        )
        .map_err(anyhow::Error::msg)?;
        match decode_output::<serde_json::Value>("end terminal", &output)
            .map_err(anyhow::Error::msg)?
        {
            HerdrCoreReply::Answered(_) => Ok(true),
            // A terminal started with `--rm` can be gone by the time `kill` answers.
            HerdrCoreReply::Failed(failure)
                if failure.is_not_found()
                    && !self.session_exists(name).map_err(anyhow::Error::msg)? =>
            {
                Ok(true)
            }
            HerdrCoreReply::Failed(failure) => {
                anyhow::bail!("herdr-core failed to end {name}: {}", failure.message())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use mimux_application::ports::{TerminalClient as _, TerminalClientError};

    use super::*;
    #[cfg(unix)]
    use crate::multiplexer::tests::fixture_executable;
    use crate::multiplexer::{Multiplexer as _, MultiplexerAdapter};

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).unwrap()
    }

    #[cfg(unix)]
    fn adapter(executable: &'static str) -> MultiplexerAdapter<HerdrCore> {
        MultiplexerAdapter::direct(HerdrCore::at(executable))
    }

    #[test]
    fn attach_names_the_terminal_and_never_creates_one() {
        assert_eq!(
            HerdrCore::attach_args(&name("work"), TerminalVisibility::Hidden),
            ["attach", "work"]
        );
    }

    #[test]
    fn attach_or_create_rejects_names_herdr_core_cannot_hold() {
        assert!(matches!(
            MultiplexerAdapter::new(HerdrCore::at("/no/such/mimux-test-hc"), "/".into())
                .attach_or_create(&name("Work")),
            Err(MultiplexerError::Name(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn sessions_list_this_machines_live_named_terminals_herdr_core_can_address() {
        let (_fixture, executable) = fixture_executable(
            "hc",
            r#"
case "$*" in
  'ls --json') printf '%s\n' '{"terminals":[{"address":"t1","name":"work","state":"live"},{"address":"t2","state":"live"},{"address":"t3","name":"t7","state":"live"},{"address":"box/t1","name":"far","state":"live"}]}' ;;
  *) exit 64 ;;
esac
"#,
        );

        assert_eq!(adapter(executable).session_names().unwrap(), [name("work")]);
    }

    #[cfg(unix)]
    #[test]
    fn listing_failures_report_what_herdr_core_said() {
        let (_fixture, executable) = fixture_executable(
            "hc",
            r#"printf '%s\n' '{"error":{"kind":"unavailable","message":"core did not start"}}' >&2; exit 1"#,
        );

        let error = HerdrCore::at(executable).list_session_names().unwrap_err();
        assert!(error.contains("core did not start"), "{error}");
        assert!(
            HerdrCore::at("/no/such/mimux-test-hc")
                .list_session_names()
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn creation_refuses_a_taken_name_and_names_herdr_core_cannot_hold() {
        let (fixture, executable) = fixture_executable(
            "hc",
            r#"
printf '%s\n' "$*" >> "${0}.calls"
case "$*" in
  'ls --json') printf '%s\n' '{"terminals":[{"address":"t1","name":"work","state":"live"}]}' ;;
  *) exit 64 ;;
esac
"#,
        );
        let client = adapter(executable);
        let directory = ProjectPath::try_new("/".into()).unwrap();

        assert!(matches!(
            client.create(&name("work"), &directory),
            Err(TerminalClientError::AlreadyExists { session_name }) if session_name == name("work")
        ));
        assert!(matches!(
            client.create(&name("Work"), &directory),
            Err(TerminalClientError::Creation(_))
        ));
        assert_eq!(
            std::fs::read_to_string(format!("{executable}.calls")).unwrap(),
            "ls --json\n"
        );
        drop(fixture);
    }

    #[cfg(unix)]
    #[test]
    fn deletion_ends_a_live_terminal_even_when_it_is_removed_before_kill_answers() {
        let (fixture, executable) = fixture_executable(
            "hc",
            r#"
calls="${0}.calls"
printf '%s\n' "$*" >> "$calls"
case "$*" in
  'ls --json')
    if grep -q '^kill' "$calls"; then
      printf '%s\n' '{"terminals":[]}'
    else
      printf '%s\n' '{"terminals":[{"address":"t1","name":"work","state":"live"}]}'
    fi ;;
  'kill work --json') printf '%s\n' '{"error":{"kind":"not_found","message":"t1 was removed"}}' >&2; exit 3 ;;
  *) exit 64 ;;
esac
"#,
        );
        let client = adapter(executable);

        assert!(client.delete(&name("work")).unwrap());
        assert!(!client.delete(&name("work")).unwrap());
        assert!(!client.delete(&name("Work")).unwrap());
        assert_eq!(
            std::fs::read_to_string(format!("{executable}.calls")).unwrap(),
            "ls --json\nkill work --json\nls --json\nls --json\n"
        );
        drop(fixture);
    }

    #[cfg(unix)]
    #[test]
    fn working_directory_reads_the_terminals_foreground_program() {
        let (_fixture, executable) = fixture_executable(
            "hc",
            r#"
case "$*" in
  'get work --json') printf '%s\n' '{"cwd":"/start","foreground":{"cwd":"/projects/mux","name":"sh"}}' ;;
  *) printf '%s\n' '{"error":{"kind":"not_found","message":"no terminal"}}' >&2; exit 3 ;;
esac
"#,
        );
        let driver = HerdrCore::at(executable);

        assert_eq!(
            driver
                .session_working_directory(&name("work"))
                .unwrap()
                .as_path(),
            Path::new("/projects/mux")
        );
        assert!(driver.session_working_directory(&name("other")).is_err());
    }
}
