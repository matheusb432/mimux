//! The modules mimux-server hosts and the CLIs that reach them, `pwf` and `gtl`, each built to
//! work with a server of its own release.

use std::{path::Path, time::Duration};

use mimux_wire::server_doctor::ServerDoctorReport;

use super::report::{Check, CheckId};
use crate::process::{self, CommandRunner};

/// Bounds `mimux-server doctor`, which reads only the configuration.
const SERVER_REPORT_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds the `--version` calls of every module CLI together.
const VERSION_DURATION_MAX: Duration = Duration::from_secs(10);

/// A module whose CLI must be of the release mimux-server hosts.
pub(super) struct Module {
    pub(super) check: CheckId,
    pub(super) program: &'static str,
    /// What the module is to a reader, such as "the tasks module".
    pub(super) role: &'static str,
    /// The `just install` components that install its CLI and the server together.
    pub(super) components: &'static str,
    /// What a CLI of another release does with the module, ending the sentence that says so.
    pub(super) mismatch_effect: &'static str,
}

pub(super) const PWF: Module = Module {
    check: CheckId::PwfRelease,
    program: "pwf",
    role: "the tasks module",
    components: "cli pwf",
    mismatch_effect: "so pwf refuses to use it",
};

pub(super) const GTL: Module = Module {
    check: CheckId::GtlRelease,
    program: "gtl",
    role: "the git module",
    components: "cli gtl",
    mismatch_effect: "which `gtl doctor` reports as a failure, and requests between the two \
                      builds can fail",
};

/// What `server` reports of its own build and of the configuration, read with its readers.
pub(super) fn server_report(server: &Path) -> Result<ServerDoctorReport, String> {
    let output = CommandRunner::new(SERVER_REPORT_DURATION_MAX)
        .run(server, &["doctor".to_owned()], &[])
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "`{} doctor` failed: {}",
            server.display(),
            output.diagnostic()
        ));
    }
    serde_json::from_str(&output.stdout).map_err(|error| {
        format!(
            "`{} doctor` printed no report this mimux reads: {error}",
            server.display()
        )
    })
}

/// The release each module CLI on `PATH` reports, none for one that is not installed.
pub(super) fn reported_releases<const COUNT: usize>(
    modules: [&Module; COUNT],
) -> [Result<Option<String>, String>; COUNT] {
    let runner = CommandRunner::new(VERSION_DURATION_MAX);
    modules.map(|module| reported_release(&runner, module.program))
}

fn reported_release(runner: &CommandRunner, program: &str) -> Result<Option<String>, String> {
    let output = match runner.run(program, &["--version".to_owned()], &[]) {
        Ok(output) => output,
        Err(process::Error::Spawn { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error.to_string()),
    };
    if !output.status.success() {
        return Err(format!(
            "`{program} --version` failed: {}",
            output.diagnostic()
        ));
    }
    output
        .stdout
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().last())
        .map(|release| Some(release.to_owned()))
        .ok_or_else(|| format!("`{program} --version` printed no release"))
}

/// Whether `module`'s CLI, which `reported` its release, matches the release mimux-server
/// `hosted`.
pub(super) fn release_check(
    module: &Module,
    hosted: Result<&str, &str>,
    reported: Result<Option<String>, String>,
) -> Check {
    let program = module.program;
    let install = format!(
        "Install {program} from the Mimux release mimux-server came from, from its Releases page or \
         with `just install {}` in one checkout, then restart Mimux with `mimux down` and \
         `mimux up`.",
        module.components
    );
    let reported = match reported {
        Ok(Some(reported)) => reported,
        Ok(None) => {
            return Check::skip(module.check, format!("{program} is not installed on PATH."));
        }
        Err(reason) => return Check::fail(module.check, reason, install),
    };
    match hosted {
        Ok(hosted) if hosted == reported => Check::pass(
            module.check,
            format!(
                "{program} {reported} matches {} mimux-server hosts.",
                module.role
            ),
        ),
        Ok(hosted) => Check::fail(
            module.check,
            format!(
                "{program} on PATH is release {reported}, but mimux-server hosts {} of release \
                 {hosted}, {}.",
                module.role, module.mismatch_effect
            ),
            install,
        ),
        Err(_) => Check::skip(
            module.check,
            format!(
                "{program} {reported} is installed; waits on the Server executable check for the \
                 release mimux-server hosts."
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::report::CheckStatus;

    #[test]
    fn a_cli_of_the_hosted_release_passes_and_another_release_fails_with_how_to_match_them() {
        assert_eq!(
            release_check(&PWF, Ok("0.3.0"), Ok(Some("0.3.0".to_owned()))).status(),
            CheckStatus::Pass
        );
        let mismatched = release_check(&GTL, Ok("0.3.0"), Ok(Some("0.2.0".to_owned())));
        assert_eq!(mismatched.status(), CheckStatus::Fail);
        assert!(
            mismatched.detail().contains("release 0.2.0"),
            "{mismatched:?}"
        );
        assert!(
            mismatched.detail().contains("`gtl doctor` reports"),
            "{mismatched:?}"
        );
        assert!(mismatched.fix().unwrap().contains("`just install cli gtl`"));
    }

    #[test]
    fn an_absent_cli_or_an_unknown_hosted_release_skips_and_a_broken_cli_fails() {
        assert_eq!(
            release_check(&PWF, Ok("0.3.0"), Ok(None)).status(),
            CheckStatus::Skip
        );
        assert_eq!(
            release_check(&PWF, Err("no server"), Ok(Some("0.3.0".to_owned()))).status(),
            CheckStatus::Skip
        );
        assert_eq!(
            release_check(&PWF, Ok("0.3.0"), Err("`pwf --version` failed".to_owned())).status(),
            CheckStatus::Fail
        );
    }
}
