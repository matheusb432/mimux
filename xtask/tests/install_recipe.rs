//! The root `just install` recipe's choice of components and where it puts them, run in a
//! disposable checkout and home with stand-ins for `just`, `cargo`, and `uname` that record the
//! commands the recipe runs.

#![cfg(test)]
#![cfg(target_os = "linux")]

use std::{
    env, fs,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tempfile::TempDir;

const WORKSPACE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
/// The executables a release build leaves in `target/install/release` for the recipe to place.
const BUILT_EXECUTABLES: [&str; 8] = [
    "mimux",
    "mimux-server",
    "mimux-gui",
    "mimux-pet",
    "git-tools",
    "pwf",
    "pwf-nvim",
    "pwf-mcp",
];
const RECORDING_STAND_IN: &str = "#!/bin/sh\necho \"${0##*/} $*\" >>\"$COMMANDS_LOG\"\n";

/// A checkout holding a finished release build, a home, and a `PATH` of stand-ins.
struct Machine {
    directory: TempDir,
}

impl Machine {
    fn new() -> Self {
        let machine = Self {
            directory: TempDir::new().unwrap(),
        };
        let release = machine.checkout().join("target/install/release");
        fs::create_dir_all(&release).unwrap();
        for executable in BUILT_EXECUTABLES {
            fs::write(release.join(executable), executable).unwrap();
        }
        for directory in [machine.home(), machine.bin(), machine.invocation()] {
            fs::create_dir_all(directory).unwrap();
        }
        for tool in ["bash", "install", "uname"] {
            symlink(on_path(tool), machine.bin().join(tool)).unwrap();
        }
        for tool in ["just", "cargo"] {
            machine.stand_in(tool, RECORDING_STAND_IN);
        }
        machine
    }

    fn with_gnome_shell() -> Self {
        let machine = Self::new();
        machine.stand_in("gnome-shell", "#!/bin/sh\n");
        machine
    }

    fn on_macos() -> Self {
        let machine = Self::new();
        fs::remove_file(machine.bin().join("uname")).unwrap();
        machine.stand_in("uname", "#!/bin/sh\necho Darwin\n");
        machine
    }

    fn stand_in(&self, tool: &str, script: &str) {
        let path = self.bin().join(tool);
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn checkout(&self) -> PathBuf {
        self.directory.path().join("checkout")
    }

    fn home(&self) -> PathBuf {
        self.directory.path().join("home")
    }

    fn bin(&self) -> PathBuf {
        self.directory.path().join("bin")
    }

    /// Where `just` runs from, apart from the checkout the recipe works in.
    fn invocation(&self) -> PathBuf {
        self.directory.path().join("invocation")
    }

    fn install(&self, arguments: &[&str], current_desktop: Option<&str>) -> Output {
        let mut command = Command::new(on_path("just"));
        command
            .arg("--justfile")
            .arg(Path::new(WORKSPACE_ROOT).join("justfile"))
            .arg("--working-directory")
            .arg(self.checkout())
            .arg("install")
            .args(arguments)
            .current_dir(self.invocation())
            .env_clear()
            .env("PATH", self.bin())
            .env("HOME", self.home())
            .env("COMMANDS_LOG", self.directory.path().join("commands"));
        if let Some(current_desktop) = current_desktop {
            command.env("XDG_CURRENT_DESKTOP", current_desktop);
        }
        command.output().unwrap()
    }

    fn install_succeeds(&self, arguments: &[&str], current_desktop: Option<&str>) -> String {
        let output = self.install(arguments, current_desktop);
        assert!(
            output.status.success(),
            "just install {arguments:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// The commands the recipe ran through the stand-ins, in order.
    fn commands(&self) -> Vec<String> {
        fs::read_to_string(self.directory.path().join("commands"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn on_path(tool: &str) -> PathBuf {
    let found = env::split_paths(&env::var_os("PATH").unwrap())
        .map(|directory| directory.join(tool))
        .find(|path| path.is_file());
    assert!(found.is_some(), "{tool} is not on PATH");
    found.unwrap()
}

/// Every file beneath `directory`, relative to it and sorted.
fn files_beneath(directory: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push(
                    path.strip_prefix(directory)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    files.sort();
    files
}

#[test]
fn without_names_it_installs_every_linux_component_and_leaves_mimux_shell_out_without_gnome() {
    let machine = Machine::new();

    let printed = machine.install_succeeds(&["--no-build"], Some("Hyprland"));

    assert_eq!(
        files_beneath(&machine.home()),
        [
            ".cargo/bin/mimux",
            ".cargo/bin/mimux-gui",
            ".cargo/bin/mimux-server",
            ".cargo/bin/pwf",
            ".cargo/bin/pwf-mcp",
            ".cargo/bin/pwf-nvim",
            ".local/bin/git-tools",
            ".local/bin/gtl",
            ".local/bin/mimux-pet",
        ]
    );
    assert_eq!(
        fs::read_to_string(machine.home().join(".local/bin/gtl")).unwrap(),
        "git-tools"
    );
    assert!(
        fs::metadata(machine.home().join(".cargo/bin/mimux"))
            .unwrap()
            .permissions()
            .mode()
            & 0o111
            != 0
    );
    assert!(
        printed.contains("just install gnome-shell"),
        "says how to install Mimux Shell anyway: {printed}"
    );
    assert_eq!(machine.commands(), Vec::<String>::new());
}

#[test]
fn without_names_it_installs_mimux_shell_where_gnome_shell_is_installed_or_runs() {
    for (machine, current_desktop) in [
        (Machine::with_gnome_shell(), None),
        (Machine::new(), Some("ubuntu:GNOME")),
    ] {
        machine.install_succeeds(&["--no-build"], current_desktop);

        assert_eq!(
            machine.commands(),
            ["just gui shell-install"],
            "{current_desktop:?}"
        );
    }
}

#[test]
fn a_prefix_takes_every_named_executable_and_a_relative_one_starts_where_just_ran() {
    let machine = Machine::new();

    machine.install_succeeds(
        &["--no-build", "--prefix", "staged", "cli", "pet", "gtl"],
        None,
    );

    assert_eq!(
        files_beneath(&machine.invocation()),
        [
            "staged/bin/git-tools",
            "staged/bin/gtl",
            "staged/bin/mimux",
            "staged/bin/mimux-pet",
            "staged/bin/mimux-server",
        ]
    );
    assert_eq!(files_beneath(&machine.home()), Vec::<String>::new());
}

#[test]
fn a_build_compiles_only_the_named_packages_after_the_setup_they_need() {
    let pet = Machine::new();
    pet.install_succeeds(&["pet", "--", "--jobs", "2"], None);
    assert_eq!(
        pet.commands(),
        [
            "just share-zig-cc",
            "cargo build --release --locked --target-dir target/install -p mimux-pet --jobs 2",
        ]
    );

    let terminal = Machine::new();
    terminal.install_succeeds(&["cli", "gui"], None);
    assert_eq!(
        terminal.commands(),
        [
            "just share-zig-cc",
            "just infra migrate-dev",
            "just frontend build --release",
            "just fetch-ghostty-vt",
            "cargo build --release --locked --target-dir target/install -p mimux -p mimux-gui",
        ]
    );
}

#[test]
fn an_unknown_component_fails_before_anything_builds_or_installs() {
    let machine = Machine::new();

    let output = machine.install(&["cli", "terminal"], None);

    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown component terminal"));
    assert_eq!(machine.commands(), Vec::<String>::new());
    assert_eq!(files_beneath(&machine.home()), Vec::<String>::new());
}

#[test]
fn off_linux_it_installs_the_cli_through_cargo_install_and_refuses_the_rest() {
    let machine = Machine::on_macos();

    machine.install_succeeds(&["--prefix", "staged"], None);
    let staged = fs::canonicalize(machine.invocation())
        .unwrap()
        .join("staged");
    assert_eq!(
        machine.commands(),
        [format!("just cli update --root {}", staged.display())]
    );

    for arguments in [&["--no-build"][..], &["pet"]] {
        let output = machine.install(arguments, None);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("installs on Linux only"),
            "{arguments:?}"
        );
    }
}
