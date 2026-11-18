//! The window's native tab inventory: identities, order, titles, the picker, the local shell
//! tabs, the Settings tab, and selection.
//!
//! A tab batch is validated whole, including the surfaces still retiring, before any tab
//! changes, so a rejected batch leaves the window as it was. The local shell tabs and the Settings
//! tab are the window's own: they follow the session tabs in the tab row, in that order, and stay
//! out of the desktop's inventory, so desktop batches, reconciliation, and picker dismissal never
//! see them.

use mimux_application::ghostty::ports::{
    NativeSessionTab, NativeTab, NativeTabProject, NativeTabUpdate,
};
use mimux_models::{HostSession, PROFILE_TERMINAL_TABS_MAX};

/// Session tabs one window holds: a profile's saved tabs plus those retained from the previous
/// profile until its saved tabs arrive.
pub const TABS_MAX: usize = 2 * PROFILE_TERMINAL_TABS_MAX;
/// Live and retiring terminal surfaces together, so rapid replacement cannot grow without bound.
pub const SURFACES_MAX: usize = 2 * TABS_MAX;
const KEY_BYTES_MAX: usize = 512;
/// Fits a host, a session name, and a program title together.
const TITLE_BYTES_MAX: usize = 2048;
/// Local shell tabs one window holds; opening another while this many are open shows the last.
pub const LOCAL_SHELLS_MAX: usize = 4;
/// The picker the window opens on, which the first restored tabs replace.
const STARTUP_PICKER_KEY: &str = "";
const PICKER_KEY: &str = "settings";

/// Identifies a native tab; a window never reuses one.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NativeTabId(u64);

impl NativeTabId {
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    #[cfg(test)]
    pub(crate) const fn for_tests(id: u64) -> Self {
        Self(id)
    }
}

/// A tab showing one session's terminal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionTab {
    id: NativeTabId,
    key: String,
    session: HostSession,
    title: String,
    project: Option<NativeTabProject>,
}

impl SessionTab {
    #[must_use]
    pub const fn id(&self) -> NativeTabId {
        self.id
    }

    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    #[must_use]
    pub const fn session(&self) -> &HostSession {
        &self.session
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub const fn project(&self) -> Option<&NativeTabProject> {
        self.project.as_ref()
    }
}

/// The Settings tab's title in the tab row.
pub const SETTINGS_TITLE: &str = "Settings";
/// A local shell tab's title in the tab row.
pub const LOCAL_SHELL_TITLE: &str = "Local shell";
/// What the settings picker covers, which the palette and the window title name.
pub const SETTINGS_SUMMARY: &str = "Appearance, sessions, and profiles";

/// Why the picker is open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PickerKind {
    /// The window just opened and its saved tabs have not arrived.
    Startup,
    /// The user asked for it, or the last session tab closed.
    Requested,
}

#[derive(Clone, Copy, Debug)]
struct PickerTab {
    id: NativeTabId,
    kind: PickerKind,
}

impl PickerTab {
    const fn key(self) -> &'static str {
        match self.kind {
            PickerKind::Startup => STARTUP_PICKER_KEY,
            PickerKind::Requested => PICKER_KEY,
        }
    }
}

/// What the window shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selection<'a> {
    Session(&'a SessionTab),
    LocalShell(NativeTabId),
    Settings(NativeTabId),
    Picker(PickerKind),
    Nothing,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UpdateTabsError {
    #[error("a tab batch names more than {TABS_MAX} tabs in one list")]
    BatchTooLarge,
    #[error("the tab key `{0}` is empty, longer than {KEY_BYTES_MAX} bytes, or a picker's")]
    InvalidKey(String),
    #[error("the tab key `{0}` appears twice in one batch")]
    DuplicateKey(String),
    #[error("a tab title is longer than {TITLE_BYTES_MAX} bytes")]
    TitleTooLong,
    #[error("the window holds no more tabs until closed ones finish retiring")]
    Capacity,
}

/// A validated batch: tabs to close, tabs to create, and the order to apply.
#[derive(Debug)]
pub struct TabUpdatePlan {
    close: Vec<NativeTabId>,
    create: Vec<NativeSessionTab>,
    order: Vec<String>,
}

/// What an applied batch changed, for the shell to retire and start terminals.
#[derive(Debug, Default)]
pub struct AppliedUpdate {
    pub closed: Vec<SessionTab>,
    pub picker_closed: bool,
    pub created: Vec<NativeTabId>,
}

/// What closing one tab removed.
#[derive(Debug, Eq, PartialEq)]
pub enum ClosedTab {
    Session(SessionTab),
    LocalShell,
    Settings,
    Picker,
}

#[derive(Debug)]
pub struct WindowTabs {
    sessions: Vec<SessionTab>,
    /// The window's own local shell tabs, after the session tabs, in the order they opened.
    local_shells: Vec<NativeTabId>,
    /// The window's own Settings tab, after the local shell tabs.
    settings: Option<NativeTabId>,
    picker: Option<PickerTab>,
    selected: Option<NativeTabId>,
    /// The session or Settings tab to return to when the picker closes.
    selected_row_last: Option<NativeTabId>,
    /// The session tab shown when the Settings tab was selected, to return to when it closes.
    settings_opener: Option<NativeTabId>,
    id_next: u64,
}

impl WindowTabs {
    /// A window opens on the startup picker until its saved tabs are restored.
    #[must_use]
    pub fn with_startup_picker() -> Self {
        let mut tabs = Self {
            sessions: Vec::new(),
            local_shells: Vec::new(),
            settings: None,
            picker: None,
            selected: None,
            selected_row_last: None,
            settings_opener: None,
            id_next: 1,
        };
        tabs.add_picker(PickerKind::Startup);
        tabs
    }

    /// Session tabs in their order, then the picker, as the desktop's inventory; the local shell
    /// tabs and the Settings tab are the window's own.
    #[must_use]
    pub fn inventory(&self) -> Vec<NativeTab> {
        self.sessions
            .iter()
            .map(|tab| NativeTab {
                id: tab.id.get(),
                key: tab.key.clone(),
                session: Some(tab.session.clone()),
                title: tab.title.clone(),
            })
            .chain(self.picker.map(|picker| NativeTab {
                id: picker.id.get(),
                key: picker.key().to_owned(),
                session: None,
                title: "Mimux".to_owned(),
            }))
            .collect()
    }

    #[must_use]
    pub fn sessions(&self) -> &[SessionTab] {
        &self.sessions
    }

    #[must_use]
    pub fn session(&self, id: NativeTabId) -> Option<&SessionTab> {
        self.sessions.iter().find(|tab| tab.id == id)
    }

    /// Finds a tab the desktop names by its wire id, which is never a local shell tab's or the
    /// Settings tab's.
    #[must_use]
    pub fn find(&self, id: u64) -> Option<NativeTabId> {
        self.sessions
            .iter()
            .map(|tab| tab.id)
            .chain(self.picker.map(|picker| picker.id))
            .find(|candidate| candidate.get() == id)
    }

    /// Finds a tab of the tab row by its wire id, as the row's and status cards' actions name it.
    #[must_use]
    pub fn find_in_row(&self, id: u64) -> Option<NativeTabId> {
        self.row()
            .into_iter()
            .find(|candidate| candidate.get() == id)
    }

    /// The tab row's tabs in order: the session tabs, the local shell tabs, then the Settings tab.
    #[must_use]
    pub fn row(&self) -> Vec<NativeTabId> {
        self.sessions
            .iter()
            .map(|tab| tab.id)
            .chain(self.local_shells.iter().copied())
            .chain(self.settings)
            .collect()
    }

    /// Whether the tab row shows `id`: a session tab, a local shell tab, or the Settings tab.
    #[must_use]
    pub fn in_row(&self, id: NativeTabId) -> bool {
        self.settings == Some(id) || self.is_local_shell(id) || self.session(id).is_some()
    }

    /// The local shell tabs in the order they opened.
    #[must_use]
    pub fn local_shells(&self) -> &[NativeTabId] {
        &self.local_shells
    }

    #[must_use]
    pub fn is_local_shell(&self, id: NativeTabId) -> bool {
        self.local_shells.contains(&id)
    }

    #[must_use]
    pub const fn settings(&self) -> Option<NativeTabId> {
        self.settings
    }

    #[must_use]
    pub fn selection(&self) -> Selection<'_> {
        if let Some(picker) = self.picker
            && self.selected == Some(picker.id)
        {
            return Selection::Picker(picker.kind);
        }
        match self.selected {
            Some(id) if self.settings == Some(id) => Selection::Settings(id),
            Some(id) if self.is_local_shell(id) => Selection::LocalShell(id),
            selected => selected
                .and_then(|id| self.session(id))
                .map_or(Selection::Nothing, Selection::Session),
        }
    }

    /// The selected tab of the tab row; none while the picker is selected.
    #[must_use]
    pub fn selected_in_row(&self) -> Option<NativeTabId> {
        self.selected.filter(|id| self.in_row(*id))
    }

    /// The tab whose terminal the window shows: the selected tab of the tab row, or the one the
    /// selected picker opened over.
    #[must_use]
    pub fn shown_in_row(&self) -> Option<NativeTabId> {
        self.selected_in_row().or_else(|| self.behind_picker())
    }

    /// Checks the whole batch, including the window's own tabs and the surfaces still retiring,
    /// before anything changes.
    pub fn plan_update(
        &self,
        update: &NativeTabUpdate,
        retiring: usize,
    ) -> Result<TabUpdatePlan, UpdateTabsError> {
        if [update.close.len(), update.create.len(), update.order.len()]
            .into_iter()
            .any(|length| length > TABS_MAX)
        {
            return Err(UpdateTabsError::BatchTooLarge);
        }
        for (index, tab) in update.create.iter().enumerate() {
            validate_key(&tab.key)?;
            validate_title(&tab.title)?;
            if update.create[..index]
                .iter()
                .any(|previous| previous.key == tab.key)
            {
                return Err(UpdateTabsError::DuplicateKey(tab.key.clone()));
            }
        }
        for (index, key) in update.order.iter().enumerate() {
            validate_key(key)?;
            if update.order[..index].contains(key) {
                return Err(UpdateTabsError::DuplicateKey(key.clone()));
            }
        }
        let close: Vec<_> = self
            .sessions
            .iter()
            .map(|tab| tab.id)
            .chain(self.picker.map(|picker| picker.id))
            .filter(|id| update.close.contains(&id.get()))
            .collect();
        let retained = |key: &str| {
            self.sessions
                .iter()
                .any(|tab| tab.key == key && !close.contains(&tab.id))
        };
        let create: Vec<_> = update
            .create
            .iter()
            .filter(|tab| !retained(&tab.key))
            .cloned()
            .collect();
        let departing = self
            .sessions
            .iter()
            .filter(|tab| close.contains(&tab.id))
            .count();
        let remaining = self.sessions.len() - departing + create.len();
        let own = self.own_tabs();
        if remaining > TABS_MAX || remaining + departing + own + retiring > SURFACES_MAX {
            return Err(UpdateTabsError::Capacity);
        }
        Ok(TabUpdatePlan {
            close,
            create,
            order: update.order.clone(),
        })
    }

    pub fn apply(&mut self, plan: TabUpdatePlan) -> AppliedUpdate {
        let mut applied = AppliedUpdate::default();
        for id in plan.close {
            match self.close(id) {
                Some(ClosedTab::Session(tab)) => applied.closed.push(tab),
                Some(ClosedTab::Picker) => applied.picker_closed = true,
                // A plan names only the desktop's tabs.
                Some(ClosedTab::LocalShell | ClosedTab::Settings) | None => {}
            }
        }
        for tab in plan.create {
            let id = self.allocate_id();
            self.sessions.push(SessionTab {
                id,
                key: tab.key,
                session: tab.session,
                title: tab.title,
                project: tab.project,
            });
            applied.created.push(id);
        }
        let mut ordered = Vec::with_capacity(self.sessions.len());
        for key in &plan.order {
            if let Some(index) = self.sessions.iter().position(|tab| &tab.key == key) {
                ordered.push(self.sessions.remove(index));
            }
        }
        ordered.append(&mut self.sessions);
        self.sessions = ordered;
        if self.selected.is_none() {
            self.selected = self.sessions.first().map(|tab| tab.id);
        }
        applied
    }

    /// Orders the session tabs as `order` lists their sessions; tabs it leaves out follow in
    /// their order.
    pub fn arrange_sessions(&mut self, order: &[HostSession]) {
        self.sessions.sort_by_key(|tab| {
            order
                .iter()
                .position(|session| *session == tab.session)
                .unwrap_or(order.len())
        });
    }

    /// Selects the open picker, opening one first.
    pub fn open_picker(&mut self) {
        let id = match self.picker {
            Some(picker) => picker.id,
            None => self.add_picker(PickerKind::Requested),
        };
        self.select(id);
    }

    /// Adds the Settings tab after the local shell tabs without selecting it, counting the
    /// surfaces still retiring; an open Settings tab stays the only one.
    pub fn add_settings(&mut self, retiring: usize) -> Result<NativeTabId, UpdateTabsError> {
        if let Some(id) = self.settings {
            return Ok(id);
        }
        if self.sessions.len() + self.own_tabs() + 1 + retiring > SURFACES_MAX {
            return Err(UpdateTabsError::Capacity);
        }
        let id = self.allocate_id();
        self.settings = Some(id);
        Ok(id)
    }

    /// Adds a local shell tab after the others without selecting it, counting the surfaces still
    /// retiring; `None` while [`LOCAL_SHELLS_MAX`] are open.
    pub fn add_local_shell(
        &mut self,
        retiring: usize,
    ) -> Result<Option<NativeTabId>, UpdateTabsError> {
        if self.local_shells.len() >= LOCAL_SHELLS_MAX {
            return Ok(None);
        }
        if self.sessions.len() + self.own_tabs() + 1 + retiring > SURFACES_MAX {
            return Err(UpdateTabsError::Capacity);
        }
        let id = self.allocate_id();
        self.local_shells.push(id);
        Ok(Some(id))
    }

    /// The tabs of the tab row that are the window's own: the local shell tabs and the Settings
    /// tab.
    fn own_tabs(&self) -> usize {
        self.local_shells.len() + usize::from(self.settings.is_some())
    }

    /// Removes a tab and, when it was selected, selects its neighbor in the tab row, or for the
    /// picker and the Settings tab the tab shown before they were.
    pub fn close(&mut self, id: NativeTabId) -> Option<ClosedTab> {
        if let Some(picker) = self.picker
            && picker.id == id
        {
            self.picker = None;
            if self.selected == Some(id) {
                self.selected = self
                    .selected_row_last
                    .filter(|last| self.in_row(*last))
                    .or_else(|| self.row().first().copied());
            }
            return Some(ClosedTab::Picker);
        }
        let index = self.row().iter().position(|tab| *tab == id)?;
        let closed = if self.settings == Some(id) {
            self.settings = None;
            ClosedTab::Settings
        } else if let Some(local) = self.local_shells.iter().position(|tab| *tab == id) {
            self.local_shells.remove(local);
            ClosedTab::LocalShell
        } else {
            // Session tabs lead the row, so the row's index is the session's.
            ClosedTab::Session(self.sessions.remove(index))
        };
        if self.selected_row_last == Some(id) {
            self.selected_row_last = None;
        }
        if self.selected == Some(id) {
            let row = self.row();
            let opener = self
                .settings_opener
                .filter(|opener| matches!(closed, ClosedTab::Settings) && row.contains(opener));
            self.selected = opener
                .or_else(|| row.get(index).copied())
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|index| row.get(index).copied())
                })
                .or_else(|| self.picker.map(|picker| picker.id));
        }
        Some(closed)
    }

    /// The session or Settings tab the selected picker opened over, which stays shown behind it.
    #[must_use]
    pub fn behind_picker(&self) -> Option<NativeTabId> {
        match self.selection() {
            Selection::Picker(_) => self.selected_row_last.filter(|id| self.in_row(*id)),
            Selection::Session(_)
            | Selection::LocalShell(_)
            | Selection::Settings(_)
            | Selection::Nothing => None,
        }
    }

    /// Whether the user may close the picker: only while a session tab can take its place, since
    /// the desktop keeps a picker while it has no session tab.
    #[must_use]
    pub fn picker_closable(&self) -> bool {
        !self.sessions.is_empty()
    }

    #[must_use]
    pub const fn picker(&self) -> Option<NativeTabId> {
        match self.picker {
            Some(picker) => Some(picker.id),
            None => None,
        }
    }

    /// Returns whether the selection changed.
    pub fn select(&mut self, id: NativeTabId) -> bool {
        let exists = self.in_row(id) || self.picker.is_some_and(|picker| picker.id == id);
        if !exists || self.selected == Some(id) {
            return false;
        }
        if self.settings == Some(id) {
            self.settings_opener = self.shown_in_row().filter(|shown| *shown != id);
        }
        if let Some(current) = self.selected_in_row() {
            self.selected_row_last = Some(current);
        }
        self.selected = Some(id);
        true
    }

    /// Returns whether a session tab with `id` took the title.
    pub fn set_title(&mut self, id: NativeTabId, title: &str) -> Result<bool, UpdateTabsError> {
        validate_title(title)?;
        let Some(tab) = self.sessions.iter_mut().find(|tab| tab.id == id) else {
            return Ok(false);
        };
        title.clone_into(&mut tab.title);
        Ok(true)
    }

    fn add_picker(&mut self, kind: PickerKind) -> NativeTabId {
        let id = self.allocate_id();
        self.picker = Some(PickerTab { id, kind });
        if self.selected.is_none() {
            self.selected = Some(id);
        }
        id
    }

    fn allocate_id(&mut self) -> NativeTabId {
        let id = NativeTabId(self.id_next);
        self.id_next += 1;
        id
    }
}

fn validate_key(key: &str) -> Result<(), UpdateTabsError> {
    if key.is_empty() || key.len() > KEY_BYTES_MAX || key == PICKER_KEY {
        return Err(UpdateTabsError::InvalidKey(key.to_owned()));
    }
    Ok(())
}

const fn validate_title(title: &str) -> Result<(), UpdateTabsError> {
    if title.len() > TITLE_BYTES_MAX {
        return Err(UpdateTabsError::TitleTooLong);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::local;

    fn tab(key: &str) -> NativeSessionTab {
        NativeSessionTab {
            key: format!("1:{key}"),
            session: local(key),
            title: key.to_owned(),
            project: None,
        }
    }

    fn update(close: &[u64], create: &[&str], order: &[&str]) -> NativeTabUpdate {
        NativeTabUpdate {
            close: close.to_vec(),
            create: create.iter().map(|key| tab(key)).collect(),
            order: order.iter().map(|key| format!("1:{key}")).collect(),
        }
    }

    fn apply(tabs: &mut WindowTabs, update: &NativeTabUpdate) -> AppliedUpdate {
        let plan = tabs.plan_update(update, 0).unwrap();
        tabs.apply(plan)
    }

    fn keys(tabs: &WindowTabs) -> Vec<String> {
        tabs.inventory().into_iter().map(|tab| tab.key).collect()
    }

    fn selected_key(tabs: &WindowTabs) -> Option<String> {
        match tabs.selection() {
            Selection::Session(tab) => Some(tab.key().to_owned()),
            Selection::LocalShell(_) => Some("local shell".to_owned()),
            Selection::Settings(_) => Some("Settings tab".to_owned()),
            Selection::Picker(_) => Some("picker".to_owned()),
            Selection::Nothing => None,
        }
    }

    #[test]
    fn batches_create_missing_tabs_keep_retained_identities_and_follow_the_order() {
        let mut tabs = WindowTabs::with_startup_picker();
        assert_eq!(keys(&tabs), [""]);
        apply(
            &mut tabs,
            &update(&[], &["alpha", "beta"], &["alpha", "beta"]),
        );
        let beta = tabs.sessions()[1].id();
        let applied = apply(
            &mut tabs,
            &update(&[], &["beta", "gamma"], &["gamma", "missing", "beta"]),
        );
        assert_eq!(applied.created.len(), 1);
        assert_eq!(keys(&tabs), ["1:gamma", "1:beta", "1:alpha", ""]);
        assert_eq!(tabs.sessions()[1].id(), beta);
    }

    #[test]
    fn invalid_batches_change_nothing() {
        let mut tabs = WindowTabs::with_startup_picker();
        apply(&mut tabs, &update(&[], &["alpha"], &["alpha"]));
        let before = tabs.inventory();
        let alpha = tabs.sessions()[0].id().get();
        let too_many: Vec<String> = (0..=TABS_MAX).map(|index| format!("s{index}")).collect();
        let too_many: Vec<&str> = too_many.iter().map(String::as_str).collect();
        let mut long_title = update(&[], &["beta"], &[]);
        long_title.create[0].title = "x".repeat(TITLE_BYTES_MAX + 1);
        let mut picker_key = update(&[], &[], &[]);
        picker_key.order = vec![PICKER_KEY.to_owned()];
        for (invalid, error) in [
            (
                update(&[alpha], &["beta", "beta"], &[]),
                UpdateTabsError::DuplicateKey("1:beta".to_owned()),
            ),
            (
                update(&[alpha], &[], &["beta", "beta"]),
                UpdateTabsError::DuplicateKey("1:beta".to_owned()),
            ),
            (
                update(&[alpha], &too_many, &[]),
                UpdateTabsError::BatchTooLarge,
            ),
            (long_title, UpdateTabsError::TitleTooLong),
            (
                picker_key,
                UpdateTabsError::InvalidKey(PICKER_KEY.to_owned()),
            ),
        ] {
            assert_eq!(tabs.plan_update(&invalid, 0).unwrap_err(), error);
            assert_eq!(tabs.inventory(), before);
        }
    }

    #[test]
    fn capacity_counts_retained_created_and_retiring_surfaces() {
        let mut tabs = WindowTabs::with_startup_picker();
        let full: Vec<String> = (0..TABS_MAX).map(|index| format!("s{index}")).collect();
        let full: Vec<&str> = full.iter().map(String::as_str).collect();
        apply(&mut tabs, &update(&[], &full, &[]));
        assert_eq!(
            tabs.plan_update(&update(&[], &["extra"], &[]), 0)
                .unwrap_err(),
            UpdateTabsError::Capacity
        );
        let first = tabs.sessions()[0].id().get();
        let replace = update(&[first], &["extra"], &[]);
        assert!(
            tabs.plan_update(&replace, SURFACES_MAX - TABS_MAX - 1)
                .is_ok()
        );
        assert_eq!(
            tabs.plan_update(&replace, SURFACES_MAX - TABS_MAX)
                .unwrap_err(),
            UpdateTabsError::Capacity
        );
        assert_eq!(
            tabs.add_settings(SURFACES_MAX - TABS_MAX),
            Err(UpdateTabsError::Capacity)
        );
        tabs.add_settings(SURFACES_MAX - TABS_MAX - 1).unwrap();
        assert_eq!(
            tabs.plan_update(&replace, SURFACES_MAX - TABS_MAX - 1)
                .unwrap_err(),
            UpdateTabsError::Capacity
        );
    }

    #[test]
    fn closing_the_selected_tab_selects_its_neighbor_then_the_picker() {
        let mut tabs = WindowTabs::with_startup_picker();
        apply(&mut tabs, &update(&[], &["alpha", "beta", "gamma"], &[]));
        let ids: Vec<_> = tabs.sessions().iter().map(SessionTab::id).collect();
        let picker = tabs.picker().unwrap();
        assert_eq!(tabs.close(picker), Some(ClosedTab::Picker));
        assert_eq!(selected_key(&tabs).as_deref(), Some("1:alpha"));
        tabs.select(ids[1]);
        tabs.close(ids[1]);
        assert_eq!(selected_key(&tabs).as_deref(), Some("1:gamma"));
        tabs.close(ids[2]);
        assert_eq!(selected_key(&tabs).as_deref(), Some("1:alpha"));
        tabs.open_picker();
        tabs.close(ids[0]);
        assert_eq!(selected_key(&tabs).as_deref(), Some("picker"));
        assert!(!tabs.picker_closable());
        assert_eq!(keys(&tabs), ["settings"]);
    }

    #[test]
    fn closing_a_requested_picker_returns_to_the_tab_selected_before_it() {
        let mut tabs = WindowTabs::with_startup_picker();
        apply(&mut tabs, &update(&[], &["alpha", "beta"], &[]));
        tabs.close(tabs.picker().unwrap());
        tabs.select(tabs.sessions()[1].id());
        assert_eq!(tabs.behind_picker(), None);
        tabs.open_picker();
        assert_eq!(selected_key(&tabs).as_deref(), Some("picker"));
        assert_eq!(tabs.behind_picker(), Some(tabs.sessions()[1].id()));
        tabs.close(tabs.picker().unwrap());
        assert_eq!(selected_key(&tabs).as_deref(), Some("1:beta"));
    }

    #[test]
    fn the_settings_tab_follows_the_session_tabs_outside_the_desktop_inventory() {
        let mut tabs = WindowTabs::with_startup_picker();
        apply(&mut tabs, &update(&[], &["alpha"], &[]));
        let settings = tabs.add_settings(0).unwrap();
        assert_eq!(tabs.add_settings(0), Ok(settings));
        apply(&mut tabs, &update(&[], &["beta"], &["beta", "alpha"]));
        let sessions: Vec<_> = tabs.sessions().iter().map(SessionTab::id).collect();
        assert_eq!(tabs.row(), [sessions[0], sessions[1], settings]);
        assert_eq!(keys(&tabs), ["1:beta", "1:alpha", ""]);
        assert_eq!(tabs.find(settings.get()), None);
        assert_eq!(tabs.find_in_row(settings.get()), Some(settings));
        let applied = apply(&mut tabs, &update(&[settings.get()], &[], &[]));
        assert_eq!(applied.closed, Vec::new());
        assert_eq!(tabs.settings(), Some(settings));
    }

    #[test]
    fn the_settings_tab_selects_like_a_session_tab() {
        let mut tabs = WindowTabs::with_startup_picker();
        apply(&mut tabs, &update(&[], &["alpha", "beta"], &[]));
        tabs.close(tabs.picker().unwrap());
        let settings = tabs.add_settings(0).unwrap();
        assert_eq!(selected_key(&tabs).as_deref(), Some("1:alpha"));
        tabs.select(settings);
        assert_eq!(tabs.selection(), Selection::Settings(settings));
        tabs.open_picker();
        assert_eq!(tabs.behind_picker(), Some(settings));
        assert_eq!(tabs.shown_in_row(), Some(settings));
        tabs.close(tabs.picker().unwrap());
        assert_eq!(tabs.selected_in_row(), Some(settings));
        assert_eq!(tabs.close(settings), Some(ClosedTab::Settings));
        assert_eq!(selected_key(&tabs).as_deref(), Some("1:alpha"));
        tabs.select(tabs.sessions()[1].id());
        let settings = tabs.add_settings(0).unwrap();
        tabs.close(tabs.sessions()[1].id());
        assert_eq!(tabs.selection(), Selection::Settings(settings));
    }
}
