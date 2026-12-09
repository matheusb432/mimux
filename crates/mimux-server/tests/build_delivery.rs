#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Runs `mimux-dev deliver` against another box that a stand-in `ssh` runs on this machine, with
//! its own home directory in place of this one's, so the boxes share checkout paths but not
//! checkouts.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// Runs `gus` commands here with the sandbox home mapped to the gus home, and `desktop`
/// commands, such as the gus's fetch, unmapped. The gus's linker cache is this machine's, with the
/// files in `TEST_GUS_LIBRARIES` in place of the libraries they are named after, or empty when
/// `TEST_GUS_NO_LIBRARIES` is set. Other hosts are unreachable.
const FAKE_SSH: &str = r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
host=$1
shift
[ "$1" = -- ] && shift
printf '%s\n' "$host" >> "$TEST_SSH_LOG"
case "$host" in
  gus)
    export TEST_LIBRARIES="${TEST_GUS_LIBRARIES-}"
    export TEST_NO_LIBRARIES="${TEST_GUS_NO_LIBRARIES-}"
    exec /bin/sh -c "$(printf '%s' "$*" | sed -e "s|'$HOME/|'$TEST_GUS_HOME/|g" -e "s| $HOME/| $TEST_GUS_HOME/|g")" ;;
  desktop) exec /bin/sh -c "$*" ;;
  *) printf 'ssh: connect to host %s port 22: No route to host\n' "$host" >&2; exit 255 ;;
esac
"#;

/// Logs where the install command ran, the program that started it, which box delivered, whether
/// the build was in place, and its arguments.
const FAKE_JUST: &str = r#"#!/bin/sh
artifact=
[ -e target/release/acme ] && artifact=artifact
printf '%s|%s|%s|%s|%s|%s\n' "$PWD" "$(cat /proc/$PPID/comm)" "$MIMUX_BUILD_DELIVERY_SOURCE" "${MIMUX_BUILD_DELIVERY_PREBUILT-}" "$artifact" "$*" >> "$TEST_JUST_LOG"
exit "${TEST_JUST_STATUS:-0}"
"#;

/// This machine's linker cache, listing each file in `TEST_LIBRARIES` in place of the library it
/// is named after, or an empty one when `TEST_NO_LIBRARIES` is set.
const FAKE_LDCONFIG: &str = r#"#!/bin/sh
[ -n "${TEST_NO_LIBRARIES-}" ] && exit 0
tab=$(printf '\t')
for ldconfig in /usr/sbin/ldconfig /sbin/ldconfig /usr/bin/ldconfig; do
  [ -x "$ldconfig" ] || continue
  "$ldconfig" "$@" | while IFS= read -r line; do
    library=${line#"$tab"}
    library=${library%% *}
    if [ -n "${TEST_LIBRARIES-}" ] && [ -e "$TEST_LIBRARIES/$library" ]; then
      line="${line%% => *} => $TEST_LIBRARIES/$library"
    fi
    printf '%s\n' "$line"
  done
  exit 0
done
exit 1
"#;

const ARTIFACT: &str = "target/release/acme";
/// A small dynamically linked program, which needs glibc's symbol versions to run.
const PROGRAM: &str = "/usr/bin/true";

struct DeliveryFixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    executables: PathBuf,
    config: PathBuf,
    desktop_checkout: PathBuf,
    gus_home: PathBuf,
    gus_checkout: PathBuf,
}

#[derive(Clone, Copy)]
enum InstallBuild {
    Prebuilt,
    Compile,
}

impl DeliveryFixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let home = root.join("home");
        let executables = root.join("bin");
        fs::create_dir_all(&executables).unwrap();
        for (name, script) in [
            ("ssh", FAKE_SSH),
            ("just", FAKE_JUST),
            ("ldconfig", FAKE_LDCONFIG),
        ] {
            let path = executables.join(name);
            fs::write(&path, script).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let desktop_checkout = home.join("projects/acme");
        let gus_home = root.join("gus-home");
        let gus_checkout = gus_home.join("projects/acme");
        let fixture = Self {
            config: root.join("config.toml"),
            _directory: directory,
            root,
            home,
            executables,
            desktop_checkout,
            gus_home,
            gus_checkout,
        };
        fixture.configure_hosts(&["gus", "desktop"]);
        fs::create_dir_all(&fixture.desktop_checkout).unwrap();
        fixture.git(&fixture.desktop_checkout, &["init", "-q", "-b", "main"]);
        fixture.commit(&fixture.desktop_checkout, "initial");
        fs::create_dir_all(fixture.gus_checkout.parent().unwrap()).unwrap();
        fixture.git(
            &fixture.gus_home,
            &[
                "clone",
                "-q",
                fixture.desktop_checkout.to_str().unwrap(),
                fixture.gus_checkout.to_str().unwrap(),
            ],
        );
        fixture
    }

    fn configure_hosts(&self, hosts: &[&str]) {
        let hosts = hosts
            .iter()
            .map(|host| format!("\"{host}\""))
            .collect::<Vec<_>>()
            .join(", ");
        fs::write(
            &self.config,
            format!("[remote]\nname = \"desktop\"\nhosts = [{hosts}]\n"),
        )
        .unwrap();
    }

    /// The environment of every process the test runs: a disposable home and Git identity, and
    /// the stand-in programs ahead of this machine's own.
    fn environment(&self, command: &mut Command) {
        let path = format!(
            "{}:{}",
            self.executables.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        command
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("XDG_RUNTIME_DIR", self.root.join("runtime"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("MIMUX_CONFIG", &self.config)
            .env("TEST_SSH_LOG", self.root.join("ssh.log"))
            .env("TEST_JUST_LOG", self.root.join("just.log"))
            .env("TEST_GUS_HOME", &self.gus_home);
    }

    fn git(&self, directory: &Path, arguments: &[&str]) -> String {
        let mut command = Command::new("git");
        self.environment(&mut command);
        let output = command
            .arg("-C")
            .arg(directory)
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, checkout: &Path, message: &str) -> String {
        fs::write(checkout.join(format!("{message}.txt")), message).unwrap();
        self.git(checkout, &["add", "-A"]);
        self.git(checkout, &["commit", "-q", "-m", message]);
        self.git(checkout, &["rev-parse", "HEAD"])
    }

    fn commit_on_desktop(&self, message: &str) -> String {
        self.commit(&self.desktop_checkout, message)
    }

    /// Writes a file that is not a program into the desktop's ignored `target/`, as a build
    /// would; it needs nothing to run.
    fn build_on_desktop(&self) {
        self.write_artifact(b"desktop build");
    }

    /// Places a dynamically linked program at the artifact path, so the receiving box must
    /// provide its libraries and the symbol versions it requires of them.
    fn build_program_on_desktop(&self) -> Vec<u8> {
        let program = fs::read(PROGRAM).unwrap();
        self.write_artifact(&program);
        program
    }

    fn write_artifact(&self, contents: &[u8]) {
        fs::write(self.desktop_checkout.join(".git/info/exclude"), "target/\n").unwrap();
        let artifact = self.desktop_checkout.join(ARTIFACT);
        fs::create_dir_all(artifact.parent().unwrap()).unwrap();
        fs::write(artifact, contents).unwrap();
    }

    /// Writes stand-ins for the gus's libraries, each defining only the given symbol versions,
    /// and returns their directory for `TEST_GUS_LIBRARIES`.
    fn gus_libraries(&self, libraries: &[(&str, &[&str])]) -> String {
        let directory = self.root.join("gus-libraries");
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        for (library, versions) in libraries {
            let mut contents = b"\x7fELF\0".to_vec();
            for version in *versions {
                contents.extend_from_slice(version.as_bytes());
                contents.push(0);
            }
            fs::write(directory.join(library), contents).unwrap();
        }
        directory.to_str().unwrap().to_owned()
    }

    fn deliver(&self, arguments: &[&str], environment: &[(&str, &str)]) -> Delivery {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mimux-dev"));
        self.environment(&mut command);
        let output = command
            .current_dir(&self.desktop_checkout)
            .arg("deliver")
            .args(arguments)
            .envs(environment.iter().copied())
            .output()
            .unwrap();
        Delivery::from(output)
    }

    fn take_log(&self, name: &str) -> Vec<String> {
        let log = self.root.join(name);
        let lines = fs::read_to_string(&log).unwrap_or_default();
        let _ = fs::remove_file(log);
        lines.lines().map(ToOwned::to_owned).collect()
    }

    fn take_install_runs(&self) -> Vec<String> {
        self.take_log("just.log")
    }

    fn take_ssh_hosts(&self) -> Vec<String> {
        self.take_log("ssh.log")
    }

    /// The install run in the gus's checkout, under the gus's bound on it: of this box's build
    /// with the artifact in place, or compiled there.
    fn checkout_install(&self, build: InstallBuild, arguments: &str) -> String {
        let flags = match build {
            InstallBuild::Prebuilt => "1|artifact",
            InstallBuild::Compile => "|",
        };
        format!(
            "{}|timeout|desktop|{flags}|{arguments}",
            self.gus_checkout.display()
        )
    }

    fn gus_head(&self) -> String {
        self.git(&self.gus_checkout, &["rev-parse", "HEAD"])
    }

    fn gus_installed(&self) -> Option<String> {
        let mut command = Command::new("git");
        self.environment(&mut command);
        let output = command
            .arg("-C")
            .arg(&self.gus_checkout)
            .args(["config", "--local", "mimux.installedcommit"])
            .output()
            .unwrap();
        output
            .status
            .success()
            .then(|| String::from_utf8(output.stdout).unwrap().trim().to_owned())
    }

    fn gus_worktree_prefix(&self) -> String {
        format!("{}.delivery-", self.gus_checkout.display())
    }

    fn gus_worktrees(&self) -> Vec<PathBuf> {
        let prefix = self.gus_worktree_prefix();
        fs::read_dir(self.gus_checkout.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().starts_with(&prefix))
            .collect()
    }
}

struct Delivery {
    success: bool,
    stdout: String,
    stderr: String,
}

impl From<Output> for Delivery {
    fn from(output: Output) -> Self {
        Self {
            success: output.status.success(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }
}

impl Delivery {
    fn succeeded(&self) -> &Self {
        assert!(
            self.success,
            "stdout: {}\nstderr: {}",
            self.stdout, self.stderr
        );
        self
    }

    fn failed(&self) -> &Self {
        assert!(
            !self.success,
            "stdout: {}\nstderr: {}",
            self.stdout, self.stderr
        );
        self
    }

    fn says(&self, expected: &str) -> &Self {
        assert!(
            self.stdout.contains(expected),
            "expected {expected:?} in stdout: {}\nstderr: {}",
            self.stdout,
            self.stderr
        );
        self
    }

    fn complains(&self, expected: &str) -> &Self {
        assert!(
            self.stderr.contains(expected),
            "expected {expected:?} in stderr: {}",
            self.stderr
        );
        self
    }
}

fn short(commit: &str) -> &str {
    &commit[..7]
}

#[test]
fn a_box_behind_fast_forwards_installs_this_box_build_once_and_records_the_commit() {
    let fixture = DeliveryFixture::new();
    let previous = fixture.gus_head();
    let head = fixture.commit_on_desktop("second");
    fixture.build_on_desktop();

    fixture
        .deliver(&["--artifact", ARTIFACT], &[])
        .succeeded()
        .says(&format!(
            "gus: installed {} from this box's build (fast-forwarded from {})",
            short(&head),
            short(&previous)
        ));

    assert_eq!(
        fixture.take_install_runs(),
        [fixture.checkout_install(InstallBuild::Prebuilt, "update")]
    );
    assert_eq!(
        fs::read_to_string(fixture.gus_checkout.join(ARTIFACT)).unwrap(),
        "desktop build"
    );
    assert_eq!(fixture.gus_head(), head);
    assert_eq!(fixture.gus_installed().as_deref(), Some(head.as_str()));
    let hosts = fixture.take_ssh_hosts();
    assert!(hosts.contains(&"desktop".to_owned()), "{hosts:?}");

    fixture
        .deliver(&["--artifact", ARTIFACT], &[])
        .succeeded()
        .says(&format!("gus: already installed {}", short(&head)));
    assert_eq!(fixture.take_install_runs(), Vec::<String>::new());
}

#[test]
fn a_box_whose_libraries_define_the_versions_a_program_requires_receives_it() {
    let fixture = DeliveryFixture::new();
    let head = fixture.commit_on_desktop("second");
    let program = fixture.build_program_on_desktop();

    fixture
        .deliver(&["--artifact", ARTIFACT], &[])
        .succeeded()
        .says(&format!(
            "gus: installed {} from this box's build",
            short(&head)
        ));

    assert_eq!(
        fixture.take_install_runs(),
        [fixture.checkout_install(InstallBuild::Prebuilt, "update")]
    );
    assert_eq!(
        fs::read(fixture.gus_checkout.join(ARTIFACT)).unwrap(),
        program
    );
}

#[test]
fn a_box_that_cannot_run_this_build_is_skipped_unless_asked_to_build_there() {
    let fixture = DeliveryFixture::new();
    let previous = fixture.gus_head();
    let head = fixture.commit_on_desktop("second");
    fixture.build_program_on_desktop();
    let old_libc = fixture.gus_libraries(&[("libc.so.6", &["GLIBC_2.2.5"])]);

    fixture
        .deliver(
            &["--artifact", ARTIFACT],
            &[("TEST_GUS_LIBRARIES", &old_libc)],
        )
        .succeeded()
        .says(
            "gus: not updated, because it cannot run this box's build: its libc.so.6 lacks GLIBC_",
        )
        .says(&format!(
            "pass --build-there to build {} there",
            short(&head)
        ));
    fixture
        .deliver(&["--artifact", ARTIFACT], &[("TEST_GUS_NO_LIBRARIES", "1")])
        .succeeded()
        .says("it lacks ")
        .says("libc.so.6");
    assert_eq!(fixture.take_install_runs(), Vec::<String>::new());
    assert_eq!(fixture.gus_head(), previous);
    assert!(!fixture.gus_checkout.join(ARTIFACT).exists());

    fixture
        .deliver(
            &["--artifact", ARTIFACT, "--build-there"],
            &[("TEST_GUS_LIBRARIES", &old_libc)],
        )
        .succeeded()
        .says(&format!("gus: installed {}, built there", short(&head)));
    assert_eq!(
        fixture.take_install_runs(),
        [fixture.checkout_install(InstallBuild::Compile, "update")]
    );
    assert_eq!(fixture.gus_installed().as_deref(), Some(head.as_str()));
}

#[test]
fn a_checkout_with_changes_or_without_artifacts_updates_no_box_unless_asked_to_build_there() {
    let fixture = DeliveryFixture::new();
    fixture.build_on_desktop();

    fixture
        .deliver(&["--artifact", "target/release/missing"], &[])
        .failed()
        .complains("artifact target/release/missing is not a file in");
    assert_eq!(fixture.take_ssh_hosts(), Vec::<String>::new());

    let previous = fixture.gus_head();
    let head = fixture.commit_on_desktop("second");
    fixture
        .deliver(&[], &[])
        .succeeded()
        .says("gus: not updated, because this delivery names no --artifact to send");
    fs::write(fixture.desktop_checkout.join("second.txt"), "changed").unwrap();
    fixture
        .deliver(&["--artifact", ARTIFACT], &[])
        .succeeded()
        .says("gus: not updated, because this checkout has uncommitted changes");
    assert_eq!(fixture.take_install_runs(), Vec::<String>::new());
    assert_eq!(fixture.gus_head(), previous);

    fixture
        .deliver(&["--artifact", ARTIFACT, "--build-there"], &[])
        .succeeded()
        .says(&format!("gus: installed {}, built there", short(&head)));
    assert_eq!(
        fixture.take_install_runs(),
        [fixture.checkout_install(InstallBuild::Compile, "update")]
    );
    assert!(!fixture.gus_checkout.join(ARTIFACT).exists());
}

#[test]
fn a_box_with_its_own_commits_keeps_its_build_unless_forced_to_install_from_a_worktree() {
    let fixture = DeliveryFixture::new();
    let gus_commit = fixture.commit(&fixture.gus_checkout, "gus-work");
    let head = fixture.commit_on_desktop("second");
    fixture.build_on_desktop();

    fixture
        .deliver(&["--artifact", ARTIFACT], &[])
        .succeeded()
        .says(&format!(
            "gus: kept its build because its checkout has commits this box lacks; pass --force to install {} there",
            short(&head)
        ));
    assert_eq!(fixture.take_install_runs(), Vec::<String>::new());

    fixture
        .deliver(
            &[
                "--force",
                "--artifact",
                ARTIFACT,
                "--",
                "just",
                "update",
                "--fast",
            ],
            &[],
        )
        .succeeded()
        .says(&format!(
            "gus: installed {} from this box's build in a temporary worktree",
            short(&head)
        ));
    let runs = fixture.take_install_runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!(
        runs[0].starts_with(&fixture.gus_worktree_prefix()),
        "{runs:?}"
    );
    assert!(
        runs[0].ends_with("|desktop|1|artifact|update --fast"),
        "{runs:?}"
    );
    assert_eq!(fixture.gus_worktrees(), Vec::<PathBuf>::new());
    assert_eq!(fixture.gus_head(), gus_commit);
    assert!(!fixture.gus_checkout.join(ARTIFACT).exists());
    assert_eq!(fixture.gus_installed().as_deref(), Some(head.as_str()));

    let next = fixture.commit_on_desktop("third");
    fixture
        .deliver(
            &["--force", "--artifact", ARTIFACT],
            &[("TEST_JUST_STATUS", "3")],
        )
        .failed()
        .complains("Error: gus: `just update` on gus failed")
        .complains("not delivered to: gus");
    assert_ne!(fixture.gus_installed().as_deref(), Some(next.as_str()));
    assert_eq!(fixture.gus_worktrees(), Vec::<PathBuf>::new());
}

#[test]
fn an_install_cut_off_from_the_box_keeps_its_temporary_worktree_and_names_it() {
    let fixture = DeliveryFixture::new();
    fixture.commit(&fixture.gus_checkout, "gus-work");
    let head = fixture.commit_on_desktop("second");
    fixture.build_on_desktop();

    let delivery = fixture.deliver(
        &["--force", "--artifact", ARTIFACT],
        &[("TEST_JUST_STATUS", "255")],
    );

    let worktrees = fixture.gus_worktrees();
    assert_eq!(worktrees.len(), 1, "{worktrees:?}");
    let shared_path = fixture
        .desktop_checkout
        .with_file_name(worktrees[0].file_name().unwrap());
    delivery
        .failed()
        .complains(&format!(
            "Error: gus: kept the temporary worktree {} on gus",
            shared_path.display()
        ))
        .complains("not delivered to: gus");
    assert_ne!(fixture.gus_installed().as_deref(), Some(head.as_str()));
}

#[test]
fn an_install_the_box_stops_at_its_bound_fails_and_removes_its_temporary_worktree() {
    let fixture = DeliveryFixture::new();
    fixture.commit(&fixture.gus_checkout, "gus-work");
    fixture.commit_on_desktop("second");
    fixture.build_on_desktop();

    fixture
        .deliver(
            &["--force", "--artifact", ARTIFACT],
            &[("TEST_JUST_STATUS", "124")],
        )
        .failed()
        .complains("Error: gus: `just update` on gus did not finish within ")
        .complains(" and was stopped there");
    assert_eq!(fixture.gus_worktrees(), Vec::<PathBuf>::new());
}

#[test]
fn a_dry_run_reports_what_each_box_would_do_and_changes_none() {
    let fixture = DeliveryFixture::new();
    let previous = fixture.gus_head();
    let head = fixture.commit_on_desktop("second");
    fixture.build_program_on_desktop();
    let old_libc = fixture.gus_libraries(&[("libc.so.6", &["GLIBC_2.2.5"])]);

    fixture
        .deliver(&["--artifact", ARTIFACT, "--dry-run"], &[])
        .succeeded()
        .says(&format!(
            "gus: would install {} from this box's build after fast-forwarding from {}",
            short(&head),
            short(&previous)
        ));
    fixture
        .deliver(
            &["--artifact", ARTIFACT, "--dry-run", "--build-there"],
            &[("TEST_GUS_LIBRARIES", &old_libc)],
        )
        .succeeded()
        .says(&format!(
            "gus: would install {}, built there after fast-forwarding from {}; it cannot run",
            short(&head),
            short(&previous)
        ));

    assert_eq!(fixture.take_install_runs(), Vec::<String>::new());
    assert_eq!(fixture.gus_head(), previous);
    assert_eq!(fixture.gus_installed(), None);
    assert!(!fixture.gus_checkout.join(ARTIFACT).exists());
    assert_eq!(fixture.gus_worktrees(), Vec::<PathBuf>::new());
}

#[test]
fn an_unreachable_box_is_reported_and_skipped() {
    let fixture = DeliveryFixture::new();
    fixture.configure_hosts(&["laptop"]);
    fixture.commit_on_desktop("second");

    fixture
        .deliver(&[], &[])
        .succeeded()
        .says("laptop: not updated: cannot reach host `laptop`");
    assert_eq!(fixture.take_ssh_hosts(), ["laptop"]);
    assert_eq!(fixture.take_install_runs(), Vec::<String>::new());

    fixture.configure_hosts(&[]);
    fixture
        .deliver(&[], &[])
        .succeeded()
        .says("no other box to deliver to");
    assert_eq!(fixture.take_ssh_hosts(), Vec::<String>::new());
}
