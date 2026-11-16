//! Startup projects: the scratch sessions they open in their folders, opening them again, and the
//! scratch session when none opens.

use super::*;

/// Each session the stub multiplexer started, in order, with the folder it started it in.
fn new_sessions(fixture: &Fixture) -> Vec<(String, PathBuf)> {
    fixture
        .tmux_calls()
        .lines()
        .filter_map(|call| call.strip_prefix("new-session -d -s "))
        .filter_map(|started| started.split_once(" -c "))
        .map(|(session, folder)| (session.to_owned(), PathBuf::from(folder)))
        .collect()
}

/// Opens the list, selects the row titled `title`, and kills its session there.
fn kill_row(shell: &mut WindowShell, list: &mut QuakeList, title: &str) {
    list_command(shell, list, QuakeListCommand::Toggle);
    let index = list
        .view(&QuakeContext::from_shell(shell))
        .unwrap()
        .rows
        .iter()
        .position(|row| row.title == title)
        .unwrap();
    list_command(shell, list, QuakeListCommand::Select(index));
    list_command(shell, list, QuakeListCommand::Kill);
    list_command(shell, list, QuakeListCommand::Activate);
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_projects_open_scratch_sessions_in_their_folders_in_order_and_the_log_names_skipped_ones()
 {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    fixture.add_project("DLT", "delta", "delta").await;
    // The server keeps names apart by ASCII case only, so these two share a name.
    fixture.add_project("NDA", "Ñandu", "nandu-a").await;
    fixture.add_project("NDB", "ñandu", "nandu-b").await;
    fixture.pause_project("GAM").await;
    // By name, by ID in another case, paused, a name two projects share, and no project.
    fixture.configure_window(
        "[quake]\nstartup_projects = [\"Delta\", \"alp\", \"gam\", \"ÑANDU\", \"gone\"]\n",
    );
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until(
            "opened a scratch session for each startup project before the restored session, on \
             the one shown last",
            |shell| {
                quake_keys(shell) == ["quake:quake-1", "quake:quake-2", "quake:quake"]
                    && selected(shell) == tab(shell, "quake")
                    && shows(shell, "quake-1", "ATTACHED quake-1")
                    && shows(shell, "quake-2", "ATTACHED quake-2")
            },
        )
        .await;
    let (delta, alpha) = (
        fixture.project_directory("delta"),
        fixture.project_directory("alpha"),
    );
    assert_eq!(
        new_sessions(&fixture)[1..],
        [("quake-1".to_owned(), delta), ("quake-2".to_owned(), alpha)],
        "each startup project's session started in its folder, and no project's own session \
         started: {}",
        fixture.tmux_calls()
    );
    let row: Vec<_> = fixture
        .window
        .shell
        .tab_row()
        .into_iter()
        .map(|entry| entry.label.primary)
        .collect();
    assert_eq!(
        row,
        ["quake-1", "quake-2", "quake"],
        "startup tabs are scratch tabs"
    );
    let log = fixture.quake_log();
    for (entry, why) in [
        (
            "entry=gam project=GAM",
            "skipping a startup project, which is paused",
        ),
        (
            "entry=ÑANDU projects=\"NDA, NDB\"",
            "skipping a startup project whose name several projects share",
        ),
        (
            "entry=gone",
            "skipping a startup project, which no project's ID or name matches",
        ),
    ] {
        assert!(
            log.lines()
                .any(|line| line.contains(entry) && line.contains(why)),
            "the log names {entry}: {log}"
        );
    }

    // A startup project's closed tab opens again at the next launch, which starts nothing.
    let id = tab(&fixture.window.shell, "quake-1").unwrap();
    fixture.window.shell.close_by_user(id);
    fixture
        .window
        .until("closed delta's session", |shell| {
            quake_keys(shell) == ["quake:quake-2", "quake:quake"]
        })
        .await;
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("opened delta's session again", |shell| {
            quake_keys(shell) == ["quake:quake-1", "quake:quake-2", "quake:quake"]
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    assert_eq!(new_sessions(&fixture).len(), 3, "{}", fixture.tmux_calls());
    assert_eq!(work_saved(&mut fixture).await, ["beta", "alpha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_startup_projects_session_opens_again_while_it_runs_and_a_new_one_starts_once_it_ended() {
    let mut fixture =
        Fixture::start_quake_configured("[quake]\nstartup_projects = [\"alpha\", \"beta\"]\n")
            .await;
    let both_attached = |shell: &WindowShell, alpha: &str, beta: &str| {
        quake_keys(shell).get(..2) == Some(&[format!("quake:{alpha}"), format!("quake:{beta}")][..])
            && shows(shell, alpha, &format!("ATTACHED {alpha}"))
            && shows(shell, beta, &format!("ATTACHED {beta}"))
    };
    fixture
        .window
        .until(
            "started a scratch session in each project's folder",
            |shell| quake_keys(shell).len() == 2 && both_attached(shell, "quake", "quake-1"),
        )
        .await;
    let (alpha, beta) = (
        fixture.project_directory("alpha"),
        fixture.project_directory("beta"),
    );
    assert_eq!(
        new_sessions(&fixture),
        [
            ("quake".to_owned(), alpha.clone()),
            ("quake-1".to_owned(), beta.clone())
        ]
    );

    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("opened both running sessions again", |shell| {
            quake_keys(shell).len() == 2 && both_attached(shell, "quake", "quake-1")
        })
        .await;
    assert_eq!(new_sessions(&fixture).len(), 2, "{}", fixture.tmux_calls());

    // Alpha's session ends while the quake is away.
    fixture.set_running("quake", false);
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("started alpha a new session", |shell| {
            quake_keys(shell).len() == 2 && both_attached(shell, "quake", "quake-1")
        })
        .await;
    assert_eq!(new_sessions(&fixture)[2..], [("quake".to_owned(), alpha)]);

    // Beta's session is killed, and a new scratch session takes its name.
    let mut list = QuakeList::default();
    kill_row(&mut fixture.window.shell, &mut list, "quake-1");
    fixture
        .window
        .until("killed beta's session", |shell| {
            quake_keys(shell) == ["quake:quake"]
        })
        .await;
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started a scratch session", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    let (scratch, home) = new_sessions(&fixture).pop().unwrap();
    assert_eq!(scratch, "quake-1");
    assert_ne!(home, beta, "{}", fixture.tmux_calls());
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until(
            "started beta a new session beside the restored scratch session",
            |shell| {
                quake_keys(shell) == ["quake:quake", "quake:quake-2", "quake:quake-1"]
                    && both_attached(shell, "quake", "quake-2")
            },
        )
        .await;
    assert_eq!(new_sessions(&fixture)[4..], [("quake-2".to_owned(), beta)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quake_starts_a_scratch_session_when_no_startup_project_opens() {
    let mut fixture =
        Fixture::start_quake_configured("[quake]\nstartup_projects = \"beta\"\n").await;
    fixture
        .window
        .until(
            "named the invalid setting and started a scratch session",
            |shell| {
                shell.status().message.contains("`quake.startup_projects`")
                    && quake_keys(shell) == ["quake:quake"]
                    && shows(shell, "quake", "ATTACHED quake")
            },
        )
        .await;

    fixture.configure_window("[quake]\nstartup_projects = [\"gone\"]\n");
    let id = tab(&fixture.window.shell, "quake").unwrap();
    fixture.window.shell.close_by_user(id);
    fixture
        .window
        .until("closed the scratch session", |shell| {
            quake_keys(shell).is_empty()
        })
        .await;
    fixture.relaunch(Controller::Quake).await;
    fixture
        .window
        .until("started another scratch session", |shell| {
            quake_keys(shell) == ["quake:quake-1"] && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    assert_eq!(fixture.window.shell.status().message, "");
}
