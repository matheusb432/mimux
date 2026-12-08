//! Keeps what the app last showed of the workspace in browser storage, so a launch draws it before
//! the network answers, whichever box answers then. Each owner of shown data restores its entry
//! when it starts and follows its value; the store writes the followed values a few seconds after
//! they change and when the page is hidden, and keeps the last value of an owner that unmounted,
//! such as a Home section while another screen shows, until that owner follows it again.
//!
//! Each entry keeps when its value was current. The store holds the entries an owner restored as
//! shown from the saved copy until a box answers that owner or the owner goes, so the connection
//! status can say how old the shown data is, and a write keeps a held entry's saved time rather
//! than dating the old value anew.
//!
//! The snapshot lives in local storage rather than `IndexedDB` because the first frame must read it
//! synchronously and its bound, [`snapshot_format::SNAPSHOT_TEXT_LENGTH_MAX`], fits local storage's
//! quota beside the app's preferences.

pub(crate) mod snapshot_format;

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use leptos::prelude::*;
use mimux_models::GatewayMachine;
use num_traits::ToPrimitive as _;
use send_wrapper::SendWrapper;

use self::snapshot_format::{
    SnapshotEntries, SnapshotEntry, SnapshotEntryName, SnapshotSavedAt, decode_snapshot,
    encode_snapshot,
};
use crate::shared::{
    browser_storage::local_storage,
    error::{log_warning, opaque_diagnostic},
    foreground::{ForegroundContext, ForegroundEvent, ForegroundSubscription},
};

const SNAPSHOT_STORAGE_KEY: &str = "mimux.snapshot.workspace";
/// Snapshots the app kept per server origin before it kept one of the workspace, each followed by
/// the origin it was saved from; the first launch that finds no workspace snapshot starts from one.
const LEGACY_SNAPSHOT_STORAGE_KEY_PREFIX: &str = "mimux.snapshot.https:";
const LEGACY_PLAIN_SNAPSHOT_STORAGE_KEY_PREFIX: &str = "mimux.snapshot.http:";
/// Coalesces bursts of changes, such as a launch's queries resolving, into one write.
const SNAPSHOT_WRITE_DELAY_MS: u32 = 3_000;

type SnapshotEncoder = Box<dyn Fn() -> Option<Vec<u8>>>;

struct SnapshotSource {
    id: u64,
    name: SnapshotEntryName,
    encode: SnapshotEncoder,
}

struct SnapshotState {
    restored: SnapshotEntries,
    /// What the next write saves of an entry no source has a current value for: the workspace
    /// snapshot's entries at launch, then each entry as last written. A migrated snapshot starts
    /// empty, so its per-origin entries reach the workspace snapshot only through their owners.
    kept: SnapshotEntries,
    sources: Vec<SnapshotSource>,
    next_source_id: u64,
    changed: bool,
    write_scheduled: bool,
    hidden_subscription: Option<ForegroundSubscription>,
}

/// The entries owners show from the saved copy, which no box has refreshed since, each with when
/// it was saved and the hold its owner took; each entry has one owner at a time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SavedEntriesShown {
    entries: BTreeMap<SnapshotEntryName, SavedEntryHold>,
    next_hold: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SavedEntryHold {
    saved_at: SnapshotSavedAt,
    hold: u64,
}

impl SavedEntriesShown {
    /// Holds `name` as shown from its copy saved at `saved_at`, in place of an earlier owner's
    /// hold.
    fn hold(&mut self, name: SnapshotEntryName, saved_at: SnapshotSavedAt) {
        let hold = self.next_hold;
        self.next_hold = self.next_hold.wrapping_add(1);
        self.entries.insert(name, SavedEntryHold { saved_at, hold });
    }

    /// The hold `name`'s owner took, while one holds it.
    fn hold_of(&self, name: SnapshotEntryName) -> Option<u64> {
        self.entries.get(&name).map(|entry| entry.hold)
    }

    fn saved_at(&self, name: SnapshotEntryName) -> Option<SnapshotSavedAt> {
        self.entries.get(&name).map(|entry| entry.saved_at)
    }

    /// Releases `name`, as when a box answers its owner; `false` when nothing held it.
    fn release(&mut self, name: SnapshotEntryName) -> bool {
        self.entries.remove(&name).is_some()
    }

    /// Releases `name` only while `hold` holds it, so an owner that goes after its successor
    /// restored the entry leaves the successor's hold.
    fn release_hold(&mut self, name: SnapshotEntryName, hold: u64) -> bool {
        if self.hold_of(name) != Some(hold) {
            return false;
        }
        self.release(name)
    }

    /// When the oldest entry shown from the saved copy was saved, while any is.
    fn oldest(&self) -> Option<SnapshotSavedAt> {
        self.entries.values().map(|entry| entry.saved_at).min()
    }
}

/// The workspace's snapshot: the entries restored at launch and the values followed since.
#[derive(Clone, Copy)]
pub(crate) struct SnapshotStore {
    state: StoredValue<SendWrapper<Rc<RefCell<SnapshotState>>>>,
    saved: bool,
    stale: RwSignal<bool>,
    shown: RwSignal<SavedEntriesShown>,
    /// The machine whose sessions a snapshot migrated from the per-origin format names with no
    /// host; unknown for the workspace snapshot, whose entries name every session's machine.
    legacy_machine: StoredValue<GatewayMachine>,
    /// Whether the app may keep what it shows in storage now.
    persisted: Signal<bool>,
}

impl SnapshotStore {
    /// Reads the workspace snapshot, or the first time, the per-origin snapshot of the first of
    /// `legacy_origins` that has one, with the machine its entries name with no host; the app
    /// forgets every per-origin snapshot then. While `persisted` is false, as on a device whose
    /// lock could not hide what storage holds, the store reads and writes nothing.
    pub(crate) fn load(legacy_origins: &[(&str, GatewayMachine)], persisted: Signal<bool>) -> Self {
        let storage = local_storage().filter(|_| persisted.get_untracked());
        let mut legacy_machine = None;
        let text = storage.as_ref().and_then(|storage| {
            let workspace = storage.get_item(SNAPSHOT_STORAGE_KEY).ok().flatten();
            let legacy = take_legacy_snapshots(storage);
            workspace.or_else(|| {
                let (text, machine) = choose_legacy_snapshot(&legacy, legacy_origins)?;
                legacy_machine = Some(machine);
                Some(text)
            })
        });
        let restored = text
            .and_then(|text| {
                decode_snapshot(&text, mimux_wire::WIRE_CONTRACT)
                    .map_err(|error| {
                        log_warning("discarding the saved workspace snapshot", error);
                    })
                    .ok()
            })
            .unwrap_or_default();
        let saved = !restored.is_empty();
        let kept = if legacy_machine.is_some() {
            SnapshotEntries::default()
        } else {
            restored.clone()
        };
        Self {
            state: StoredValue::new(SendWrapper::new(Rc::new(RefCell::new(SnapshotState {
                restored,
                kept,
                sources: Vec::new(),
                next_source_id: 0,
                changed: false,
                write_scheduled: false,
                hidden_subscription: None,
            })))),
            saved,
            stale: RwSignal::new(saved),
            shown: RwSignal::new(SavedEntriesShown::default()),
            legacy_machine: StoredValue::new(legacy_machine.unwrap_or_default()),
            persisted,
        }
    }

    /// Provides the store and writes it whenever the page is hidden, which may be the last chance
    /// before the system ends the app.
    pub(crate) fn provide(self) {
        let subscription = expect_context::<ForegroundContext>().subscribe(move |event| {
            if let ForegroundEvent::Hidden = event {
                self.write();
            }
        });
        self.with_state(|state| state.hidden_subscription = Some(subscription));
        provide_context(self);
    }

    /// Whether the launch found a snapshot of the workspace.
    pub(crate) const fn has_saved_data(self) -> bool {
        self.saved
    }

    /// Whether the app still shows restored data that no answer from the server has replaced.
    pub(crate) fn showing_saved_data(self) -> Signal<bool> {
        self.stale.into()
    }

    /// When the oldest entry the app shows from the saved copy was saved, while it shows any.
    pub(crate) fn saved_data_shown_since(self) -> Signal<Option<SnapshotSavedAt>> {
        let shown = self.shown;
        Memo::new(move |_| shown.with(SavedEntriesShown::oldest)).into()
    }

    /// The machine a migrated snapshot's entries name with no host.
    pub(crate) fn legacy_machine(self) -> GatewayMachine {
        self.legacy_machine.get_value()
    }

    /// Records that a box answered with current data.
    pub(crate) fn mark_fresh(self) {
        if self.stale.get_untracked() {
            self.stale.set(false);
        }
    }

    /// Records that a box answered `name`'s owner, so what it shows is no longer the saved copy.
    pub(crate) fn refreshed(self, name: SnapshotEntryName) {
        let held = self
            .shown
            .try_with_untracked(|shown| shown.hold_of(name).is_some())
            .unwrap_or_default();
        if held {
            self.shown.try_update(|shown| shown.release(name));
        }
    }

    /// Decodes the restored `name` entry, or `None` when the snapshot lacks it or it is invalid,
    /// holding it as shown from the saved copy until [`Self::refreshed`] or its owner goes.
    pub(crate) fn restore<M: prost::Message + Default>(self, name: SnapshotEntryName) -> Option<M> {
        self.restore_as(name, Some(name))
    }

    /// Decodes `legacy`, the entry a migrated snapshot keeps in place of `name`, holding it as
    /// `name`'s saved copy.
    pub(crate) fn restore_legacy<M: prost::Message + Default>(
        self,
        legacy: SnapshotEntryName,
        name: SnapshotEntryName,
    ) -> Option<M> {
        self.restore_as(legacy, Some(name))
    }

    /// Decodes the restored `name` entry, a record that dates itself, such as when a box last
    /// answered, which therefore never reads as stale saved data.
    pub(crate) fn restore_record<M: prost::Message + Default>(
        self,
        name: SnapshotEntryName,
    ) -> Option<M> {
        self.restore_as(name, None)
    }

    fn restore_as<M: prost::Message + Default>(
        self,
        name: SnapshotEntryName,
        shown_as: Option<SnapshotEntryName>,
    ) -> Option<M> {
        let (message, saved_at) = self
            .with_state(|state| {
                let entry = state.restored.get(name)?;
                let message = M::decode(entry.message.as_slice())
                    .map_err(|error| log_warning("discarding a saved snapshot entry", error))
                    .ok()?;
                Some((message, entry.saved_at))
            })
            .flatten()?;
        if let Some(shown_as) = shown_as {
            self.shown
                .try_update(|shown| shown.hold(shown_as, saved_at));
        }
        Some(message)
    }

    /// Saves `encode`'s message as the `name` entry whenever `track`'s dependencies change after
    /// they first run, until the calling owner is disposed. `encode` runs at write time and returns
    /// `None` while there is nothing current to save, which keeps the restored entry.
    pub(crate) fn follow<M: prost::Message>(
        self,
        name: SnapshotEntryName,
        track: impl Fn() + 'static,
        encode: impl Fn() -> Option<M> + 'static,
    ) {
        let id = self
            .with_state(|state| {
                let id = state.next_source_id;
                state.next_source_id += 1;
                state.sources.push(SnapshotSource {
                    id,
                    name,
                    encode: Box::new(move || encode().map(|message| message.encode_to_vec())),
                });
                id
            })
            .unwrap_or_default();
        let hold = self
            .shown
            .try_with_untracked(|shown| shown.hold_of(name))
            .flatten();
        Effect::new(move |previous: Option<()>| {
            track();
            if previous.is_some() {
                self.schedule_write();
            }
        });
        on_cleanup(move || {
            self.with_state(|state| state.sources.retain(|source| source.id != id));
            if let Some(hold) = hold {
                self.shown
                    .try_update(|shown| shown.release_hold(name, hold));
            }
        });
    }

    fn with_state<T>(self, update: impl FnOnce(&mut SnapshotState) -> T) -> Option<T> {
        self.state
            .try_with_value(|state| update(&mut state.borrow_mut()))
    }

    fn schedule_write(self) {
        let schedule = self
            .with_state(|state| {
                state.changed = true;
                !std::mem::replace(&mut state.write_scheduled, true)
            })
            .unwrap_or_default();
        if schedule {
            leptos::task::spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(SNAPSHOT_WRITE_DELAY_MS).await;
                self.write();
            });
        }
    }

    /// Writes the followed values over the kept ones, when any changed since the last write.
    fn write(self) {
        let shown = self.shown.try_get_untracked().unwrap_or_default();
        let now = SnapshotSavedAt::from_unix_ms(js_sys::Date::now().to_i64().unwrap_or_default());
        let Some(text) = self
            .with_state(|state| {
                state.write_scheduled = false;
                if !std::mem::replace(&mut state.changed, false) {
                    return None;
                }
                let now = now?;
                for source in &state.sources {
                    keep_entry(
                        &mut state.kept,
                        &state.restored,
                        &shown,
                        source.name,
                        (source.encode)(),
                        now,
                    );
                }
                encode_snapshot(&state.kept, mimux_wire::WIRE_CONTRACT, now)
            })
            .flatten()
        else {
            return;
        };
        let Some(storage) =
            local_storage().filter(|_| self.persisted.try_get_untracked() == Some(true))
        else {
            return;
        };
        let written = storage.set_item(SNAPSHOT_STORAGE_KEY, &text);
        if let Err(error) = written {
            log_warning(
                "saving the workspace snapshot failed",
                SnapshotWriteError(opaque_diagnostic(&error)),
            );
            let _ = storage.remove_item(SNAPSHOT_STORAGE_KEY);
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("browser storage refused the snapshot")]
struct SnapshotWriteError(#[source] anyhow::Error);

/// Keeps `name`'s `current` message, dated when its copy was saved while `shown` holds it as the
/// saved copy and `now` otherwise, or while its source has none, what was kept or restored of it.
fn keep_entry(
    kept: &mut SnapshotEntries,
    restored: &SnapshotEntries,
    shown: &SavedEntriesShown,
    name: SnapshotEntryName,
    current: Option<Vec<u8>>,
    now: SnapshotSavedAt,
) {
    let entry = current
        .map(|message| SnapshotEntry {
            message,
            saved_at: shown.saved_at(name).unwrap_or(now),
        })
        .or_else(|| {
            (!kept.contains(name))
                .then(|| restored.get(name).cloned())
                .flatten()
        });
    if let Some(entry) = entry {
        kept.insert(name, entry);
    }
}

/// Removes every per-origin snapshot, returning each with the origin it was saved from.
fn take_legacy_snapshots(storage: &web_sys::Storage) -> Vec<(String, String)> {
    let length = storage.length().unwrap_or_default();
    let keys = (0..length)
        .filter_map(|index| storage.key(index).ok().flatten())
        .filter(|key| {
            key.starts_with(LEGACY_SNAPSHOT_STORAGE_KEY_PREFIX)
                || key.starts_with(LEGACY_PLAIN_SNAPSHOT_STORAGE_KEY_PREFIX)
        })
        .collect::<Vec<_>>();
    keys.into_iter()
        .filter_map(|key| {
            let text = storage.get_item(&key).ok().flatten();
            let _ = storage.remove_item(&key);
            let origin = key.strip_prefix("mimux.snapshot.")?.to_owned();
            Some((origin, text?))
        })
        .collect()
}

/// Picks the per-origin snapshot saved from the first of `sources` that has one, with the
/// machine its entries name with no host.
fn choose_legacy_snapshot(
    snapshots: &[(String, String)],
    sources: &[(&str, GatewayMachine)],
) -> Option<(String, GatewayMachine)> {
    sources.iter().find_map(|(origin, machine)| {
        snapshots
            .iter()
            .find(|(saved_from, _)| saved_from == origin)
            .map(|(_, text)| (text.clone(), machine.clone()))
    })
}

/// A query's latest answer, or its previous one while a refresh fails, so a server that stops
/// answering leaves the shown data in place; the connection status reports the failure instead.
pub(crate) fn latest_answer<T: Clone, E>(
    next: Option<Result<T, E>>,
    previous: Option<&Option<Result<T, E>>>,
) -> Option<Result<T, E>> {
    match (next, previous) {
        (Some(Err(_)) | None, Some(Some(Ok(previous)))) => Some(Ok(previous.clone())),
        (next, _) => next,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::MachineName;

    use super::{
        GatewayMachine, SavedEntriesShown, SnapshotEntries, SnapshotEntry, SnapshotEntryName,
        SnapshotSavedAt, choose_legacy_snapshot, keep_entry, latest_answer,
    };

    const BRANCHES: SnapshotEntryName = SnapshotEntryName::new("git_branches");
    const USAGE: SnapshotEntryName = SnapshotEntryName::new("usage");

    fn saved_at(unix_ms: i64) -> SnapshotSavedAt {
        SnapshotSavedAt::from_unix_ms(unix_ms).unwrap()
    }

    fn entry(message: Vec<u8>, unix_ms: i64) -> SnapshotEntry {
        SnapshotEntry {
            message,
            saved_at: saved_at(unix_ms),
        }
    }

    #[test]
    fn a_source_with_nothing_current_keeps_its_last_value_then_the_restored_one() {
        let restored = SnapshotEntries::from_iter([(BRANCHES, entry(vec![1], 10))]);
        let shown = SavedEntriesShown::default();
        let mut kept = SnapshotEntries::default();
        keep_entry(&mut kept, &restored, &shown, BRANCHES, None, saved_at(50));
        assert_eq!(kept.get(BRANCHES), Some(&entry(vec![1], 10)));

        keep_entry(
            &mut kept,
            &restored,
            &shown,
            BRANCHES,
            Some(vec![2]),
            saved_at(50),
        );
        keep_entry(&mut kept, &restored, &shown, BRANCHES, None, saved_at(60));
        assert_eq!(kept.get(BRANCHES), Some(&entry(vec![2], 50)));

        let mut kept = SnapshotEntries::default();
        keep_entry(
            &mut kept,
            &SnapshotEntries::default(),
            &shown,
            BRANCHES,
            None,
            saved_at(50),
        );
        assert!(kept.is_empty());
    }

    #[test]
    fn a_value_still_shown_from_the_saved_copy_keeps_the_time_it_was_saved() {
        let restored = SnapshotEntries::from_iter([(BRANCHES, entry(vec![1], 10))]);
        let mut shown = SavedEntriesShown::default();
        shown.hold(BRANCHES, saved_at(10));
        let mut kept = SnapshotEntries::default();
        keep_entry(
            &mut kept,
            &restored,
            &shown,
            BRANCHES,
            Some(vec![1]),
            saved_at(50),
        );
        assert_eq!(kept.get(BRANCHES), Some(&entry(vec![1], 10)));

        shown.release(BRANCHES);
        keep_entry(
            &mut kept,
            &restored,
            &shown,
            BRANCHES,
            Some(vec![2]),
            saved_at(60),
        );
        assert_eq!(kept.get(BRANCHES), Some(&entry(vec![2], 60)));
    }

    #[test]
    fn the_shown_saved_data_is_as_old_as_its_oldest_entry_no_box_refreshed() {
        let mut shown = SavedEntriesShown::default();
        assert_eq!(shown.oldest(), None);
        shown.hold(BRANCHES, saved_at(10));
        shown.hold(USAGE, saved_at(30));
        assert_eq!(shown.oldest(), Some(saved_at(10)));

        assert!(shown.release(BRANCHES));
        assert!(!shown.release(BRANCHES), "a refreshed entry holds nothing");
        assert_eq!(shown.oldest(), Some(saved_at(30)));

        let gone = shown.hold_of(USAGE).unwrap();
        shown.hold(USAGE, saved_at(20));
        assert!(
            !shown.release_hold(USAGE, gone),
            "an owner that goes after its successor restored the entry leaves its hold"
        );
        let current = shown.hold_of(USAGE).unwrap();
        assert!(shown.release_hold(USAGE, current));
        assert_eq!(shown.oldest(), None);
    }

    #[test]
    fn a_migrated_snapshot_comes_from_the_box_the_app_calls_then_the_page_box() {
        let tower = GatewayMachine::new(Some(MachineName::try_new("tower".to_owned()).unwrap()));
        let gus = GatewayMachine::new(Some(MachineName::try_new("gus".to_owned()).unwrap()));
        let snapshots = vec![
            (
                "https://tower.example".to_owned(),
                "tower snapshot".to_owned(),
            ),
            ("https://gus.example".to_owned(), "gus snapshot".to_owned()),
        ];
        assert_eq!(
            choose_legacy_snapshot(
                &snapshots,
                &[
                    ("https://gus.example", gus.clone()),
                    ("https://tower.example", tower.clone())
                ]
            ),
            Some(("gus snapshot".to_owned(), gus))
        );
        assert_eq!(
            choose_legacy_snapshot(
                &snapshots,
                &[
                    ("https://rig.example", GatewayMachine::default()),
                    ("https://tower.example", tower.clone())
                ]
            ),
            Some(("tower snapshot".to_owned(), tower))
        );
        assert_eq!(
            choose_legacy_snapshot(
                &snapshots,
                &[("https://rig.example", GatewayMachine::default())]
            ),
            None
        );
    }

    #[test]
    fn a_failed_refresh_keeps_the_previous_answer_but_not_a_previous_failure() {
        let answered: Option<Result<i32, &str>> = Some(Ok(1));
        assert_eq!(
            latest_answer(Some(Err("timeout")), Some(&answered)),
            Some(Ok(1))
        );
        assert_eq!(latest_answer(None, Some(&answered)), Some(Ok(1)));
        assert_eq!(latest_answer(Some(Ok(2)), Some(&answered)), Some(Ok(2)));
        assert_eq!(
            latest_answer::<i32, _>(Some(Err("timeout")), Some(&Some(Err("refused")))),
            Some(Err("timeout"))
        );
        assert_eq!(latest_answer::<i32, &str>(None, None), None);
    }
}
