//! The card over invented profiles and projects, answered as the desktop answers it.

#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]
#![allow(
    clippy::panic,
    reason = "a test stops at a request or view of another kind"
)]

use mimux_models::{
    HostSession, ProfileFileFilter, ProfileName, Project, ProjectAppearance, ProjectMuxSessionName,
    ProjectName, ProjectPath, ProjectQuickReadMode, ProjectStatus, ProjectUpdateWarnings, SetField,
    profiles::{appearance::ProfileAppearance, update::ObservedChange},
    project::upload_directory::ProjectUploadDirectoryKind,
    rgb_color::preset_color::PresetColor,
    terminal_catalog::TerminalCatalogSession,
};

use super::*;
use crate::{
    test_fixtures::{local, project_id},
    window_shell::palette::{Notice, PaletteOpening, PalettePage},
};

const TEAL: ProjectColor = ProjectColor::from_rgb(0x39, 0xa8, 0x9f);
const VIOLET: ProjectColor = ProjectColor::from_rgb(0x9a, 0x7b, 0xe8);

fn profile_id(id: i64) -> ProfileId {
    ProfileId::try_new(id).unwrap()
}

fn look(icon: &str, color: PresetColor) -> ProfileAppearance {
    ProfileAppearance::try_new(icon, &color.rgb().to_string()).unwrap()
}

fn profile(id: i64, name: &str, look: ProfileAppearance) -> Profile {
    Profile::try_new(
        profile_id(id),
        ProfileName::try_new(name.to_owned()).unwrap(),
        [project_id("ALP")],
        ProfileFileFilter::ProfileProjects,
        look,
    )
    .unwrap()
}

fn project() -> Project {
    renamed("Alpha")
}

fn icon(id: &str) -> ProjectIcon {
    ProjectIcon::try_new(id.to_owned()).unwrap()
}

fn catalog(profiles: &[Profile], appearance: ProjectAppearance) -> TerminalCatalog {
    let session: HostSession = local("alpha");
    TerminalCatalog {
        profiles: profiles.to_vec(),
        sessions: vec![TerminalCatalogSession {
            project: project_id("ALP"),
            project_name: ProjectName::try_new("Alpha".to_owned()).unwrap(),
            session,
            appearance,
            live: true,
            in_profile: true,
            host_offer: false,
        }],
        remote_hosts: Vec::new(),
    }
}

/// `Work`, which the window shows, and `Phone`.
struct Fixture {
    editor: CatalogEditor,
    profiles: Vec<Profile>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            editor: CatalogEditor::default(),
            profiles: vec![
                profile(1, "Work", look("code", PresetColor::Pink)),
                profile(2, "Phone", look("rocket", PresetColor::Pink)),
            ],
        }
    }

    fn project() -> Self {
        let mut fixture = Self::new();
        let [request] = fixture.open(CatalogEditorTarget::Project(project_id("ALP")));
        let [] = fixture.reply(
            request.id,
            CatalogEditorOutcome::LoadedProject {
                project: Box::new(project()),
                layouts: Vec::new(),
            },
        );
        fixture
    }

    fn profile() -> Self {
        let mut fixture = Self::new();
        let [request] = fixture.open(CatalogEditorTarget::Profile(profile_id(1)));
        let profile = Box::new(fixture.profiles[0].clone());
        let [] = fixture.reply(
            request.id,
            CatalogEditorOutcome::LoadedProfile {
                profile,
                layouts: Vec::new(),
            },
        );
        fixture
    }

    fn new_project() -> Self {
        let mut fixture = Self::new();
        let [request] = fixture.open(CatalogEditorTarget::NewProject);
        let [] = fixture.reply(
            request.id,
            CatalogEditorOutcome::LoadedNewProject {
                layouts: Vec::new(),
            },
        );
        fixture
    }

    fn open<const COUNT: usize>(
        &mut self,
        target: CatalogEditorTarget,
    ) -> [CatalogEditorRequest; COUNT] {
        requests(self.editor.open(target))
    }

    fn command<const COUNT: usize>(
        &mut self,
        command: CatalogEditorCommand,
    ) -> [CatalogEditorRequest; COUNT] {
        requests(self.effects(command))
    }

    fn effects(&mut self, command: CatalogEditorCommand) -> Vec<CatalogEditorEffect> {
        self.editor.command(
            command,
            &CatalogEditorContext {
                profiles: &self.profiles,
                profile_id: Some(profile_id(1)),
            },
        )
    }

    fn reply<const COUNT: usize>(
        &mut self,
        id: CatalogEditorRequestId,
        outcome: CatalogEditorOutcome,
    ) -> [CatalogEditorRequest; COUNT] {
        requests(self.editor.reply(CatalogEditorReply { id, outcome }))
    }

    fn view(&self) -> CatalogEditorView {
        self.editor
            .view(&CatalogEditorContext {
                profiles: &self.profiles,
                profile_id: Some(profile_id(1)),
            })
            .unwrap()
    }

    fn look(&self) -> LookView {
        self.view().look.unwrap()
    }

    fn edit(&mut self, edit: ProjectEdit) {
        let [] = self.command(CatalogEditorCommand::EditProject(edit));
    }
}

fn requests<const COUNT: usize>(
    effects: Vec<CatalogEditorEffect>,
) -> [CatalogEditorRequest; COUNT] {
    let requests: Vec<_> = effects
        .into_iter()
        .map(|effect| match effect {
            CatalogEditorEffect::Request(request) => Ok(request),
            effect => Err(effect),
        })
        .collect::<Result<_, _>>()
        .unwrap();
    requests.try_into().unwrap()
}

fn saved_project_look(request: &CatalogEditorRequest) -> &ObservedChange<ProjectLook> {
    match &request.kind {
        CatalogEditorRequestKind::SaveProjectLook { look, .. } => Some(look),
        _ => None,
    }
    .unwrap()
}

fn failed() -> CatalogEditorOutcome {
    CatalogEditorOutcome::Failed("no room".to_owned())
}

#[test]
fn look_choices_show_at_once_and_only_the_newest_waits_behind_a_running_save() {
    let mut fixture = Fixture::project();
    assert_eq!(fixture.view().page, CatalogEditorPage::Look);
    let [first] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    assert_eq!(saved_project_look(&first).replacement.icon, icon("rocket"));
    let [] = fixture.command(CatalogEditorCommand::Icon(icon("bug")));
    let [] = fixture.command(CatalogEditorCommand::Color(VIOLET));
    assert_eq!(fixture.look().icon, icon("bug"));
    assert_eq!(fixture.look().color, VIOLET);

    let stored = saved_project_look(&first).replacement.clone();
    let [newest] = fixture.reply(
        first.id,
        CatalogEditorOutcome::ProjectLookSaved(stored.clone()),
    );
    let newest_look = saved_project_look(&newest).clone();
    assert_eq!(newest_look.observed, stored);
    assert_eq!(newest_look.replacement.icon, icon("bug"));
    assert_eq!(newest_look.replacement.color_override, Some(VIOLET));
    assert!(fixture.look().saving);
    let [] = fixture.reply(
        newest.id,
        CatalogEditorOutcome::ProjectLookSaved(newest_look.replacement),
    );
    assert!(!fixture.look().saving);
}

#[test]
fn a_failed_look_save_rolls_back_with_a_notice_and_undo_can_retry() {
    let mut fixture = Fixture::project();
    let original = fixture.look();
    let [save] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    let [] = fixture.reply(save.id, failed());
    assert_eq!(fixture.look(), original);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Failure(
            "The look was not saved: no room".to_owned()
        ))
    );

    let [save] = fixture.command(CatalogEditorCommand::Icon(icon("bug")));
    let stored = saved_project_look(&save).replacement.clone();
    let [] = fixture.reply(save.id, CatalogEditorOutcome::ProjectLookSaved(stored));
    let [undo] = fixture.command(CatalogEditorCommand::UndoLook);
    let [] = fixture.reply(undo.id, failed());
    assert_eq!(fixture.look().icon, icon("bug"));
    let [retried] = fixture.command(CatalogEditorCommand::UndoLook);
    assert_eq!(saved_project_look(&retried).replacement.icon, original.icon);
}

#[test]
fn a_failed_look_gives_way_to_the_newer_choice_and_leaves_undo() {
    let mut fixture = Fixture::project();
    let original = fixture.look().icon;
    let [failing] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    let [] = fixture.command(CatalogEditorCommand::Icon(icon("bug")));
    let [newer] = fixture.reply(failing.id, failed());
    let look = saved_project_look(&newer).clone();
    assert_eq!(look.observed.icon, original);
    assert_eq!(look.replacement.icon, icon("bug"));
    let [] = fixture.reply(
        newer.id,
        CatalogEditorOutcome::ProjectLookSaved(look.replacement),
    );
    let [undo] = fixture.command(CatalogEditorCommand::UndoLook);
    assert_eq!(saved_project_look(&undo).replacement.icon, original);
}

#[test]
fn undo_steps_back_through_a_bounded_number_of_looks() {
    let mut fixture = Fixture::project();
    for step in 0..100_u8 {
        let color = ProjectColor::from_rgb(step, 0, 0);
        let [save] = fixture.command(CatalogEditorCommand::Color(color));
        let look = saved_project_look(&save).replacement.clone();
        let [] = fixture.reply(save.id, CatalogEditorOutcome::ProjectLookSaved(look));
    }
    let mut undone = 0;
    while fixture.look().can_undo {
        let [save] = fixture.command(CatalogEditorCommand::UndoLook);
        let look = saved_project_look(&save).replacement.clone();
        let [] = fixture.reply(save.id, CatalogEditorOutcome::ProjectLookSaved(look));
        undone += 1;
    }
    assert_eq!(undone, 32);
    assert_eq!(fixture.look().color, ProjectColor::from_rgb(67, 0, 0));
}

#[test]
fn closing_saves_the_look_waiting_behind_a_running_save() {
    let mut fixture = Fixture::project();
    let [first] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    let [] = fixture.command(CatalogEditorCommand::Icon(icon("bug")));
    let [waiting] = fixture.command(CatalogEditorCommand::Dismiss);
    assert!(!fixture.editor.is_shown());
    let look = saved_project_look(&waiting);
    assert_eq!(look.observed.icon, icon("rocket"));
    assert_eq!(look.replacement.icon, icon("bug"));
    let [] = fixture.reply(first.id, failed());
}

#[test]
fn a_closing_profile_card_tells_its_last_look_what_was_stored_before() {
    let mut fixture = Fixture::profile();
    let [_] = fixture.command(CatalogEditorCommand::Icon(icon("bug")));
    let [] = fixture.command(CatalogEditorCommand::Color(TEAL));
    let [waiting] = fixture.command(CatalogEditorCommand::Dismiss);
    assert_eq!(
        waiting.kind,
        CatalogEditorRequestKind::SaveProfileLook {
            profile_id: profile_id(1),
            look: ObservedChange {
                observed: look("bug", PresetColor::Pink),
                replacement: look("bug", PresetColor::Teal),
            },
            stored_before: Some(look("code", PresetColor::Pink)),
        }
    );
}

#[test]
fn another_clients_look_shows_unless_a_save_runs_and_keeps_its_tab_title() {
    let mut fixture = Fixture::project();
    let theirs = ProjectAppearance::with_color_override(icon("cloud"), VIOLET)
        .with_terminal_tab_title(ProjectTerminalTabTitle::ProjectName);
    let profiles = fixture.profiles.clone();
    let [save] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    fixture.editor.observe(&catalog(&profiles, theirs.clone()));
    assert_eq!(fixture.look().icon, icon("rocket"));

    let merged = ProjectLook {
        icon: icon("rocket"),
        ..ProjectLook::from(&theirs)
    };
    let [] = fixture.reply(save.id, CatalogEditorOutcome::ProjectLookSaved(merged));
    assert_eq!(fixture.look().color, VIOLET);

    fixture.editor.observe(&catalog(&profiles, theirs));
    assert_eq!(fixture.look().icon, icon("cloud"));
    let [inherit] = fixture.command(CatalogEditorCommand::InheritColor);
    assert_eq!(
        saved_project_look(&inherit).replacement,
        ProjectLook {
            icon: icon("cloud"),
            color_override: None,
            tab_title: ProjectTerminalTabTitle::ProjectName,
        }
    );
    assert_eq!(fixture.look().color, TEAL, "the project's inherited color");
}

#[test]
fn undo_keeps_what_another_client_changed() {
    let theirs = |icon_id: &str| {
        ProjectAppearance::with_inherited_color(icon(icon_id), TEAL)
            .with_terminal_tab_title(ProjectTerminalTabTitle::ProjectName)
    };
    // Between two choices.
    let mut fixture = Fixture::project();
    let original = fixture.look().icon;
    let [save] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    let stored = saved_project_look(&save).replacement.clone();
    let [] = fixture.reply(save.id, CatalogEditorOutcome::ProjectLookSaved(stored));
    let profiles = fixture.profiles.clone();
    fixture
        .editor
        .observe(&catalog(&profiles, theirs("rocket")));
    let [undo] = fixture.command(CatalogEditorCommand::UndoLook);
    let undone = &saved_project_look(&undo).replacement;
    assert_eq!(undone.icon, original);
    assert_eq!(undone.tab_title, ProjectTerminalTabTitle::ProjectName);

    // During a save, whose answer holds it.
    let mut fixture = Fixture::project();
    let [save] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    let merged = ProjectLook::from(&theirs("rocket"));
    let [] = fixture.reply(save.id, CatalogEditorOutcome::ProjectLookSaved(merged));
    let [undo] = fixture.command(CatalogEditorCommand::UndoLook);
    let undone = &saved_project_look(&undo).replacement;
    assert_eq!(undone.tab_title, ProjectTerminalTabTitle::ProjectName);

    // Undoing the only choice another client made too has nothing left to undo.
    let mut fixture = Fixture::project();
    let [save] = fixture.command(CatalogEditorCommand::TabTitle(
        ProjectTerminalTabTitle::ProjectName,
    ));
    let stored = saved_project_look(&save).replacement.clone();
    let [] = fixture.reply(save.id, CatalogEditorOutcome::ProjectLookSaved(stored));
    let original = ProjectAppearance::with_inherited_color(original, TEAL);
    fixture.editor.observe(&catalog(&profiles, original));
    assert!(!fixture.look().can_undo);
}

#[test]
fn a_custom_color_saves_as_the_projects_own() {
    let mut fixture = Fixture::project();
    let [save] = fixture.command(CatalogEditorCommand::Color(VIOLET));
    assert_eq!(
        saved_project_look(&save).replacement.color_override,
        Some(VIOLET)
    );
}

#[test]
fn a_look_another_profile_uses_shows_as_taken_and_is_refused() {
    let mut fixture = Fixture::profile();
    let LookChoices::Profile { taken_icons, .. } = fixture.look().choices else {
        panic!("a profile's choices");
    };
    assert_eq!(
        taken_icons,
        [(look("rocket", PresetColor::Pink).icon(), "Phone".to_owned())]
    );
    let [] = fixture.command(CatalogEditorCommand::Icon(icon("rocket")));
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Hint(
            "Phone already uses this icon in this color.".to_owned()
        ))
    );
    let [] = fixture.command(CatalogEditorCommand::Color(ProjectColor::from_rgb(1, 2, 3)));

    let [save] = fixture.command(CatalogEditorCommand::Color(TEAL));
    let stored = look("code", PresetColor::Teal);
    assert_eq!(
        save.kind,
        CatalogEditorRequestKind::SaveProfileLook {
            profile_id: profile_id(1),
            look: ObservedChange {
                observed: look("code", PresetColor::Pink),
                replacement: stored,
            },
            stored_before: None,
        }
    );
    let [] = fixture.reply(save.id, CatalogEditorOutcome::ProfileLookSaved(stored));
    // Another profile took the first look meanwhile.
    fixture.profiles[1] = profile(2, "Phone", look("code", PresetColor::Pink));
    let [] = fixture.command(CatalogEditorCommand::UndoLook);
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));
    assert_eq!(fixture.look().color, TEAL);
}

#[test]
fn a_conflicting_profile_look_shows_the_other_clients_and_drops_the_choices() {
    let mut fixture = Fixture::profile();
    let [save] = fixture.command(CatalogEditorCommand::Color(TEAL));
    let [] = fixture.command(CatalogEditorCommand::Color(VIOLET));
    let theirs = look("bug", PresetColor::Lime);
    let [] = fixture.reply(save.id, CatalogEditorOutcome::ProfileLookConflicted(theirs));
    assert_eq!(fixture.look().icon, icon("bug"));
    assert!(!fixture.look().can_undo);
    assert!(matches!(fixture.view().notice, Some(Notice::Failure(_))));
}

#[test]
fn replies_to_abandoned_requests_change_nothing() {
    let mut fixture = Fixture::new();
    let [abandoned] = fixture.open(CatalogEditorTarget::Project(project_id("ALP")));
    let [] = fixture.command(CatalogEditorCommand::Dismiss);
    let [load] = fixture.open(CatalogEditorTarget::Profile(profile_id(1)));
    let [] = fixture.reply(
        abandoned.id,
        CatalogEditorOutcome::LoadedProject {
            project: Box::new(project()),
            layouts: Vec::new(),
        },
    );
    assert_eq!(fixture.view().look, None);
    let [] = fixture.reply(load.id, failed());
    assert_eq!(fixture.view().load_failure.as_deref(), Some("no room"));
    let [reload] = fixture.command(CatalogEditorCommand::Reload);
    assert_ne!(reload.id, load.id);
    assert_eq!(fixture.view().load_failure, None);
}

#[test]
fn a_folder_suggests_a_new_projects_fields_until_the_user_edits_each() {
    let mut fixture = Fixture::new_project();
    assert_eq!(fixture.view().page, CatalogEditorPage::Details);
    fixture.edit(ProjectEdit::Directory("/srv/mobile".to_owned()));
    let details = fixture.view().project.unwrap();
    assert_eq!(details.project_id.text, "MBLO");
    assert_eq!(details.display_name.text, "mobile");
    assert_eq!(details.session_name.text, "mobile");
    assert_eq!(details.joins_profile.as_deref(), Some("Work"));

    fixture.edit(ProjectEdit::DisplayName("Phone app".to_owned()));
    fixture.edit(ProjectEdit::ProjectId("app".to_owned()));
    fixture.edit(ProjectEdit::Directory("/srv/garden".to_owned()));
    let details = fixture.view().project.unwrap();
    assert_eq!(details.project_id.text, "app");
    assert_eq!(details.display_name.text, "Phone app");
    assert_eq!(details.session_name.text, "garden");

    let [create] = fixture.command(CatalogEditorCommand::Save);
    let CatalogEditorRequestKind::CreateProject {
        project,
        profile_id: joined,
    } = create.kind
    else {
        panic!("a creation");
    };
    assert_eq!(project.id, project_id("APP"));
    assert_eq!(joined, Some(profile_id(1)));
    assert_eq!(
        fixture.editor.reply(CatalogEditorReply {
            id: create.id,
            outcome: CatalogEditorOutcome::ProjectCreated(project.mux_session_name),
        }),
        [CatalogEditorEffect::ShowPalette(PaletteOpening {
            session: Some(local("garden")),
            ..PaletteOpening::default()
        })]
    );
    assert!(!fixture.editor.is_shown());
}

#[test]
fn a_new_projects_empty_fields_are_refused_only_once_saved() {
    let mut fixture = Fixture::new_project();
    assert_eq!(fixture.view().project.unwrap().directory.error, None);
    let [] = fixture.command(CatalogEditorCommand::Save);
    let details = fixture.view().project.unwrap();
    assert!(details.directory.error.is_some());
    assert!(details.project_id.error.is_some());
    assert!(details.upload_directory.error.is_none());
}

#[test]
fn only_changed_fields_are_sent_and_a_failure_keeps_the_draft() {
    let mut fixture = Fixture::project();
    let [] = fixture.command(CatalogEditorCommand::Save);
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));

    fixture.edit(ProjectEdit::DisplayName("Renamed".to_owned()));
    fixture.edit(ProjectEdit::UploadDirectoryKind(
        ProjectUploadDirectoryKind::Absolute,
    ));
    let [] = fixture.command(CatalogEditorCommand::Save);
    assert_eq!(fixture.view().page, CatalogEditorPage::Details);
    assert!(
        fixture
            .view()
            .project
            .unwrap()
            .upload_directory
            .error
            .is_some()
    );
    fixture.edit(ProjectEdit::UploadDirectoryKind(
        ProjectUploadDirectoryKind::Relative,
    ));
    let [save] = fixture.command(CatalogEditorCommand::Save);
    let CatalogEditorRequestKind::SaveProject { changes, .. } = save.kind else {
        panic!("a save");
    };
    assert!(matches!(changes.display_name, SetField::Set(_)));
    assert!(changes.upload_directory.is_unchanged());
    assert!(changes.directory.is_unchanged());
    let [] = fixture.command(CatalogEditorCommand::PauseProject);
    assert!(
        matches!(fixture.view().notice, Some(Notice::Hint(_))),
        "one request runs at a time"
    );

    let [] = fixture.reply(save.id, failed());
    let view = fixture.view();
    assert_eq!(view.unsaved, ["display name"]);
    assert_eq!(view.project.unwrap().display_name.text, "Renamed");
}

fn renamed(name: &str) -> Project {
    Project::new(
        project_id("ALP"),
        ProjectName::try_new(name.to_owned()).unwrap(),
        ProjectMuxSessionName::try_new("alpha".to_owned()).unwrap(),
        ProjectPath::try_new("/work/alpha".into()).unwrap(),
        Some(TEAL),
        ProjectStatus::Active,
    )
}

#[test]
fn spaces_around_a_name_or_folder_leave_nothing_unsaved() {
    let mut fixture = Fixture::project();
    fixture.edit(ProjectEdit::Directory(" /work/alpha ".to_owned()));
    fixture.edit(ProjectEdit::DisplayName(" Alpha ".to_owned()));
    assert_eq!(fixture.view().unsaved, [] as [&str; 0]);
    fixture.edit(ProjectEdit::DisplayName(" Renamed ".to_owned()));
    let [save] = fixture.command(CatalogEditorCommand::Save);
    let [] = fixture.reply(
        save.id,
        CatalogEditorOutcome::ProjectSaved(Box::new(renamed("Renamed"))),
    );
    assert_eq!(fixture.view().unsaved, [] as [&str; 0]);

    let mut fixture = Fixture::profile();
    let name = |name: &str| CatalogEditorCommand::EditProfile(ProfileEdit::Name(name.to_owned()));
    let [] = fixture.command(name(" Work "));
    assert_eq!(fixture.view().unsaved, [] as [&str; 0]);
    let [] = fixture.command(name(" Job "));
    let [save] = fixture.command(CatalogEditorCommand::Save);
    let [] = fixture.reply(
        save.id,
        CatalogEditorOutcome::ProfileSaved {
            profile: Box::new(profile(1, "Job", look("code", PresetColor::Pink))),
            failure: None,
        },
    );
    assert_eq!(fixture.view().unsaved, [] as [&str; 0]);
}

#[test]
fn typing_a_space_survives_the_server_telling_what_the_card_holds() {
    let mut fixture = Fixture::profile();
    let [] = fixture.command(CatalogEditorCommand::EditProfile(ProfileEdit::Name(
        "Work ".to_owned(),
    )));
    let profiles = fixture.profiles.clone();
    fixture
        .editor
        .observe(&catalog(&profiles, ProjectAppearance::default()));
    assert_eq!(fixture.view().profile.unwrap().name.text, "Work ");
}

#[test]
fn a_refused_extension_stays_typed_and_saving_adds_the_typed_one() {
    let mut fixture = Fixture::project();
    fixture.edit(ProjectEdit::QuickReadMode(ProjectQuickReadMode::Include));
    fixture.edit(ProjectEdit::ExtensionText("m d".to_owned()));
    fixture.edit(ProjectEdit::AddExtension);
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));
    let [] = fixture.command(CatalogEditorCommand::Save);
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));
    assert_eq!(fixture.view().page, CatalogEditorPage::Details);
    let extensions = fixture.view().project.unwrap().extensions.unwrap();
    assert_eq!(extensions.text, "m d");
    assert_eq!(fixture.view().unsaved, ["quick read", "extensions"]);

    fixture.edit(ProjectEdit::ExtensionText(".xyz".to_owned()));
    let [save] = fixture.command(CatalogEditorCommand::Save);
    let CatalogEditorRequestKind::SaveProject { changes, .. } = save.kind else {
        panic!("a save");
    };
    assert!(matches!(changes.viewable_extensions, SetField::Set(_)));
    let extensions = fixture.view().project.unwrap().extensions.unwrap();
    assert_eq!(extensions.text, "");
    assert!(extensions.names.contains(&"xyz".to_owned()));
}

fn refreshes(fixture: &mut Fixture) -> Vec<CatalogEditorRequest> {
    let effects = fixture.editor.catalog_read();
    effects
        .into_iter()
        .map(|effect| match effect {
            CatalogEditorEffect::Request(request) => request,
            effect => panic!("a request, not {effect:?}"),
        })
        .collect()
}

#[test]
fn a_changed_project_is_read_again_and_keeps_the_edited_fields() {
    let mut fixture = Fixture::project();
    fixture.edit(ProjectEdit::SessionName("mine".to_owned()));
    let [refresh] = refreshes(&mut fixture).try_into().unwrap();
    assert_eq!(
        refresh.kind,
        CatalogEditorRequestKind::RefreshProject(project_id("ALP"))
    );
    assert_eq!(refreshes(&mut fixture), [], "one reading runs at a time");
    let [again] = fixture.reply(
        refresh.id,
        CatalogEditorOutcome::ProjectRefreshed(Box::new(renamed("Theirs"))),
    );
    let details = fixture.view().project.unwrap();
    assert_eq!(details.display_name.text, "Theirs");
    assert_eq!(details.session_name.text, "mine");
    assert_eq!(fixture.view().unsaved, ["session name"]);
    let [] = fixture.reply(again.id, failed());
    assert_eq!(fixture.view().notice, None);

    let [refresh] = refreshes(&mut fixture).try_into().unwrap();
    let [] = fixture.reply(refresh.id, CatalogEditorOutcome::ProjectGone);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Failure("This project no longer exists.".to_owned()))
    );
    assert_eq!(refreshes(&mut Fixture::profile()), []);
}

#[test]
fn a_folder_change_is_sent_again_with_its_warnings_only_once_confirmed() {
    let mut fixture = Fixture::project();
    fixture.edit(ProjectEdit::Directory("/work/moved".to_owned()));
    let [save] = fixture.command(CatalogEditorCommand::Save);
    let CatalogEditorRequestKind::SaveProject {
        changes,
        acknowledged,
        ..
    } = &save.kind
    else {
        panic!("a save");
    };
    assert!(acknowledged.is_empty());
    let warnings = ProjectUpdateWarnings::derive(changes);
    let refused = || CatalogEditorOutcome::WarningsUnacknowledged(warnings.clone());
    let [] = fixture.reply(save.id, refused());
    assert_eq!(
        fixture.view().confirmation.unwrap().messages,
        [
            "Running sessions stay in /work/alpha. New terminals of this project start in /work/moved."
        ]
    );
    let [] = fixture.command(CatalogEditorCommand::CancelConfirmation);
    assert_eq!(fixture.view().confirmation, None);
    assert_eq!(fixture.view().unsaved, ["folder"]);

    let [save] = fixture.command(CatalogEditorCommand::Save);
    let [] = fixture.reply(save.id, refused());
    let [confirmed] = fixture.command(CatalogEditorCommand::Confirm);
    let CatalogEditorRequestKind::SaveProject { acknowledged, .. } = &confirmed.kind else {
        panic!("a save");
    };
    assert_eq!(*acknowledged, warnings);
}

#[test]
fn closing_or_leaving_unsaved_details_asks_to_discard_them_first() {
    let mut fixture = Fixture::profile();
    let [] = fixture.command(CatalogEditorCommand::EditProfile(ProfileEdit::Name(
        "Job".to_owned(),
    )));
    let [] = fixture.command(CatalogEditorCommand::Dismiss);
    assert_eq!(
        fixture.view().confirmation.unwrap().title,
        "Discard unsaved changes?"
    );
    let [] = fixture.command(CatalogEditorCommand::Dismiss);
    assert_eq!(fixture.view().confirmation, None);
    assert_eq!(fixture.view().profile.unwrap().name.text, "Job");

    let [] = fixture.open(CatalogEditorTarget::NewProfile);
    assert_eq!(
        fixture.view().target,
        CatalogEditorTarget::Profile(profile_id(1))
    );
    let [] = fixture.command(CatalogEditorCommand::Confirm);
    assert_eq!(fixture.view().target, CatalogEditorTarget::NewProfile);
    let [] = fixture.command(CatalogEditorCommand::Dismiss);
    assert!(!fixture.editor.is_shown());
}

#[test]
fn a_profile_saves_its_changed_details_against_what_the_card_read() {
    let mut fixture = Fixture::profile();
    let name = |name: &str| CatalogEditorCommand::EditProfile(ProfileEdit::Name(name.to_owned()));
    let [] = fixture.command(name("Phone"));
    assert_eq!(
        fixture.view().profile.unwrap().name.error.as_deref(),
        Some("Another profile is named Phone.")
    );
    let [] = fixture.command(CatalogEditorCommand::Save);
    let [] = fixture.command(name("Job"));
    // Another client changes the filter, which the unedited field follows.
    let theirs = Profile::try_new(
        profile_id(1),
        ProfileName::try_new("Work".to_owned()).unwrap(),
        [project_id("ALP")],
        ProfileFileFilter::AllFiles,
        look("code", PresetColor::Pink),
    )
    .unwrap();
    fixture
        .editor
        .observe(&catalog(&[theirs], ProjectAppearance::default()));
    let [save] = fixture.command(CatalogEditorCommand::Save);
    assert_eq!(
        save.kind,
        CatalogEditorRequestKind::SaveProfile(ProfileDetailChanges {
            profile_id: profile_id(1),
            name: Some(ObservedChange {
                observed: ProfileName::try_new("Work".to_owned()).unwrap(),
                replacement: ProfileName::try_new("Job".to_owned()).unwrap(),
            }),
            file_filter: None,
            terminal_layout: None,
        })
    );
}

#[test]
fn deleting_the_last_profile_says_what_replaces_it_and_closes_the_card_once_done() {
    let mut fixture = Fixture::profile();
    let [] = fixture.command(CatalogEditorCommand::Delete);
    let messages = fixture.view().confirmation.unwrap().messages;
    assert!(
        messages.contains(&"Its project, with the project's sessions and tabs, stays.".to_owned())
    );
    assert!(messages.contains(&"This window moves to another profile.".to_owned()));
    fixture.profiles.truncate(1);
    assert!(fixture.view().confirmation.unwrap().messages[1].starts_with("It is the last profile"));
    let [delete] = fixture.command(CatalogEditorCommand::Confirm);
    assert_eq!(
        delete.kind,
        CatalogEditorRequestKind::DeleteProfile(profile_id(1))
    );
    let [] = fixture.reply(delete.id, CatalogEditorOutcome::Deleted);
    assert!(!fixture.editor.is_shown());
}

#[test]
fn the_card_hands_profile_use_and_members_to_the_window() {
    let mut fixture = Fixture::profile();
    assert_eq!(
        fixture.effects(CatalogEditorCommand::UseProfile),
        [CatalogEditorEffect::SelectProfile(profile_id(1))]
    );
    assert_eq!(
        fixture.effects(CatalogEditorCommand::EditMembers),
        [CatalogEditorEffect::ShowPalette(PaletteOpening {
            page: PalettePage::Projects(profile_id(1)),
            ..PaletteOpening::default()
        })]
    );
    assert!(!fixture.editor.is_shown());
}
