use mimux_models::{
    MachineName, ProjectId, SessionName,
    connections::PairedDeviceId,
    workspace::{
        PairedDeviceValue, ProfileProjectsValue, ProfileValue, ProjectTabValue, ProjectTabsValue,
        ProjectValue, WorkspaceRecordValue,
    },
};
use mimux_replica_application::plan_replica_join::{self, PlanReplicaJoin};
use mimux_replica_models::{ReplicaHlc, ReplicaSyncRevision};

use super::*;

fn kinds() -> CoreRecordKinds<()> {
    CoreRecordKinds::new(()).unwrap()
}

fn shared(byte: u8) -> SharedId {
    SharedId::from_random_bytes([byte; 16])
}

fn project_id(name: &str) -> ProjectId {
    ProjectId::try_new(name.to_owned()).unwrap()
}

fn envelope(id: WorkspaceRecordId, value: WorkspaceRecordValue) -> RecordEnvelope {
    let record = WorkspaceRecord::try_new(
        id,
        ReplicaVersion {
            hlc: ReplicaHlc::new(1),
            machine: MachineName::try_new("tower".to_owned()).unwrap(),
        },
        ReplicaSyncRevision::new(1),
        Some(value),
    )
    .unwrap();
    encode_workspace_record(&record).unwrap()
}

fn tabs(project: &str, tabs: &[(&str, &str)]) -> RecordEnvelope {
    envelope(
        WorkspaceRecordId::ProjectTabs(project_id(project)),
        WorkspaceRecordValue::ProjectTabs(ProjectTabsValue {
            tabs: tabs
                .iter()
                .map(|(machine, session)| ProjectTabValue {
                    machine: MachineName::try_new((*machine).to_owned()).unwrap(),
                    session: SessionName::try_new((*session).to_owned()).unwrap(),
                })
                .collect(),
        }),
    )
}

/// A box with a profile named `work` showing `projects` and a paired phone.
fn workspace(profile: u8, projects: &[&str], device: u8) -> Vec<RecordEnvelope> {
    vec![
        envelope(
            WorkspaceRecordId::Profile(shared(profile)),
            WorkspaceRecordValue::Profile(ProfileValue {
                name: "work".to_owned(),
                file_filter: "profile_projects".to_owned(),
                appearance_icon: "folder-git-2".to_owned(),
                appearance_color: "#102030".to_owned(),
                terminal_layout: None,
            }),
        ),
        envelope(
            WorkspaceRecordId::ProfileProjects(shared(profile)),
            WorkspaceRecordValue::ProfileProjects(ProfileProjectsValue {
                shown: projects.iter().map(|name| project_id(name)).collect(),
                paused: Vec::new(),
            }),
        ),
        envelope(
            WorkspaceRecordId::PairedDevice(
                PairedDeviceId::parse(format!("{device:02x}").repeat(16)).unwrap(),
            ),
            WorkspaceRecordValue::PairedDevice(PairedDeviceValue {
                credential_hash: [device; 32],
                label: format!("Phone {device}"),
                origin: "https://box.example".to_owned(),
                created_at: 1,
            }),
        ),
    ]
}

fn gamma() -> RecordEnvelope {
    envelope(
        WorkspaceRecordId::Project(project_id("GAM")),
        WorkspaceRecordValue::Project(Box::new(ProjectValue {
            display_name: "Gamma".to_owned(),
            directory: "/srv".to_owned(),
            mux_session_name: "gamma".to_owned(),
            color: None,
            appearance_icon: "folder-git-2".to_owned(),
            appearance_color_override: None,
            created_at: "2026-11-13T00:00:00.000Z".to_owned(),
            paused_at: None,
            viewable_extensions: "[]".to_owned(),
            file_ignore_mode: "gitignore".to_owned(),
            upload_directory_kind: "relative".to_owned(),
            upload_directory: ".mimux/uploaded".to_owned(),
            push_notifications_enabled: None,
            terminal_tab_title: "icon_session_name".to_owned(),
            quick_read_mode: "all".to_owned(),
            terminal_layout: None,
            git_remote: None,
            affiliation: "personal".to_owned(),
            groups: Vec::new(),
            include_in_full_export: true,
            build_delivery: "on".to_owned(),
            paused_by: None,
            unmanaged_at: None,
        })),
    )
}

fn kind(kind: WorkspaceRecordKind) -> mimux_replica_models::RecordKindName {
    kind.name().unwrap()
}

#[test]
fn core_registers_its_kinds_under_its_module_in_apply_order() {
    let kinds = kinds();
    let names: Vec<&str> = kinds
        .kinds()
        .iter()
        .map(|spec| spec.name.as_str())
        .collect();
    assert_eq!(names.len(), WorkspaceRecordKind::ALL.len());
    assert!(names.iter().all(|name| name.starts_with("core.")));
    assert_eq!(names.first(), Some(&"core.terminal_action"));
    assert_eq!(names.last(), Some(&"core.paired_device_passcode"));
    let union: Vec<_> = kinds
        .kinds()
        .iter()
        .filter(|spec| spec.merge == RecordKindMerge::Union)
        .map(|spec| spec.name.as_str())
        .collect();
    assert_eq!(union, ["core.paired_device", "core.paired_device_passcode"]);
}

#[test]
fn a_join_replaces_the_copys_workspace_but_its_devices_and_says_what_it_loses() {
    let mut source = workspace(1, &["ALP"], 1);
    source.push(tabs("ALP", &[("tower", "alpha")]));
    let mut copy = workspace(2, &["ALP", "GAM"], 2);
    copy.extend([
        gamma(),
        tabs("ALP", &[("tower", "alpha"), ("gus", "alpha-1")]),
        tabs("GAM", &[("gus", "gamma")]),
    ]);

    let plan = plan_replica_join::execute(
        PlanReplicaJoin {
            source: &source,
            copy: &copy,
        },
        &kinds(),
    )
    .unwrap();

    let report = |of| plan.report.get(&kind(of)).cloned().unwrap_or_default();
    assert_eq!(
        report(WorkspaceRecordKind::Project).deleted,
        ["project GAM (Gamma)"]
    );
    assert_eq!(
        report(WorkspaceRecordKind::ProjectTabs).deleted,
        ["tabs of GAM, losing gus:gamma"]
    );
    assert_eq!(
        report(WorkspaceRecordKind::ProjectTabs).replaced,
        ["tabs of ALP, losing gus:alpha-1"]
    );
    assert_eq!(
        report(WorkspaceRecordKind::ProfileProjects).replaced,
        ["projects of profile work, losing GAM"]
    );
    assert_eq!(
        report(WorkspaceRecordKind::PairedDevice).kept,
        ["device Phone 2"]
    );
    assert!(
        !plan
            .report
            .contains_key(&kind(WorkspaceRecordKind::Profile))
    );
    assert_eq!(
        plan.deletions,
        [
            WorkspaceRecordId::Project(project_id("GAM"))
                .record_name()
                .unwrap(),
            WorkspaceRecordId::ProjectTabs(project_id("GAM"))
                .record_name()
                .unwrap(),
        ]
    );
    assert_eq!(plan.union_records, [copy[2].clone()]);
    let renamed: Vec<(&str, &str, &str)> = plan
        .renames
        .iter()
        .map(|rename| {
            (
                rename.kind.as_str(),
                rename.held.as_str(),
                rename.taken.as_str(),
            )
        })
        .collect();
    let (held, taken) = (shared(2).to_string(), shared(1).to_string());
    assert_eq!(
        renamed,
        [
            ("core.profile", held.as_str(), taken.as_str()),
            ("core.profile_projects", held.as_str(), taken.as_str()),
        ]
    );
}
