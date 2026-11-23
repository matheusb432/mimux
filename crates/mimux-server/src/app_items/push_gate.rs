//! Which app items push, and when: once when an item starts needing the user, or needs them
//! again since a later moment, per stretch that neither the item nor its app's tab is shown.

use std::collections::{HashMap, HashSet};

use mimux_models::{
    agents::AgentTime,
    apps::{
        AppId, AppLink,
        items::{AppItem, AppItemId, AppItemState, AppItems},
    },
    push_notifications::app_items::AppItemPushTargets,
};

/// An item that needs the user, as the gate last saw it.
#[derive(Debug)]
struct WaitingItem {
    since: Option<AgentTime>,
    link: AppLink,
}

/// One app's items that need the user, and those pushed since they were last shown.
#[derive(Debug, Default)]
struct AppAttention {
    waiting: HashMap<AppItemId, WaitingItem>,
    outstanding: HashSet<AppItemId>,
}

#[derive(Debug)]
pub(super) struct AppItemPushGate {
    /// When the server started: an app's first snapshot takes items that needed the user before
    /// it as known, so a restart pushes nothing again.
    started_at: AgentTime,
    apps: HashMap<AppId, AppAttention>,
}

impl AppItemPushGate {
    pub(super) fn new(started_at: AgentTime) -> Self {
        Self {
            started_at,
            apps: HashMap::new(),
        }
    }

    /// The items of `app`'s snapshot `items` to push: those that newly need the user, by their
    /// IDs or a later `since`, which `targets` admit, and none while `viewed` says a client shows
    /// the app's tab or for an item pushed since it was last shown.
    pub(super) fn observe(
        &mut self,
        app: &AppId,
        items: &AppItems,
        targets: &AppItemPushTargets,
        viewed: bool,
    ) -> Vec<AppItem> {
        let started_at = self.started_at;
        let first = !self.apps.contains_key(app);
        let attention = self.apps.entry(app.clone()).or_default();
        let mut waiting = HashMap::new();
        let mut ready = Vec::new();
        for item in items
            .as_slice()
            .iter()
            .filter(|item| item.state == AppItemState::NeedsYou)
        {
            let newly = attention
                .waiting
                .get(&item.id)
                .is_none_or(|seen| item.since > seen.since);
            waiting.insert(
                item.id.clone(),
                WaitingItem {
                    since: item.since,
                    link: item.link.clone(),
                },
            );
            let known_before_start = first && item.since.is_none_or(|since| since < started_at);
            if !newly
                || known_before_start
                || viewed
                || attention.outstanding.contains(&item.id)
                || !targets.admits(item.path.as_ref())
            {
                continue;
            }
            attention.outstanding.insert(item.id.clone());
            ready.push(item.clone());
        }
        attention.outstanding.retain(|id| waiting.contains_key(id));
        attention.waiting = waiting;
        ready
    }

    /// Notes that a client shows `app`'s tab, so its items push again once they next need the
    /// user.
    pub(super) fn viewed(&mut self, app: &AppId) {
        if let Some(attention) = self.apps.get_mut(app) {
            attention.outstanding.clear();
        }
    }

    /// Notes that a client asked `app` to show `link` in its own window, as viewing the items
    /// there.
    pub(super) fn revealed(&mut self, app: &AppId, link: &AppLink) {
        if let Some(attention) = self.apps.get_mut(app) {
            let waiting = &attention.waiting;
            attention
                .outstanding
                .retain(|id| waiting.get(id).is_none_or(|item| &item.link != link));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{
        Project, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
        apps::{
            AppPath,
            items::{AppItemDetail, AppItemTitle},
        },
    };

    use super::*;

    const STARTED_AT: AgentTime = AgentTime::from_unix_micros(1_000);
    const NONE: [&str; 0] = [];

    fn app() -> AppId {
        AppId::try_new("heron".to_owned()).unwrap()
    }

    fn item(id: &str, state: AppItemState, since: Option<i64>) -> AppItem {
        AppItem {
            id: AppItemId::try_new(id.to_owned()).unwrap(),
            title: AppItemTitle::try_new(format!("Round {id}")).unwrap(),
            detail: AppItemDetail::default(),
            state,
            since: since.map(AgentTime::from_unix_micros),
            path: Some(AppPath::normalize(&format!("/games/{id}")).unwrap()),
            link: AppLink::try_new(format!("rounds/{id}/")).unwrap(),
            project: None,
        }
    }

    fn waiting(id: &str, since: i64) -> AppItem {
        item(id, AppItemState::NeedsYou, Some(since))
    }

    fn snapshot(items: impl IntoIterator<Item = AppItem>) -> AppItems {
        let mut snapshot = AppItems::new(None);
        for item in items {
            snapshot.push(item).unwrap();
        }
        snapshot
    }

    fn subscribed() -> AppItemPushTargets {
        AppItemPushTargets::new(&[], &[], true)
    }

    fn pushed(
        gate: &mut AppItemPushGate,
        items: impl IntoIterator<Item = AppItem>,
        viewed: bool,
    ) -> Vec<String> {
        gate.observe(&app(), &snapshot(items), &subscribed(), viewed)
            .iter()
            .map(|item| item.id.as_ref().to_owned())
            .collect()
    }

    #[test]
    fn an_item_pushes_once_per_unviewed_stretch_and_again_when_it_needs_the_user_anew() {
        let mut gate = AppItemPushGate::new(STARTED_AT);
        assert_eq!(pushed(&mut gate, [waiting("a", 2_000)], false), ["a"]);
        assert_eq!(pushed(&mut gate, [waiting("a", 2_000)], false), NONE);
        assert_eq!(
            pushed(&mut gate, [waiting("a", 3_000)], false),
            NONE,
            "pushed already since it was last shown"
        );
        gate.viewed(&app());
        assert_eq!(pushed(&mut gate, [waiting("a", 3_000)], false), NONE);
        assert_eq!(pushed(&mut gate, [waiting("a", 4_000)], false), ["a"]);

        let working = item("a", AppItemState::Working, Some(5_000));
        assert_eq!(pushed(&mut gate, [working], false), NONE);
        assert_eq!(
            pushed(&mut gate, [item("a", AppItemState::NeedsYou, None)], false),
            ["a"],
            "needing the user again after leaving that state pushes again"
        );
    }

    #[test]
    fn a_shown_tab_holds_back_pushes_and_a_reveal_clears_its_item() {
        let mut gate = AppItemPushGate::new(STARTED_AT);
        assert_eq!(pushed(&mut gate, [waiting("a", 2_000)], true), NONE);
        assert_eq!(
            pushed(&mut gate, [waiting("a", 2_000)], false),
            NONE,
            "what a shown tab held back stays seen"
        );
        assert_eq!(
            pushed(&mut gate, [waiting("a", 2_000), waiting("b", 2_000)], false),
            ["b"]
        );
        gate.revealed(&app(), &AppLink::try_new("rounds/a/".to_owned()).unwrap());
        assert_eq!(
            pushed(&mut gate, [waiting("a", 3_000), waiting("b", 3_000)], false),
            ["a"],
            "only the revealed item was seen"
        );
    }

    #[test]
    fn a_first_snapshot_takes_what_needed_the_user_before_the_start_as_known() {
        let mut gate = AppItemPushGate::new(STARTED_AT);
        let before = waiting("before", 500);
        let unknown = item("unknown", AppItemState::NeedsYou, None);
        let after = waiting("after", 1_500);
        assert_eq!(
            pushed(&mut gate, [before.clone(), unknown.clone(), after], false),
            ["after"]
        );
        let new = item("new", AppItemState::NeedsYou, None);
        assert_eq!(pushed(&mut gate, [before, unknown, new], false), ["new"]);
    }

    #[test]
    fn items_push_only_where_their_targets_admit_them() {
        let paused = Project::new(
            ProjectId::try_new("PA".to_owned()).unwrap(),
            ProjectName::try_new("Paused".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("pa".to_owned()).unwrap(),
            ProjectPath::try_new("/games/a".into()).unwrap(),
            None,
            ProjectStatus::PAUSED,
        );
        let targets = AppItemPushTargets::new(&[paused], &[], true);
        let mut gate = AppItemPushGate::new(STARTED_AT);
        let ready = gate.observe(
            &app(),
            &snapshot([waiting("a", 2_000), waiting("b", 2_000)]),
            &targets,
            false,
        );
        assert_eq!(ready, [waiting("b", 2_000)]);
    }
}
