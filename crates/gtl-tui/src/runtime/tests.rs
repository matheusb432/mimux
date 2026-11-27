//! Which completed tasks draw at once, through the state the event loop applies them to.

use gtl_models::projects::scope::ProjectScopeFilter;
use gtl_wire::terminal_diff::{TerminalCommits, TerminalDiff, overview::TerminalOverview};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use tokio::time::Instant;

use super::{Done, FramePacer, Tasks};
use crate::{
    Launch, Presentation,
    app::{App, AppCommand},
    backend::{Snapshot, UserSettingsRead},
    dialog::Confirmation,
    document::Document,
    overview::{
        OverviewCommand, SectionLoaded, SectionRead,
        section::SectionContent,
        tests::pending::{path, seeded, three_pending},
    },
    projects::tests::{catalogue, loaded},
    views::View,
};

struct Session {
    app: App,
    tasks: Tasks,
    frames: FramePacer,
    output: Vec<u8>,
}

impl Session {
    fn new(launch: Launch) -> Self {
        let app = App::new(
            UserSettingsRead::Valid(Box::new(crate::tests::user_settings())),
            launch,
            ProjectScopeFilter::DefaultScope,
            Presentation {
                describe_failure: |error| error.to_string(),
                push_confirmation: |_| Confirmation {
                    heading: "Confirm push".into(),
                    details: Vec::new(),
                    question: String::new(),
                },
            },
            true,
        );
        let tasks = Tasks::new(app.saved_preferences(), false);
        let mut frames = FramePacer::new(Instant::now());
        frames.frame_drawn(Instant::now());
        Self {
            app,
            tasks,
            frames,
            output: Vec::new(),
        }
    }

    /// The pending Overview over three listed projects, all still reading.
    fn listing_three_projects() -> (Self, Vec<SectionRead>) {
        let mut session = Self::new(Launch::Pending { pinned: None });
        let overview = &mut session.app.overview;
        assert!(overview.take_listing_request().is_some());
        overview.listing_loaded(Ok(three_pending()));
        let reads = std::iter::from_fn(|| overview.take_read_request()).collect();
        (session, reads)
    }

    fn apply(&mut self, done: Done) {
        self.tasks
            .apply_paced(done, &mut self.app, &mut self.output, &mut self.frames)
            .unwrap();
    }

    /// Reports whether the frame `done` asks for is due at once, and draws it.
    fn apply_and_draw(&mut self, done: Done) -> Pace {
        self.apply(done);
        assert!(self.frames.wants_frame(), "every finished task redraws");
        let pace = match self.frames.deadline() {
            None => Pace::AtOnce,
            Some(_) => Pace::Deadline,
        };
        self.frames.frame_drawn(Instant::now());
        pace
    }

    /// Opens the diff `D` opens, its read still running.
    fn open_diff(&mut self) {
        let key = KeyEvent::new(KeyCode::Char('D'), KeyModifiers::NONE);
        let (command, _) = self.app.handle(&Event::Key(key));
        if let AppCommand::Overview(OverviewCommand::OpenDiff(opening)) = command {
            self.app.open_diff(opening);
        }
        assert_eq!(self.app.views.top(), View::Diff, "D opens the diff");
    }
}

#[derive(Debug, PartialEq)]
enum Pace {
    AtOnce,
    Deadline,
}

fn section_content(read: SectionRead) -> Done {
    let overview: TerminalOverview = seeded(&path("alpha"));
    let result = Ok(SectionContent::from_overview(overview, &read.source));
    Done::Section(SectionLoaded { read, result })
}

fn section_failure(read: SectionRead) -> Done {
    Done::Section(SectionLoaded {
        read,
        result: Err(anyhow::anyhow!("unreadable")),
    })
}

fn diff_content() -> Done {
    let diff = TerminalDiff::try_new(
        "Repository · HEAD".into(),
        Vec::new(),
        None,
        TerminalCommits::default(),
        Vec::new(),
    )
    .unwrap();
    Done::Snapshot(Ok(Snapshot {
        document: Document::from(diff),
        settings: None,
        anchor: None,
    }))
}

fn diff_failure() -> Done {
    Done::Snapshot(Err(anyhow::anyhow!("unreadable")))
}

/// A task finished while the top screen's content is settled, as a row read's does.
fn unrelated_task() -> Done {
    Done::Preferences(Ok(()))
}

#[test]
fn only_the_first_section_of_a_burst_draws_at_once() {
    let (mut session, mut reads) = Session::listing_three_projects();
    let last = reads.pop().unwrap();
    let second = reads.pop().unwrap();
    let first = reads.pop().unwrap();

    assert_eq!(session.apply_and_draw(section_content(first)), Pace::AtOnce);
    assert_eq!(
        session.apply_and_draw(section_content(second)),
        Pace::Deadline
    );
    assert_eq!(
        session.apply_and_draw(section_content(last)),
        Pace::Deadline
    );
}

#[test]
fn sections_finishing_together_share_one_early_frame() {
    let (mut session, reads) = Session::listing_three_projects();
    for read in reads {
        session.apply(section_content(read));
    }
    assert_eq!(session.frames.deadline(), None);

    session.frames.frame_drawn(Instant::now());
    assert!(!session.frames.wants_frame());
    assert_eq!(session.apply_and_draw(unrelated_task()), Pace::Deadline);
}

#[test]
fn a_failed_section_keeps_the_deadline_until_one_shows_content() {
    let (mut session, mut reads) = Session::listing_three_projects();
    let failed = reads.pop().unwrap();
    let first = reads.pop().unwrap();

    assert_eq!(
        session.apply_and_draw(section_failure(failed)),
        Pace::Deadline
    );
    assert_eq!(session.apply_and_draw(section_content(first)), Pace::AtOnce);
}

#[test]
fn a_section_finishing_behind_another_screen_keeps_the_deadline() {
    let (mut session, mut reads) = Session::listing_three_projects();
    session.app.show(View::Settings);

    assert_eq!(
        session.apply_and_draw(section_content(reads.pop().unwrap())),
        Pace::Deadline
    );
}

#[test]
fn each_opened_diff_draws_its_first_content_at_once() {
    let (mut session, mut reads) = Session::listing_three_projects();
    session.apply_and_draw(section_content(reads.pop().unwrap()));

    session.open_diff();
    assert_eq!(session.apply_and_draw(diff_content()), Pace::AtOnce);

    session.app.show(View::Overview);
    session.open_diff();
    assert_eq!(session.apply_and_draw(diff_content()), Pace::AtOnce);
}

#[test]
fn a_loaded_diff_keeps_the_deadline() {
    let (mut session, mut reads) = Session::listing_three_projects();
    session.apply_and_draw(section_content(reads.pop().unwrap()));
    session.open_diff();
    session.apply_and_draw(diff_content());

    assert_eq!(session.apply_and_draw(diff_content()), Pace::Deadline);
    assert_eq!(session.apply_and_draw(diff_failure()), Pace::Deadline);
    assert_eq!(session.apply_and_draw(unrelated_task()), Pace::Deadline);
}

#[test]
fn a_failed_diff_read_keeps_the_deadline_until_a_read_shows_content() {
    let (mut session, mut reads) = Session::listing_three_projects();
    session.apply_and_draw(section_content(reads.pop().unwrap()));
    session.open_diff();

    assert_eq!(session.apply_and_draw(diff_failure()), Pace::Deadline);
    assert_eq!(session.apply_and_draw(unrelated_task()), Pace::Deadline);
    assert_eq!(session.apply_and_draw(diff_content()), Pace::AtOnce);
}

#[test]
fn a_diff_read_finishing_behind_settings_keeps_the_deadline() {
    let (mut session, mut reads) = Session::listing_three_projects();
    session.apply_and_draw(section_content(reads.pop().unwrap()));
    session.open_diff();
    session.app.show(View::Settings);

    assert_eq!(session.apply_and_draw(diff_content()), Pace::Deadline);
}

#[test]
fn a_section_finishing_behind_a_loading_diff_waits_for_the_diff_content() {
    let (mut session, mut reads) = Session::listing_three_projects();
    let first = reads.pop().unwrap();
    let second = reads.pop().unwrap();
    session.apply_and_draw(section_content(first));
    session.open_diff();

    assert_eq!(
        session.apply_and_draw(section_content(second)),
        Pace::Deadline
    );
    assert_eq!(session.apply_and_draw(diff_content()), Pace::AtOnce);
}

fn pager(session: &Session) -> &crate::pager::Pager {
    &session.app.diff.as_ref().unwrap().pager
}

#[tokio::test]
async fn closing_the_diff_stops_its_read_and_releases_its_comparison() {
    let (mut session, mut reads) = Session::listing_three_projects();
    session.apply(section_content(reads.pop().unwrap()));
    session.open_diff();
    session.apply(diff_content());
    session.tasks.snapshot = Some(tokio::spawn(std::future::pending()));

    session.app.views.show(View::Settings);
    session.tasks.sync(&mut session.app);
    assert!(
        session.tasks.snapshot.is_some(),
        "a diff under Settings stays open"
    );
    assert!(pager(&session).has_loaded());

    session.app.show(View::Overview);
    session.tasks.sync(&mut session.app);
    assert!(
        session.tasks.snapshot.is_none(),
        "the closed diff's read stops"
    );
    assert!(!pager(&session).has_loaded(), "its comparison is released");
}

#[test]
fn statuses_whose_following_ended_follow_again_once_the_retry_is_due() {
    let mut session = Session::new(Launch::Pending { pinned: None });
    session.app.projects = loaded(catalogue());
    assert!(session.app.projects.take_status_selection().is_some());
    session.tasks.status_retry.followed(Instant::now());

    session.apply(Done::Status(None));
    assert!(
        session.tasks.status_retry.deadline().is_some(),
        "an ended follow schedules a retry"
    );
    assert!(session.app.projects.take_status_selection().is_none());

    session.apply(Done::StatusRetry);
    assert_eq!(session.tasks.status_retry.deadline(), None);
    assert!(
        session.app.projects.take_status_selection().is_some(),
        "the due retry follows the statuses again"
    );
}
