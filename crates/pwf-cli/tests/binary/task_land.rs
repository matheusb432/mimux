//! `pwf task land` against real Git repositories, with stand-ins for `ssh` and `rsync` that reach
//! the other box's home directory on this host.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use crate::support::{DatabaseFixture, project_id};

struct LandFixture {
    database: DatabaseFixture,
    root: tempfile::TempDir,
    checkout: PathBuf,
    worktree: PathBuf,
    path: String,
}

impl LandFixture {
    /// Registers ALP with a checkout below the home directory, adds ALP-0001, and gives it the
    /// session worktree `alpha.alp1` with two commits.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let database = DatabaseFixture::new(root.path().join("projects.sqlite3")).unwrap();
        let home = root.path().join("home");
        let checkout = home.join("src/alpha");
        let tasks = root.path().join("notes/alpha");
        fs::create_dir_all(&checkout).unwrap();
        fs::create_dir_all(&tasks).unwrap();
        fs::write(
            root.path().join("gitconfig"),
            "[user]\n\tname = Land Test\n\temail = land@example.com\n[init]\n\tdefaultBranch = main\n",
        )
        .unwrap();
        let binaries = root.path().join("bin");
        fs::create_dir_all(&binaries).unwrap();
        for name in ["ssh", "rsync"] {
            let stand_in = binaries.join(name);
            fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures")
                    .join(format!("{name}-stub.sh")),
                &stand_in,
            )
            .unwrap();
            fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::create_dir_all(root.path().join("ssh-homes")).unwrap();
        let fixture = Self {
            database,
            checkout: checkout.clone(),
            worktree: home.join("src/alpha.alp1"),
            path: format!(
                "{}:{}",
                binaries.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
            root,
        };
        fixture.git(&checkout, &["init", "--quiet"]);
        fs::write(checkout.join(".gitignore"), ".artifacts/\n").unwrap();
        fs::write(checkout.join("README.md"), "alpha\n").unwrap();
        fixture.git(&checkout, &["add", "."]);
        fixture.git(&checkout, &["commit", "--quiet", "-m", "start"]);
        fixture.database.add_directory_project(
            &project_id("ALP").unwrap(),
            "alpha",
            &checkout,
            &tasks,
        );
        fixture.pwf(&["task", "add", "alpha", "Ship it / ship it"]);
        let worktree = fixture.worktree.to_string_lossy().into_owned();
        fixture.git(
            &checkout,
            &[
                "worktree", "add", "--quiet", "-b", "alp1", &worktree, "HEAD",
            ],
        );
        for (file, message) in [("one.txt", "add one"), ("two.txt", "add two")] {
            fs::write(fixture.worktree.join(file), message).unwrap();
            fixture.git(&fixture.worktree, &["add", file]);
            fixture.git(&fixture.worktree, &["commit", "--quiet", "-m", message]);
        }
        fixture
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("PATH", &self.path)
            .env("GIT_CONFIG_GLOBAL", self.root.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("SSH_STUB_HOMES", self.root.path().join("ssh-homes"))
            .env(
                "PWF_REPLICATION_CONFIG",
                self.root.path().join("replication.toml"),
            );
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
        assert!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    fn pwf(&self, arguments: &[&str]) -> String {
        let output = self.pwf_output(&self.home(), arguments);
        assert!(
            output.status.success(),
            "pwf {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn pwf_output(&self, directory: &Path, arguments: &[&str]) -> Output {
        let mut command = self.database.command_args(arguments);
        self.environment(&mut command);
        command.current_dir(directory).output().unwrap()
    }

    /// Runs land from inside the worktree, as the agent working there does.
    fn land(&self) -> Output {
        self.pwf_output(
            &self.worktree,
            &["task", "land", "alp1", "--report", "Shipped."],
        )
    }

    fn set_landing(&self, arguments: &[&str]) {
        let mut command = vec!["project", "edit", "alpha"];
        command.extend(arguments);
        self.pwf(&command);
    }

    /// Names this box `tower` with the peer `gus`, whose home the stand-ins reach when it has
    /// one.
    fn configure_peer(&self, reachable: bool) -> PathBuf {
        fs::write(
            self.root.path().join("replication.toml"),
            "box_name = \"tower\"\npeer_socket_dir = \"/nonexistent\"\npeers = [\"gus\"]\n",
        )
        .unwrap();
        let homes = self.root.path().join("ssh-homes");
        fs::write(
            homes.join("tower"),
            self.home().to_string_lossy().as_bytes(),
        )
        .unwrap();
        let peer_home = self.root.path().join("peer-home");
        if reachable {
            fs::create_dir_all(peer_home.join("src")).unwrap();
            fs::write(homes.join("gus"), peer_home.to_string_lossy().as_bytes()).unwrap();
            let checkout = self.checkout.to_string_lossy().into_owned();
            let clone = peer_home.join("src/alpha").to_string_lossy().into_owned();
            self.git(&peer_home, &["clone", "--quiet", &checkout, &clone]);
        }
        peer_home.join("src/alpha")
    }

    fn main(&self, checkout: &Path) -> String {
        self.git(checkout, &["rev-parse", "refs/heads/main"])
    }

    fn task(&self) -> serde_json::Value {
        let mut command = self
            .database
            .command_args(&["task", "get", "ALP-0001", "--long=json"]);
        self.environment(&mut command);
        let output = command.output().unwrap();
        assert!(output.status.success());
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn assert_nothing_moved(&self, main_before: &str) {
        assert_eq!(self.main(&self.checkout), main_before);
        assert!(self.worktree.join("one.txt").exists());
        assert_eq!(self.task()["status"], "active");
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn landing_off_refuses_and_names_the_setting_that_turns_it_on() {
    let fixture = LandFixture::new();
    let main_before = fixture.main(&fixture.checkout);

    let output = fixture.land();

    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    let message = stderr(&output);
    assert!(
        message.contains("landing is off for project ALP"),
        "{message}"
    );
    assert!(
        message.contains("pwf project edit ALP --land builtin"),
        "{message}"
    );
    fixture.assert_nothing_moved(&main_before);
}

#[test]
fn a_dirty_worktree_or_a_branch_behind_main_is_refused_before_anything_moves() {
    let fixture = LandFixture::new();
    fixture.set_landing(&["--land", "builtin"]);
    let main_before = fixture.main(&fixture.checkout);

    fs::write(fixture.worktree.join("draft.txt"), "unsaved").unwrap();
    let output = fixture.land();
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(message.contains("commit or drop the changes"), "{message}");
    assert!(message.contains("?? draft.txt"), "{message}");
    fixture.assert_nothing_moved(&main_before);
    fs::remove_file(fixture.worktree.join("draft.txt")).unwrap();

    fs::write(fixture.checkout.join("hotfix.txt"), "fix").unwrap();
    fixture.git(&fixture.checkout, &["add", "hotfix.txt"]);
    fixture.git(&fixture.checkout, &["commit", "--quiet", "-m", "hotfix"]);
    let main_before = fixture.main(&fixture.checkout);
    let output = fixture.land();
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(
        message.contains("alp1 cannot fast-forward main"),
        "{message}"
    );
    assert!(message.contains("rebase it onto main"), "{message}");
    fixture.assert_nothing_moved(&main_before);
}

#[test]
fn builtin_landing_moves_main_here_and_on_the_peer_then_closes_the_task_and_empties_the_worktree() {
    let fixture = LandFixture::new();
    fixture.set_landing(&["--land", "builtin"]);
    let peer_checkout = fixture.configure_peer(true);
    let main_before = fixture.main(&fixture.checkout);
    let branch_head = fixture.git(&fixture.worktree, &["rev-parse", "HEAD"]);
    assert_ne!(branch_head, main_before);
    let lfs_object = fixture.checkout.join(".git/lfs/objects/ab/cd/abcd1234");
    fs::create_dir_all(lfs_object.parent().unwrap()).unwrap();
    fs::write(&lfs_object, "large file").unwrap();
    fs::create_dir_all(fixture.worktree.join(".artifacts/alp1")).unwrap();
    fs::write(fixture.worktree.join(".artifacts/alp1/notes.md"), "notes").unwrap();
    let earlier_landing = fixture.home().join("src/alpha.alp0");
    fs::create_dir_all(&earlier_landing).unwrap();

    let output = fixture.land();

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "landed alp1 on main at {} (2 commits); gus synced; ALP-0001 closed; worktree \
             removed, continue in {}\n",
            &branch_head[..12],
            fixture.checkout.display()
        )
    );
    assert_eq!(fixture.main(&fixture.checkout), branch_head);
    assert_eq!(fixture.main(&peer_checkout), branch_head);
    assert!(peer_checkout.join("one.txt").exists());
    assert!(
        peer_checkout
            .join(".git/lfs/objects/ab/cd/abcd1234")
            .exists()
    );
    assert_eq!(
        fs::read_to_string(fixture.checkout.join(".artifacts/alp1/notes.md")).unwrap(),
        "notes"
    );
    assert!(fixture.worktree.is_dir());
    assert_eq!(fs::read_dir(&fixture.worktree).unwrap().count(), 0);
    assert!(!earlier_landing.exists());
    assert_eq!(
        fixture.git(&fixture.checkout, &["worktree", "list", "--porcelain"]),
        format!(
            "worktree {}\nHEAD {branch_head}\nbranch refs/heads/main",
            fixture.checkout.display()
        )
    );
    assert_eq!(
        fixture.git(&fixture.checkout, &["branch", "--list", "alp1"]),
        ""
    );
    let task = fixture.task();
    assert_eq!(task["status"], "done");
    assert_eq!(
        task["commits"],
        format!("{}..{}", &main_before[..12], &branch_head[..12])
    );
    assert!(
        task["body"].as_str().unwrap().contains("Shipped."),
        "{task}"
    );
}

#[test]
fn an_unreachable_peer_is_reported_and_the_landing_still_finishes() {
    let fixture = LandFixture::new();
    fixture.set_landing(&["--land", "builtin"]);
    fixture.configure_peer(false);
    // No worktree is on the session branch, so land takes the one it runs in.
    fixture.git(&fixture.worktree, &["branch", "--quiet", "-m", "ship-it"]);

    let output = fixture.land();

    assert!(output.status.success(), "{}", stderr(&output));
    let line = String::from_utf8(output.stdout).unwrap();
    assert!(line.starts_with("landed ship-it on main at "), "{line}");
    assert!(
        line.contains(
            "; gus skipped (unreachable: ssh: connect to host gus port 22: Connection refused); \
             ALP-0001 closed;"
        ),
        "{line}"
    );
    assert_eq!(
        fixture.git(&fixture.checkout, &["branch", "--list", "ship-it"]),
        ""
    );
    assert_eq!(fixture.task()["status"], "done");
}

#[test]
fn a_landing_command_lands_from_the_worktree_and_must_leave_the_branch_on_main() {
    let fixture = LandFixture::new();
    fixture.set_landing(&["--land-command", "true"]);
    let main_before = fixture.main(&fixture.checkout);

    let output = fixture.land();

    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(
        message.contains("the landing command `true` finished without landing"),
        "{message}"
    );
    assert!(message.contains("main did not move"), "{message}");
    fixture.assert_nothing_moved(&main_before);

    fixture.set_landing(&[
        "--land-command",
        "git -C ../alpha merge --ff-only --quiet alp1 && false",
    ]);
    let branch_head = fixture.git(&fixture.worktree, &["rev-parse", "HEAD"]);
    let output = fixture.land();
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(
        message.contains(&format!(
            "land stopped after main moved to {}: the landing command",
            &branch_head[..12]
        )),
        "{message}"
    );
    assert!(message.contains("run land again to finish"), "{message}");
    assert_eq!(fixture.task()["status"], "active");

    fixture.set_landing(&[
        "--land-command",
        "echo landing >&2 && git -C ../alpha merge --ff-only --quiet alp1",
    ]);

    let output = fixture.land();

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stderr(&output), "landing\n");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "landed alp1 on main at {} (0 commits by `echo landing >&2 && git -C ../alpha \
             merge --ff-only --quiet alp1`); other boxes left to the command; ALP-0001 closed; \
             worktree removed, continue in {}\n",
            &branch_head[..12],
            fixture.checkout.display()
        )
    );
    assert_eq!(fixture.main(&fixture.checkout), branch_head);
    assert_eq!(fs::read_dir(&fixture.worktree).unwrap().count(), 0);
    assert_eq!(
        fixture.git(&fixture.checkout, &["branch", "--list", "alp1"]),
        ""
    );
    assert_eq!(fixture.task()["status"], "done");
}
