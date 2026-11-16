//! The Profiles page and a profile's project editor.

use super::*;

#[test]
fn profiles_switch_and_open_their_project_editor() {
    let mut fixture = Fixture::new();
    fixture.command(PaletteCommand::NextPage);
    assert_eq!(
        fixture.rows(),
        ["Profiles: Work -> In use", "Profiles: Phone -> Use profile"]
    );
    fixture.command(PaletteCommand::Down);
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::SelectProfile(ProfileId::try_new(2).unwrap()))
    );
    assert_eq!(fixture.view().page, PalettePage::Sessions);

    fixture.command(PaletteCommand::NextPage);
    let load = fixture.request(PaletteCommand::EditProjects);
    assert_eq!(
        load.kind,
        PaletteRequestKind::LoadProfileProjects(ProfileId::try_new(1).unwrap())
    );
    assert_eq!(fixture.view().empty.as_deref(), Some("Loading projects…"));
}

#[test]
fn the_profiles_page_opens_on_the_profile_in_use() {
    let mut fixture = Fixture::new();
    fixture.profile_id = ProfileId::try_new(2).unwrap();
    fixture.command(PaletteCommand::NextPage);
    assert_eq!(fixture.selected().as_deref(), Some("Phone"));
}

#[test]
fn the_project_editor_toggles_reorders_and_saves_against_the_members_it_read() {
    let mut fixture = Fixture::new();
    let load = request(fixture.open(
        PalettePage::Projects(ProfileId::try_new(1).unwrap()),
        SessionsScope::Every,
    ));
    let loaded = || ProfileProjects {
        profile: profile(1, "Work", &["ALP", "BET"]),
        projects: projects(),
    };
    fixture.palette.reply(PaletteReply {
        id: load.id,
        outcome: PaletteOutcome::ProfileProjects(loaded()),
    });
    assert_eq!(
        fixture.rows(),
        [
            "In this profile: alpha project -> Remove",
            "In this profile: beta project -> Remove",
            "Other active projects: gamma project -> Add",
        ]
    );
    fixture.search("gam");
    fixture.command(PaletteCommand::Activate);
    fixture.command(PaletteCommand::Dismiss);
    fixture.command(PaletteCommand::MoveProject { toward_start: true });
    fixture.command(PaletteCommand::MoveProject { toward_start: true });
    assert_eq!(fixture.selected().as_deref(), Some("gamma project"));
    assert_eq!(fixture.view().scope, "Projects in Work, unsaved");

    let save = fixture.request(PaletteCommand::SaveProjects);
    let update = ProfileProjectsUpdate {
        profile_id: ProfileId::try_new(1).unwrap(),
        project_ids: vec![project_id("GAM"), project_id("ALP"), project_id("BET")],
        observed: vec![project_id("ALP"), project_id("BET")],
    };
    assert_eq!(
        save.kind,
        PaletteRequestKind::SaveProfileProjects(update.clone())
    );

    let reload = request(fixture.palette.reply(PaletteReply {
        id: save.id,
        outcome: PaletteOutcome::Failed("profile projects changed".to_owned()),
    }));
    fixture.palette.reply(PaletteReply {
        id: reload.id,
        outcome: PaletteOutcome::ProfileProjects(ProfileProjects {
            profile: profile(1, "Work", &["BET"]),
            projects: projects(),
        }),
    });
    let retry = fixture.request(PaletteCommand::SaveProjects);
    assert_eq!(
        retry.kind,
        PaletteRequestKind::SaveProfileProjects(ProfileProjectsUpdate {
            observed: vec![project_id("BET")],
            ..update
        })
    );
    fixture.palette.reply(PaletteReply {
        id: retry.id,
        outcome: PaletteOutcome::Done,
    });
    assert_eq!(fixture.view().page, PalettePage::Profiles);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Success("Saved Work's projects.".to_owned()))
    );
}
