//! The first replication: the joining box's workspace replaces the other box's whole, except
//! paired devices, which both boxes keep. The joining box is the source and the other box the
//! copy. Records that name the same thing on both boxes match, by shared ID or by what names them,
//! so the copy updates its rows for them in place and keeps their row IDs.

use std::collections::{HashMap, HashSet};

use super::{
    CmdPaletteMenuEntryValue, ProjectTabsValue, SharedId, TerminalActionPayloadValue,
    TerminalActionReference, TerminalControlReference, TerminalLayoutValue, WorkspaceRecord,
    WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordValue,
};

/// How the copy's records match the source's, which a join plans from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceJoinMatch {
    /// The copy's records that take the source's shared IDs.
    pub identities: WorkspaceIdentities,
    /// The copy's records whose values differ from the source's once matched.
    pub replaced: Vec<WorkspaceRecordId>,
    /// What names each of the copy's records to the user.
    pub labels: Vec<(WorkspaceRecordId, String)>,
    /// The entries each of the copy's lists holds that the source's lacks.
    pub losses: Vec<(WorkspaceRecordId, Vec<String>)>,
    /// The copy's records that list entries, such as a project's tabs, which say nothing when
    /// deleted empty.
    pub lists: Vec<WorkspaceRecordId>,
}

/// The copy's shared IDs that name a record the source holds under another, by kind.
pub type WorkspaceIdentities = HashMap<(WorkspaceRecordKind, SharedId), SharedId>;

/// Names a record of one kind by what identifies it to the user on each box.
type RecordName = fn(&WorkspaceRecordValue) -> Option<String>;

fn layout_name(value: &WorkspaceRecordValue) -> Option<String> {
    match value {
        WorkspaceRecordValue::TerminalLayout(layout) => Some(layout.title.to_lowercase()),
        _ => None,
    }
}

fn keybar_name(value: &WorkspaceRecordValue) -> Option<String> {
    match value {
        WorkspaceRecordValue::TerminalKeybar(keybar) => Some(keybar.title.clone()),
        _ => None,
    }
}

fn menu_name(value: &WorkspaceRecordValue) -> Option<String> {
    match value {
        WorkspaceRecordValue::CmdPaletteMenu(menu) => {
            menu.menus.first().map(|root| root.display_name.clone())
        }
        _ => None,
    }
}

fn controls_name(value: &WorkspaceRecordValue) -> Option<String> {
    match value {
        WorkspaceRecordValue::TerminalControls(controls) => Some(controls.title.to_lowercase()),
        _ => None,
    }
}

/// A custom action's label, or its payload when it has none.
fn action_name(value: &WorkspaceRecordValue) -> Option<String> {
    let WorkspaceRecordValue::TerminalAction(action) = value else {
        return None;
    };
    Some(match (&action.display_name, &action.payload) {
        (Some(label), _) => format!("label:{label}"),
        (None, TerminalActionPayloadValue::Text { text, submit }) => {
            format!("text:{submit}:{text}")
        }
        (None, TerminalActionPayloadValue::KeyCombination { key, modifier }) => {
            format!("key:{}:{key}", modifier.as_deref().unwrap_or_default())
        }
    })
}

fn profile_name(value: &WorkspaceRecordValue) -> Option<String> {
    match value {
        WorkspaceRecordValue::Profile(profile) => Some(profile.name.clone()),
        _ => None,
    }
}

/// A live record as matching reads it: its identity and value.
pub type WorkspaceLiveRecord<'record> = (&'record WorkspaceRecordId, &'record WorkspaceRecordValue);

/// Pairs each of the copy's records with one of the source's at most.
#[derive(Default)]
struct Pairing {
    identities: WorkspaceIdentities,
    taken: HashSet<(WorkspaceRecordKind, SharedId)>,
}

impl Pairing {
    fn pair(&mut self, kind: WorkspaceRecordKind, copy: &SharedId, source: &SharedId) {
        let copy_key = (kind, copy.clone());
        if self.identities.contains_key(&copy_key) || !self.taken.insert((kind, source.clone())) {
            return;
        }
        self.identities.insert(copy_key, source.clone());
    }

    /// Pairs every record both hold under one shared ID, before anything pairs by name, so that a
    /// record the copy holds under the source's ID names that record and no other.
    fn pair_shared(
        &mut self,
        source: &[WorkspaceLiveRecord<'_>],
        copy: &[WorkspaceLiveRecord<'_>],
    ) {
        let sources: HashSet<(WorkspaceRecordKind, &SharedId)> = source
            .iter()
            .filter_map(|(id, _)| Some((id.kind(), shared_id_of(id)?)))
            .collect();
        for (id, _) in copy {
            if let Some(shared_id) = shared_id_of(id)
                && sources.contains(&(id.kind(), shared_id))
            {
                self.pair(id.kind(), shared_id, shared_id);
            }
        }
    }

    /// Pairs the records of `kind` by a name exactly one unpaired record of the source shares.
    fn pair_named(
        &mut self,
        source: &[WorkspaceLiveRecord<'_>],
        copy: &[WorkspaceLiveRecord<'_>],
        kind: WorkspaceRecordKind,
        name: RecordName,
    ) {
        let sources = live(source, kind);
        for (copy_id, copy_value) in live(copy, kind) {
            let Some(copy_name) = name(copy_value) else {
                continue;
            };
            let named: Vec<_> = sources
                .iter()
                .filter(|(source_id, _)| !self.taken.contains(&(kind, (*source_id).clone())))
                .filter(|(_, value)| name(value).as_ref() == Some(&copy_name))
                .collect();
            if let [(source_id, _)] = named.as_slice() {
                self.pair(kind, copy_id, source_id);
            }
        }
    }

    /// Pairs the keybar, menu, and controls of each paired layout, in the copy's order, so the
    /// same records pair the same way wherever they are matched.
    fn pair_layout_parts(
        &mut self,
        source: &[WorkspaceLiveRecord<'_>],
        copy: &[WorkspaceLiveRecord<'_>],
    ) {
        let source_layouts: HashMap<&SharedId, &TerminalLayoutValue> =
            layouts(source).into_iter().collect();
        let paired: Vec<_> = layouts(copy)
            .into_iter()
            .filter_map(|(copy_id, copy_layout)| {
                let source_id = self
                    .identities
                    .get(&(WorkspaceRecordKind::TerminalLayout, copy_id.clone()))?;
                Some((copy_layout, *source_layouts.get(source_id)?))
            })
            .collect();
        for (copy_layout, source_layout) in paired {
            self.pair(
                WorkspaceRecordKind::TerminalKeybar,
                &copy_layout.keybar,
                &source_layout.keybar,
            );
            self.pair(
                WorkspaceRecordKind::CmdPaletteMenu,
                &copy_layout.cmd_palette_menu,
                &source_layout.cmd_palette_menu,
            );
            self.pair(
                WorkspaceRecordKind::TerminalControls,
                &copy_layout.controls,
                &source_layout.controls,
            );
        }
    }
}

fn layouts<'record>(
    records: &[WorkspaceLiveRecord<'record>],
) -> Vec<(&'record SharedId, &'record TerminalLayoutValue)> {
    records
        .iter()
        .filter_map(|(id, value)| match (id, value) {
            (
                WorkspaceRecordId::TerminalLayout(id),
                WorkspaceRecordValue::TerminalLayout(layout),
            ) => Some((id, layout)),
            _ => None,
        })
        .collect()
}

/// Matches the copy's records to the source's: by shared ID, else by what names them on each box
/// — a layout's title, the keybar, menu, and controls a matched layout uses, then each one's
/// title, a custom action's label or else its payload, and a profile's name. Each record matches
/// at most one, the same one for the same records, so the copy updates the rows it holds for
/// them in place and keeps their row IDs.
#[must_use]
pub fn match_identities(
    source: &[WorkspaceRecord],
    copy: &[WorkspaceRecord],
) -> WorkspaceIdentities {
    match_live_identities(&live_records(source), &live_records(copy))
}

/// [`match_identities`] over live records alone, such as a database's tables hold.
#[must_use]
pub fn match_live_identities(
    source: &[WorkspaceLiveRecord<'_>],
    copy: &[WorkspaceLiveRecord<'_>],
) -> WorkspaceIdentities {
    let mut pairing = Pairing::default();
    pairing.pair_shared(source, copy);
    pairing.pair_named(
        source,
        copy,
        WorkspaceRecordKind::TerminalLayout,
        layout_name,
    );
    pairing.pair_layout_parts(source, copy);
    let names: [(WorkspaceRecordKind, RecordName); 5] = [
        (WorkspaceRecordKind::TerminalKeybar, keybar_name),
        (WorkspaceRecordKind::CmdPaletteMenu, menu_name),
        (WorkspaceRecordKind::TerminalControls, controls_name),
        (WorkspaceRecordKind::TerminalAction, action_name),
        (WorkspaceRecordKind::Profile, profile_name),
    ];
    for (kind, name) in names {
        pairing.pair_named(source, copy, kind, name);
    }
    let mut identities = pairing.identities;
    identities.retain(|(_, copy_id), source_id| copy_id != source_id);
    identities
}

fn live_records(records: &[WorkspaceRecord]) -> Vec<WorkspaceLiveRecord<'_>> {
    records
        .iter()
        .filter_map(|record| Some((record.id(), record.value()?)))
        .collect()
}

/// The live records of `kind`, by shared ID.
fn live<'record>(
    records: &[WorkspaceLiveRecord<'record>],
    kind: WorkspaceRecordKind,
) -> Vec<(&'record SharedId, &'record WorkspaceRecordValue)> {
    records
        .iter()
        .filter(|(id, _)| id.kind() == kind)
        .filter_map(|(id, value)| Some((shared_id_of(id)?, *value)))
        .collect()
}

fn shared_id_of(id: &WorkspaceRecordId) -> Option<&SharedId> {
    match id {
        WorkspaceRecordId::TerminalAction(id)
        | WorkspaceRecordId::TerminalKeybar(id)
        | WorkspaceRecordId::CmdPaletteMenu(id)
        | WorkspaceRecordId::TerminalControls(id)
        | WorkspaceRecordId::TerminalLayout(id)
        | WorkspaceRecordId::Profile(id)
        | WorkspaceRecordId::ProfileProjects(id) => Some(id),
        _ => None,
    }
}

/// `id` under the source's identity.
#[must_use]
pub fn translate_id(id: &WorkspaceRecordId, identities: &WorkspaceIdentities) -> WorkspaceRecordId {
    let shared = |kind, id: &SharedId| {
        identities
            .get(&(kind, id.clone()))
            .cloned()
            .unwrap_or_else(|| id.clone())
    };
    match id {
        WorkspaceRecordId::TerminalAction(id) => {
            WorkspaceRecordId::TerminalAction(shared(WorkspaceRecordKind::TerminalAction, id))
        }
        WorkspaceRecordId::TerminalKeybar(id) => {
            WorkspaceRecordId::TerminalKeybar(shared(WorkspaceRecordKind::TerminalKeybar, id))
        }
        WorkspaceRecordId::CmdPaletteMenu(id) => {
            WorkspaceRecordId::CmdPaletteMenu(shared(WorkspaceRecordKind::CmdPaletteMenu, id))
        }
        WorkspaceRecordId::TerminalControls(id) => {
            WorkspaceRecordId::TerminalControls(shared(WorkspaceRecordKind::TerminalControls, id))
        }
        WorkspaceRecordId::TerminalLayout(id) => {
            WorkspaceRecordId::TerminalLayout(shared(WorkspaceRecordKind::TerminalLayout, id))
        }
        WorkspaceRecordId::Profile(id) => {
            WorkspaceRecordId::Profile(shared(WorkspaceRecordKind::Profile, id))
        }
        WorkspaceRecordId::ProfileProjects(id) => {
            WorkspaceRecordId::ProfileProjects(shared(WorkspaceRecordKind::Profile, id))
        }
        other => other.clone(),
    }
}

/// `value` with its references under the source's identities.
#[must_use]
pub fn translate_value(
    value: &WorkspaceRecordValue,
    identities: &WorkspaceIdentities,
) -> WorkspaceRecordValue {
    let shared = |kind, id: &SharedId| {
        identities
            .get(&(kind, id.clone()))
            .cloned()
            .unwrap_or_else(|| id.clone())
    };
    let layout = |id: &SharedId| shared(WorkspaceRecordKind::TerminalLayout, id);
    let action = |reference: &TerminalActionReference| match reference {
        TerminalActionReference::Custom(id) => {
            TerminalActionReference::Custom(shared(WorkspaceRecordKind::TerminalAction, id))
        }
        built_in @ TerminalActionReference::BuiltIn(_) => built_in.clone(),
    };
    let mut value = value.clone();
    match &mut value {
        WorkspaceRecordValue::TerminalKeybar(keybar) => {
            keybar.actions = keybar.actions.iter().map(action).collect();
        }
        WorkspaceRecordValue::CmdPaletteMenu(menu) => {
            for entry in menu.menus.iter_mut().flat_map(|node| &mut node.entries) {
                if let CmdPaletteMenuEntryValue::Action(reference) = entry {
                    *reference = action(reference);
                }
            }
        }
        WorkspaceRecordValue::TerminalControls(controls) => {
            for placement in controls
                .variants
                .iter_mut()
                .flat_map(|variant| &mut variant.placements)
            {
                if let TerminalControlReference::Action(reference) = &mut placement.control {
                    *reference = action(reference);
                }
            }
        }
        WorkspaceRecordValue::TerminalLayout(value) => {
            value.cmd_palette_menu =
                shared(WorkspaceRecordKind::CmdPaletteMenu, &value.cmd_palette_menu);
            value.keybar = shared(WorkspaceRecordKind::TerminalKeybar, &value.keybar);
            value.controls = shared(WorkspaceRecordKind::TerminalControls, &value.controls);
        }
        WorkspaceRecordValue::SystemSettings(settings) => {
            settings.default_terminal_layout = layout(&settings.default_terminal_layout);
        }
        WorkspaceRecordValue::TerminalToolLayout(tool) => {
            tool.terminal_layout = tool.terminal_layout.as_ref().map(layout);
        }
        WorkspaceRecordValue::Project(project) => {
            project.terminal_layout = project.terminal_layout.as_ref().map(layout);
        }
        WorkspaceRecordValue::Profile(profile) => {
            profile.terminal_layout = profile.terminal_layout.as_ref().map(layout);
        }
        WorkspaceRecordValue::ProfileOrder(order) => {
            order.profiles = order
                .profiles
                .iter()
                .map(|id| shared(WorkspaceRecordKind::Profile, id))
                .collect();
        }
        _ => {}
    }
    value
}

/// Matches the copy's records to the source's, as a join plans it: which of the copy's records
/// take the source's identities, which hold values that differ from the source's once matched,
/// what names each of the copy's records to the user, and the entries of a project's tabs or a
/// profile's projects the copy holds that the source's matching record lacks.
#[must_use]
pub fn match_workspace(source: &[WorkspaceRecord], copy: &[WorkspaceRecord]) -> WorkspaceJoinMatch {
    let identities = match_identities(source, copy);
    let held: HashMap<&WorkspaceRecordId, &WorkspaceRecordValue> = source
        .iter()
        .filter_map(|record| Some((record.id(), record.value()?)))
        .collect();
    let profile_names: HashMap<&SharedId, &str> = copy
        .iter()
        .filter_map(|record| match (record.id(), record.value()?) {
            (WorkspaceRecordId::Profile(id), WorkspaceRecordValue::Profile(profile)) => {
                Some((id, profile.name.as_str()))
            }
            _ => None,
        })
        .collect();
    let mut matched = WorkspaceJoinMatch::default();
    for record in copy {
        let Some(value) = record.value() else {
            continue;
        };
        let id = record.id();
        matched
            .labels
            .push((id.clone(), record_label(id, value, &profile_names)));
        if is_list(id.kind()) {
            matched.lists.push(id.clone());
        }
        let source_value = held.get(&translate_id(id, &identities)).copied();
        if let Some(source_value) = source_value
            && translate_value(value, &identities) != *source_value
        {
            matched.replaced.push(id.clone());
        }
        let lost = lost_entries(value, source_value);
        if !lost.is_empty() {
            matched.losses.push((id.clone(), lost));
        }
    }
    matched.identities = identities;
    matched
}

const fn is_list(kind: WorkspaceRecordKind) -> bool {
    matches!(
        kind,
        WorkspaceRecordKind::ProjectTabs | WorkspaceRecordKind::ProfileProjects
    )
}

/// The entries of a project's tabs or a profile's projects the copy holds and the source lacks.
fn lost_entries(copy: &WorkspaceRecordValue, source: Option<&WorkspaceRecordValue>) -> Vec<String> {
    match (copy, source) {
        (WorkspaceRecordValue::ProjectTabs(copy), source) => {
            let kept = match source {
                Some(WorkspaceRecordValue::ProjectTabs(ProjectTabsValue { tabs })) => {
                    tabs.as_slice()
                }
                _ => &[],
            };
            copy.tabs
                .iter()
                .filter(|tab| !kept.contains(tab))
                .map(|tab| format!("{}:{}", tab.machine, tab.session))
                .collect()
        }
        (WorkspaceRecordValue::ProfileProjects(copy), source) => {
            let kept: Vec<_> = match source {
                Some(WorkspaceRecordValue::ProfileProjects(source)) => {
                    source.shown.iter().chain(&source.paused).collect()
                }
                _ => Vec::new(),
            };
            copy.shown
                .iter()
                .chain(&copy.paused)
                .filter(|project| !kept.contains(project))
                .map(ToString::to_string)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// What names a record to the user.
fn record_label(
    id: &WorkspaceRecordId,
    value: &WorkspaceRecordValue,
    profile_names: &HashMap<&SharedId, &str>,
) -> String {
    match (id, value) {
        (_, WorkspaceRecordValue::TerminalAction(action)) => {
            match (&action.display_name, &action.payload) {
                (Some(label), _) => format!("action {label}"),
                (None, TerminalActionPayloadValue::Text { text, .. }) => format!("action {text:?}"),
                (None, TerminalActionPayloadValue::KeyCombination { key, modifier }) => {
                    match modifier {
                        Some(modifier) => format!("action {modifier}+{key}"),
                        None => format!("action {key}"),
                    }
                }
            }
        }
        (_, WorkspaceRecordValue::TerminalKeybar(keybar)) => format!("keybar {}", keybar.title),
        (_, WorkspaceRecordValue::CmdPaletteMenu(menu)) => format!(
            "menu {}",
            menu.menus
                .first()
                .map_or("", |root| root.display_name.as_str())
        ),
        (_, WorkspaceRecordValue::TerminalControls(controls)) => {
            format!("controls {}", controls.title)
        }
        (_, WorkspaceRecordValue::TerminalLayout(layout)) => format!("layout {}", layout.title),
        (_, WorkspaceRecordValue::SystemSettings(_)) => "settings".to_owned(),
        (_, WorkspaceRecordValue::TerminalToolLayout(_)) => format!("layout of {}", id.key()),
        (_, WorkspaceRecordValue::Project(project)) => {
            format!("project {} ({})", id.key(), project.display_name)
        }
        (_, WorkspaceRecordValue::ProjectTabs(_)) => format!("tabs of {}", id.key()),
        (_, WorkspaceRecordValue::Profile(profile)) => format!("profile {}", profile.name),
        (_, WorkspaceRecordValue::ProfileOrder(_)) => "profile order".to_owned(),
        (WorkspaceRecordId::ProfileProjects(profile), WorkspaceRecordValue::ProfileProjects(_)) => {
            format!(
                "projects of profile {}",
                profile_names.get(profile).copied().unwrap_or(id.key())
            )
        }
        (_, WorkspaceRecordValue::PairedDevice(device)) => format!("device {}", device.label),
        (_, WorkspaceRecordValue::PairedDevicePasscode(_)) => {
            format!("passcode of device {}", id.key())
        }
        (_, WorkspaceRecordValue::TerminalBuiltInAction(_)) => {
            format!("built-in action {}", id.key())
        }
        (_, WorkspaceRecordValue::TerminalWidgetControl(_)) => format!("control {}", id.key()),
        (_, WorkspaceRecordValue::ProfileProjects(_)) => {
            format!("projects of profile {}", id.key())
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_replica_models::{ReplicaHlc, ReplicaSyncRevision, ReplicaVersion};

    use super::*;
    use crate::{
        MachineName, ProjectId, SessionName, TerminalBuiltInAction,
        connections::PairedDeviceId,
        terminal_controls::TerminalControlWidget,
        workspace::{
            CmdPaletteMenuNodeValue, CmdPaletteMenuValue, PairedDeviceValue, ProfileProjectsValue,
            ProfileValue, ProjectTabValue, TerminalActionValue, TerminalControlPlacementValue,
            TerminalControlsValue, TerminalControlsVariantValue, TerminalKeybarValue,
            TerminalLayoutValue,
        },
    };

    fn id(byte: u8) -> SharedId {
        SharedId::from_random_bytes([byte; 16])
    }

    fn project(name: &str) -> ProjectId {
        ProjectId::try_new(name.to_owned()).unwrap()
    }

    fn record(id: WorkspaceRecordId, value: WorkspaceRecordValue) -> WorkspaceRecord {
        WorkspaceRecord::try_new(
            id,
            ReplicaVersion {
                hlc: ReplicaHlc::new(1),
                machine: MachineName::try_new("tower".to_owned()).unwrap(),
            },
            ReplicaSyncRevision::new(1),
            Some(value),
        )
        .unwrap()
    }

    fn tab(machine: &str, session: &str) -> ProjectTabValue {
        ProjectTabValue {
            machine: MachineName::try_new(machine.to_owned()).unwrap(),
            session: SessionName::try_new(session.to_owned()).unwrap(),
        }
    }

    /// A box's terminal configuration: one layout with its parts and a labelless action.
    fn configuration(byte: u8, placement_x: f64) -> Vec<WorkspaceRecord> {
        let (layout, keybar, menu, controls, action) = (
            id(byte),
            id(byte + 1),
            id(byte + 2),
            id(byte + 3),
            id(byte + 4),
        );
        let placement = TerminalControlPlacementValue {
            position: 0,
            control: TerminalControlReference::Widget(TerminalControlWidget::QuickRead),
            x: placement_x,
            y: 1.0,
        };
        vec![
            record(
                WorkspaceRecordId::TerminalAction(action.clone()),
                WorkspaceRecordValue::TerminalAction(TerminalActionValue {
                    display_name: None,
                    icon_id: None,
                    color_override: None,
                    payload: TerminalActionPayloadValue::KeyCombination {
                        key: "c".to_owned(),
                        modifier: Some("control".to_owned()),
                    },
                    control_opacity: None,
                }),
            ),
            record(
                WorkspaceRecordId::TerminalKeybar(keybar.clone()),
                WorkspaceRecordValue::TerminalKeybar(TerminalKeybarValue {
                    title: "Keys".to_owned(),
                    actions: vec![
                        TerminalActionReference::BuiltIn(TerminalBuiltInAction::Escape),
                        TerminalActionReference::Custom(action),
                    ],
                }),
            ),
            record(
                WorkspaceRecordId::CmdPaletteMenu(menu.clone()),
                WorkspaceRecordValue::CmdPaletteMenu(CmdPaletteMenuValue {
                    menus: vec![CmdPaletteMenuNodeValue {
                        display_name: "Commands".to_owned(),
                        icon_id: "terminal".to_owned(),
                        entries: Vec::new(),
                    }],
                }),
            ),
            record(
                WorkspaceRecordId::TerminalControls(controls.clone()),
                WorkspaceRecordValue::TerminalControls(TerminalControlsValue {
                    title: "Controls".to_owned(),
                    variants: vec![TerminalControlsVariantValue {
                        keyboard_shown: false,
                        viewport_width: 390.0,
                        viewport_height: 844.0,
                        screen_width: 390.0,
                        screen_height: 844.0,
                        placements: vec![placement],
                    }],
                }),
            ),
            record(
                WorkspaceRecordId::TerminalLayout(layout),
                WorkspaceRecordValue::TerminalLayout(TerminalLayoutValue {
                    title: "Personal".to_owned(),
                    icon_id: "user".to_owned(),
                    color: "#123456".to_owned(),
                    cmd_palette_menu: menu,
                    keybar,
                    controls,
                }),
            ),
        ]
    }

    /// A box's workspace: its configuration, a profile with projects, a project's tabs, and a
    /// paired device.
    fn workspace(
        byte: u8,
        projects: &[&str],
        tabs: Vec<ProjectTabValue>,
        placement_x: f64,
        device: u8,
    ) -> Vec<WorkspaceRecord> {
        let profile = id(byte + 5);
        let mut records = configuration(byte, placement_x);
        records.extend([
            record(
                WorkspaceRecordId::Profile(profile.clone()),
                WorkspaceRecordValue::Profile(ProfileValue {
                    name: "work".to_owned(),
                    file_filter: "profile_projects".to_owned(),
                    appearance_icon: "folder-git-2".to_owned(),
                    appearance_color: "#102030".to_owned(),
                    terminal_layout: None,
                }),
            ),
            record(
                WorkspaceRecordId::ProfileProjects(profile),
                WorkspaceRecordValue::ProfileProjects(ProfileProjectsValue {
                    shown: projects.iter().map(|name| project(name)).collect(),
                    paused: Vec::new(),
                }),
            ),
            record(
                WorkspaceRecordId::ProjectTabs(project("ALP")),
                WorkspaceRecordValue::ProjectTabs(ProjectTabsValue { tabs }),
            ),
            record(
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
        ]);
        records
    }

    fn labelless_action(byte: u8) -> WorkspaceRecord {
        record(
            WorkspaceRecordId::TerminalAction(id(byte)),
            WorkspaceRecordValue::TerminalAction(TerminalActionValue {
                display_name: None,
                icon_id: None,
                color_override: None,
                payload: TerminalActionPayloadValue::Text {
                    text: "make".to_owned(),
                    submit: true,
                },
                control_opacity: None,
            }),
        )
    }

    #[test]
    fn a_record_held_under_the_sources_id_matches_that_record_before_a_layout_claims_it() {
        let tower = configuration(10, 1.0);
        let mut gus = configuration(10, 1.0);
        for record in &mut gus {
            if let Some(WorkspaceRecordValue::TerminalLayout(layout)) = record.value() {
                let mut layout = layout.clone();
                layout.keybar = id(61);
                *record = WorkspaceRecord::try_new(
                    record.id().clone(),
                    record.version().clone(),
                    ReplicaSyncRevision::new(1),
                    Some(WorkspaceRecordValue::TerminalLayout(layout)),
                )
                .unwrap();
            }
        }
        gus.push(record(
            WorkspaceRecordId::TerminalKeybar(id(61)),
            WorkspaceRecordValue::TerminalKeybar(TerminalKeybarValue {
                title: "Keys".to_owned(),
                actions: Vec::new(),
            }),
        ));
        assert_eq!(match_identities(&tower, &gus), WorkspaceIdentities::new());
    }

    #[test]
    fn matching_records_take_the_sources_ids_through_names_layouts_and_payloads() {
        let tower = workspace(10, &["ALP"], Vec::new(), 1.0, 1);
        let gus = workspace(50, &["ALP"], Vec::new(), 1.0, 2);
        let identities = match_identities(&tower, &gus);
        for (kind, copy, source) in [
            (WorkspaceRecordKind::TerminalLayout, 50, 10),
            (WorkspaceRecordKind::TerminalKeybar, 51, 11),
            (WorkspaceRecordKind::CmdPaletteMenu, 52, 12),
            (WorkspaceRecordKind::TerminalControls, 53, 13),
            (WorkspaceRecordKind::TerminalAction, 54, 14),
            (WorkspaceRecordKind::Profile, 55, 15),
        ] {
            assert_eq!(
                identities.get(&(kind, id(copy))),
                Some(&id(source)),
                "{kind:?}"
            );
        }
    }

    /// The source's workspace and a copy that holds a project and tabs the source lacks.
    fn source_and_copy() -> (Vec<WorkspaceRecord>, Vec<WorkspaceRecord>) {
        let source = workspace(10, &["ALP"], vec![tab("tower", "alpha")], 1.0, 1);
        let mut copy = workspace(
            50,
            &["ALP", "GAM"],
            vec![tab("tower", "alpha"), tab("gus", "alpha-1")],
            2.0,
            2,
        );
        copy.push(record(
            WorkspaceRecordId::Project(project("GAM")),
            WorkspaceRecordValue::Project(Box::new(crate::workspace::ProjectValue {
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
        ));
        copy.push(record(
            WorkspaceRecordId::ProjectTabs(project("GAM")),
            WorkspaceRecordValue::ProjectTabs(ProjectTabsValue {
                tabs: vec![tab("gus", "gamma")],
            }),
        ));

        (source, copy)
    }

    #[test]
    fn the_copys_records_report_what_they_lose_and_where_they_differ() {
        let (source, copy) = source_and_copy();
        let matched = match_workspace(&source, &copy);
        let label = |id: &WorkspaceRecordId| {
            matched
                .labels
                .iter()
                .find(|(labelled, _)| labelled == id)
                .map(|(_, label)| label.as_str())
        };
        let losses = |id: &WorkspaceRecordId| {
            matched
                .losses
                .iter()
                .find(|(lost, _)| lost == id)
                .map_or_default(|(_, losses)| losses.clone())
        };
        let gamma = WorkspaceRecordId::Project(project("GAM"));
        let gamma_tabs = WorkspaceRecordId::ProjectTabs(project("GAM"));
        let alpha_tabs = WorkspaceRecordId::ProjectTabs(project("ALP"));
        let profile_projects = WorkspaceRecordId::ProfileProjects(id(55));
        assert_eq!(label(&gamma), Some("project GAM (Gamma)"));
        assert_eq!(label(&profile_projects), Some("projects of profile work"));
        assert_eq!(losses(&gamma_tabs), ["gus:gamma"]);
        assert_eq!(losses(&alpha_tabs), ["gus:alpha-1"]);
        assert_eq!(losses(&profile_projects), ["GAM"]);
        assert!(matched.replaced.contains(&alpha_tabs));
        assert!(matched.replaced.contains(&profile_projects));
        assert!(
            !matched
                .replaced
                .contains(&WorkspaceRecordId::Profile(id(55)))
        );
        assert!(!matched.replaced.contains(&gamma));
        assert!(matched.lists.contains(&gamma_tabs));
        assert!(!matched.lists.contains(&gamma));
    }

    #[test]
    fn of_actions_alike_on_the_copy_one_matches_the_sources() {
        let source = [labelless_action(1)];
        let copy = [labelless_action(2), labelless_action(3)];
        let matched = match_workspace(&source, &copy);
        assert_eq!(
            matched
                .identities
                .get(&(WorkspaceRecordKind::TerminalAction, id(2))),
            Some(&id(1))
        );
        assert_eq!(matched.identities.len(), 1);
        assert_eq!(matched.replaced, Vec::new());
        assert!(matched.labels.contains(&(
            WorkspaceRecordId::TerminalAction(id(3)),
            "action \"make\"".to_owned()
        )));
    }
}
