pub(crate) mod evidence;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Result, bail};

use crate::cli::TestBrowserArgs;

const CHROMIUM: &str = "chromium";
const WEBKIT: &str = "webkit";
const PWA_JOURNEY_FILTER: &str = "pwa_journey::";

const INSTALL_ATTEMPTS_MAX: u32 = 4;

// Each spec owns a browser and server process.
const TEST_THREADS: &str = "4";

// Keep the driver outside target so cargo clean does not force a new download.
const DRIVER_CACHE_DIR: &str = ".cache/playwright-driver";
const TEST_EVIDENCES_OUTPUT_PATH_ENV: &str = "TEST_EVIDENCES_OUTPUT_PATH";
const EVIDENCE_OUTPUT_PATH_ENV: &str = "MIMUX_E2E_EVIDENCE_OUTPUT_PATH";
const EVIDENCE_OUTPUT_PATH_DEFAULT: &str = ".artifacts/e2e";

#[derive(Debug, Eq, PartialEq)]
struct EvidenceOutput {
    root: PathBuf,
    requested: bool,
}

impl EvidenceOutput {
    fn from_environment(repository_root: &Path, requested: bool) -> Self {
        Self::new(
            repository_root,
            requested,
            std::env::var_os(TEST_EVIDENCES_OUTPUT_PATH_ENV),
        )
    }

    fn new(repository_root: &Path, requested: bool, injected: Option<OsString>) -> Self {
        let injected = injected.map(PathBuf::from);
        let requested = requested || injected.is_some();
        let root = injected.unwrap_or_else(|| PathBuf::from(EVIDENCE_OUTPUT_PATH_DEFAULT));
        let root = if root.is_absolute() {
            root
        } else {
            repository_root.join(root)
        };
        Self { root, requested }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum InstallOutcome {
    Installed { attempt: u32 },
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserRunSelection {
    All,
    Exclude(&'static str),
    Only(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BrowserRun {
    engine: &'static str,
    selection: BrowserRunSelection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserHarnessAction {
    List,
    Run,
}

pub(crate) fn decide_install(try_install: &dyn Fn() -> bool, attempts_max: u32) -> InstallOutcome {
    let mut attempt = 1_u32;
    loop {
        if try_install() {
            return InstallOutcome::Installed { attempt };
        }
        if attempt >= attempts_max {
            return InstallOutcome::Failed;
        }
        attempt += 1;
        eprintln!("browser install stalled or failed; retrying ({attempt}/{attempts_max})...");
    }
}

fn browser_runs_from_env(requested: Option<&str>) -> Vec<BrowserRun> {
    match requested {
        None => vec![
            BrowserRun {
                engine: WEBKIT,
                selection: BrowserRunSelection::Exclude(PWA_JOURNEY_FILTER),
            },
            BrowserRun {
                engine: CHROMIUM,
                selection: BrowserRunSelection::Only(PWA_JOURNEY_FILTER),
            },
        ],
        Some(WEBKIT) => vec![BrowserRun {
            engine: WEBKIT,
            selection: BrowserRunSelection::Exclude(PWA_JOURNEY_FILTER),
        }],
        Some(CHROMIUM) => vec![BrowserRun {
            engine: CHROMIUM,
            selection: BrowserRunSelection::All,
        }],
        Some(_) => Vec::new(),
    }
}

fn engines_for_runs(runs: &[BrowserRun]) -> Vec<&'static str> {
    let mut engines = Vec::new();
    for run in runs {
        if !engines.contains(&run.engine) {
            engines.push(run.engine);
        }
    }
    engines
}

pub fn exec(root: &Path, arguments: &TestBrowserArgs) -> Result<()> {
    if !arguments.list {
        require_browser_artifacts(root)?;
    }
    let requested = std::env::var("MIMUX_BROWSER").ok();
    let runs = browser_runs_from_env(requested.as_deref());
    if runs.is_empty() {
        bail!(
            "MIMUX_BROWSER={} is not one of [{CHROMIUM:?}, {WEBKIT:?}]",
            requested.unwrap_or_default()
        );
    }
    if arguments.list {
        return list_journeys(root, &runs);
    }
    let engines = engines_for_runs(&runs);
    let evidence_output = EvidenceOutput::from_environment(root, arguments.evidences);

    let cache_dir = root.join(DRIVER_CACHE_DIR);
    let outcome = decide_install(
        &|| {
            Command::new("cargo")
                .args([
                    "run",
                    "--quiet",
                    "-p",
                    "mimux-e2e",
                    "--bin",
                    "install-browsers",
                    "--",
                ])
                .args(&engines)
                .env("PLAYWRIGHT_DRIVER_CACHE_DIR", &cache_dir)
                .current_dir(root)
                .status()
                .is_ok_and(|status| status.success())
        },
        INSTALL_ATTEMPTS_MAX,
    );

    match outcome {
        InstallOutcome::Installed { attempt } => {
            println!("playwright browsers ready (attempt {attempt})");
        }
        InstallOutcome::Failed => {
            bail!("playwright browser install failed after {INSTALL_ATTEMPTS_MAX} attempts");
        }
    }

    evidence::prune(&evidence_output.root, evidence_output.requested)?;
    let journeys = run_journeys(root, &runs, &cache_dir, &evidence_output);
    evidence::print_report(&evidence_output.root, evidence_output.requested);
    journeys?;

    Ok(())
}

fn require_browser_artifacts(root: &Path) -> Result<()> {
    let server = root.join("target/release/mimux-server");
    if !server.is_file() {
        bail!(
            "browser journeys require {} (run `just build --release`)",
            server.display()
        );
    }
    let client = root.join("crates/mimux-server/browser-dist/index.html");
    if !client.is_file() {
        bail!(
            "browser journeys require {} (run `just build --release`)",
            client.display()
        );
    }
    Ok(())
}

fn list_journeys(root: &Path, runs: &[BrowserRun]) -> Result<()> {
    for run in runs {
        if !browser_harness_command(root, *run, BrowserHarnessAction::List)
            .status()?
            .success()
        {
            bail!("browser journey listing failed on {}", run.engine);
        }
    }
    Ok(())
}

fn run_journeys(
    root: &Path,
    runs: &[BrowserRun],
    cache_dir: &Path,
    evidence_output: &EvidenceOutput,
) -> Result<()> {
    for run in runs {
        println!("==> browser journeys on {}", run.engine);
        let mut command = browser_harness_command(root, *run, BrowserHarnessAction::Run);
        command.env("PLAYWRIGHT_DRIVER_CACHE_DIR", cache_dir);
        configure_evidence(
            &mut command,
            &evidence_output.root,
            evidence_output.requested,
        );
        if !command.status()?.success() {
            bail!("browser journeys failed on {}", run.engine);
        }
    }
    Ok(())
}

fn browser_harness_command(root: &Path, run: BrowserRun, action: BrowserHarnessAction) -> Command {
    let mut command = Command::new("cargo");
    match action {
        BrowserHarnessAction::List => {
            command.args([
                "test",
                "-p",
                "mimux-e2e",
                "--test",
                "browser",
                "--",
                "--list",
            ]);
            match run.selection {
                BrowserRunSelection::All => {}
                BrowserRunSelection::Exclude(filter) => {
                    command.args(["--skip", filter]);
                }
                BrowserRunSelection::Only(filter) => {
                    command.arg(filter);
                }
            }
        }
        BrowserHarnessAction::Run => {
            command.args([
                "nextest",
                "run",
                "-p",
                "mimux-e2e",
                "--test",
                "browser",
                "--test-threads",
                TEST_THREADS,
                "--no-fail-fast",
            ]);
            match run.selection {
                BrowserRunSelection::All => {}
                BrowserRunSelection::Exclude(filter) => {
                    command.args(["--", "--skip", filter]);
                }
                BrowserRunSelection::Only(filter) => {
                    command.arg(filter);
                }
            }
        }
    }
    command.env("MIMUX_BROWSER", run.engine).current_dir(root);
    command
}

fn configure_evidence(command: &mut Command, evidence_root: &Path, evidences: bool) {
    command.env(EVIDENCE_OUTPUT_PATH_ENV, evidence_root);
    if evidences {
        command.env(TEST_EVIDENCES_OUTPUT_PATH_ENV, evidence_root);
    } else {
        command.env_remove(TEST_EVIDENCES_OUTPUT_PATH_ENV);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command_arguments(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn default_runs_cover_webkit_journeys_and_the_chromium_pwa() {
        assert_eq!(
            browser_runs_from_env(None),
            [
                BrowserRun {
                    engine: WEBKIT,
                    selection: BrowserRunSelection::Exclude(PWA_JOURNEY_FILTER),
                },
                BrowserRun {
                    engine: CHROMIUM,
                    selection: BrowserRunSelection::Only(PWA_JOURNEY_FILTER),
                },
            ]
        );
    }

    #[test]
    fn requested_webkit_excludes_the_unsupported_pwa_journey() {
        assert_eq!(
            browser_runs_from_env(Some(WEBKIT)),
            [BrowserRun {
                engine: WEBKIT,
                selection: BrowserRunSelection::Exclude(PWA_JOURNEY_FILTER),
            }]
        );
    }

    #[test]
    fn requested_chromium_runs_every_journey() {
        assert_eq!(
            browser_runs_from_env(Some(CHROMIUM)),
            [BrowserRun {
                engine: CHROMIUM,
                selection: BrowserRunSelection::All,
            }]
        );
    }

    #[test]
    fn an_unknown_engine_selects_nothing_so_the_verb_can_report_it() {
        assert!(browser_runs_from_env(Some("firefox")).is_empty());
    }

    #[test]
    fn browser_installation_deduplicates_engines_across_runs() {
        let runs = [
            BrowserRun {
                engine: CHROMIUM,
                selection: BrowserRunSelection::Only("first"),
            },
            BrowserRun {
                engine: CHROMIUM,
                selection: BrowserRunSelection::Only("second"),
            },
            BrowserRun {
                engine: WEBKIT,
                selection: BrowserRunSelection::All,
            },
        ];
        assert_eq!(engines_for_runs(&runs), [CHROMIUM, WEBKIT]);
    }

    #[test]
    fn browser_runs_use_nextest_with_the_owned_thread_and_selection_policy() {
        let webkit = browser_harness_command(
            Path::new("/workspace"),
            BrowserRun {
                engine: WEBKIT,
                selection: BrowserRunSelection::Exclude(PWA_JOURNEY_FILTER),
            },
            BrowserHarnessAction::Run,
        );
        assert_eq!(
            command_arguments(&webkit),
            [
                "nextest",
                "run",
                "-p",
                "mimux-e2e",
                "--test",
                "browser",
                "--test-threads",
                TEST_THREADS,
                "--no-fail-fast",
                "--",
                "--skip",
                PWA_JOURNEY_FILTER,
            ]
        );

        let chromium = browser_harness_command(
            Path::new("/workspace"),
            BrowserRun {
                engine: CHROMIUM,
                selection: BrowserRunSelection::Only(PWA_JOURNEY_FILTER),
            },
            BrowserHarnessAction::Run,
        );
        assert_eq!(
            command_arguments(&chromium),
            [
                "nextest",
                "run",
                "-p",
                "mimux-e2e",
                "--test",
                "browser",
                "--test-threads",
                TEST_THREADS,
                "--no-fail-fast",
                PWA_JOURNEY_FILTER,
            ]
        );
    }

    #[test]
    fn install_succeeds_on_the_first_attempt() {
        assert_eq!(
            decide_install(&|| true, INSTALL_ATTEMPTS_MAX),
            InstallOutcome::Installed { attempt: 1 }
        );
    }

    #[test]
    fn install_retries_after_a_failure() {
        use std::cell::Cell;
        let calls = Cell::new(0_u32);
        let outcome = decide_install(
            &|| {
                let attempt = calls.get() + 1;
                calls.set(attempt);
                attempt == 2
            },
            INSTALL_ATTEMPTS_MAX,
        );
        assert_eq!(outcome, InstallOutcome::Installed { attempt: 2 });
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn install_gives_up_after_the_attempt_cap() {
        use std::cell::Cell;
        let calls = Cell::new(0_u32);
        let outcome = decide_install(
            &|| {
                calls.set(calls.get() + 1);
                false
            },
            INSTALL_ATTEMPTS_MAX,
        );
        assert_eq!(outcome, InstallOutcome::Failed);
        assert_eq!(calls.get(), INSTALL_ATTEMPTS_MAX);
    }

    #[test]
    fn evidence_environment_is_explicit_for_both_modes() {
        let evidence_root = Path::new("/tmp/mimux-evidence");
        let mut disabled = Command::new("true");
        disabled.env("TEST_EVIDENCES_OUTPUT_PATH", "inherited");
        configure_evidence(&mut disabled, evidence_root, false);
        let disabled_request = disabled
            .get_envs()
            .find(|(name, _)| *name == "TEST_EVIDENCES_OUTPUT_PATH")
            .map(|(_, value)| value);
        assert_eq!(disabled_request, Some(None));
        assert_eq!(
            disabled
                .get_envs()
                .find(|(name, _)| *name == "MIMUX_E2E_EVIDENCE_OUTPUT_PATH")
                .and_then(|(_, value)| value),
            Some(evidence_root.as_os_str())
        );

        let mut enabled = Command::new("true");
        configure_evidence(&mut enabled, evidence_root, true);
        let enabled_request = enabled
            .get_envs()
            .find(|(name, _)| *name == "TEST_EVIDENCES_OUTPUT_PATH")
            .and_then(|(_, value)| value);
        assert_eq!(enabled_request, Some(evidence_root.as_os_str()));
    }

    #[test]
    fn injected_evidence_path_selects_the_output_root_and_requests_successes() {
        let output = EvidenceOutput::new(
            Path::new("/workspace"),
            false,
            Some(OsString::from("execution-evidence")),
        );

        assert_eq!(
            output,
            EvidenceOutput {
                root: PathBuf::from("/workspace/execution-evidence"),
                requested: true,
            }
        );
    }
}
