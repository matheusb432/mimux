//! The window's native tab inventory: identities, order, titles, the picker, and selection.
//!
//! A tab batch is validated whole, including the surfaces still retiring, before any tab
//! changes, so a rejected batch leaves the window as it was.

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
const TITLE_BYTES_MAX: usize = 1024;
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
    Picker,
}

#[derive(Debug)]
pub struct WindowTabs {
    sessions: Vec<SessionTab>,
    picker: Option<PickerTab>,
    selected: Option<NativeTabId>,
    /// The session tab to return to when the picker closes.
    selected_session_last: Option<NativeTabId>,
    id_next: u64,
}

impl WindowTabs {
    /// A window opens on the startup picker until its saved tabs are restored.
    #[must_use]
    pub fn with_startup_picker() -> Self {
        let mut tabs = Self {
            sessions: Vec::new(),
            picker: None,
            selected: None,
            selected_session_last: None,
            id_next: 1,
        };
        tabs.add_picker(PickerKind::Startup);
        tabs
    }

    /// Session tabs in their order, then the picker, as the desktop's inventory.
    #[must_use]
    pub fn inventory(&self) -> Vec<NativeTab> {
        self.sessions
            .iter()
            .map(|tab| NativeTab {
                id: tab.id.get(),
                key: tab.key.clone(),
                title: tab.title.clone(),
            })
            .chain(self.picker.map(|picker| NativeTab {
                id: picker.id.get(),
                key: picker.key().to_owned(),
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

    /// Finds a tab the desktop names by its wire id.
    #[must_use]
    pub fn find(&self, id: u64) -> Option<NativeTabId> {
        self.sessions
            .iter()
            .map(|tab| tab.id)
            .chain(self.picker.map(|picker| picker.id))
            .find(|candidate| candidate.get() == id)
    }

    #[must_use]
    pub fn selection(&self) -> Selection<'_> {
        if let Some(picker) = self.picker
            && self.selected == Some(picker.id)
        {
            return Selection::Picker(picker.kind);
        }
        self.selected
            .and_then(|id| self.session(id))
            .map_or(Selection::Nothing, Selection::Session)
    }

    /// Checks the whole batch, including the surfaces still retiring, before anything changes.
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
        if remaining > TABS_MAX || remaining + departing + retiring > SURFACES_MAX {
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
                None => {}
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

    /// Selects the open picker, opening one first.
    pub fn open_picker(&mut self) {
        let id = match self.picker {
            Some(picker) => picker.id,
            None => self.add_picker(PickerKind::Requested),
        };
        self.select(id);
    }

    /// Removes a tab, selecting its neighbor, or for the picker the session tab selected before
    /// it, when it was selected.
    pub fn close(&mut self, id: NativeTabId) -> Option<ClosedTab> {
        if let Some(picker) = self.picker
            && picker.id == id
        {
            self.picker = None;
            if self.selected == Some(id) {
                self.selected = self
                    .selected_session_last
                    .filter(|last| self.session(*last).is_some())
                    .or_else(|| self.sessions.first().map(|tab| tab.id));
            }
            return Some(ClosedTab::Picker);
        }
        let index = self.sessions.iter().position(|tab| tab.id == id)?;
        let tab = self.sessions.remove(index);
        if self.selected_session_last == Some(id) {
            self.selected_session_last = None;
        }
        if self.selected == Some(id) {
            self.selected = self
                .sessions
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|index| self.sessions.get(index))
                })
                .map(|tab| tab.id)
                .or_else(|| self.picker.map(|picker| picker.id));
        }
        Some(ClosedTab::Session(tab))
    }

    /// The session tab the selected picker opened over, which stays shown behind it.
    #[must_use]
    pub fn behind_picker(&self) -> Option<&SessionTab> {
        match self.selection() {
            Selection::Picker(_) => self.selected_session_last.and_then(|id| self.session(id)),
            Selection::Session(_) | Selection::Nothing => None,
        }
    }

    /// Whether the user may close the picker: only while a session tab can take its place.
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
        let exists =
            self.session(id).is_some() || self.picker.is_some_and(|picker| picker.id == id);
        if !exists || self.selected == Some(id) {
            return false;
        }
        if let Some(current) = self.selected
            && self.session(current).is_some()
        {
            self.selected_session_last = Some(current);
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
    use mimux_models::SessionName;

    use super::*;

    fn tab(key: &str) -> NativeSessionTab {
        NativeSessionTab {
            key: format!("1:{key}"),
            session: HostSession::local(SessionName::try_new(key.to_owned()).unwrap()),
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
        assert_eq!(tabs.behind_picker().map(SessionTab::key), Some("1:beta"));
        tabs.close(tabs.picker().unwrap());
        assert_eq!(selected_key(&tabs).as_deref(), Some("1:beta"));
    }
}
