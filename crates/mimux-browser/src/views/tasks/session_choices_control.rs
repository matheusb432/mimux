//! The choices one Start makes, begun from what this browser last started, and pwf's options,
//! read again at each Start while the previous reading shows.

use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_i18n::Locale;
use mimux_models::task_session::{TaskSessionChoices, TaskSessionOptions};

use super::{
    session_choices::{
        RememberedSessionChoices, SESSION_CHOICES_STORAGE_KEY, SessionChoicesDraft,
        SessionChoicesError,
    },
    start_task::read_session_options,
};
use crate::{
    shared::grpc::module_status_message,
    views::connections::device_lock::passcode_marker::workspace_storage,
};

/// pwf's session options as the sheet last read them, which each Start shows while it reads them
/// again.
pub(super) type SessionOptionsReading = RwSignal<Option<TaskSessionOptions>>;

#[derive(Clone, Copy)]
pub(super) struct SessionChoicesControl {
    pub(super) draft: RwSignal<SessionChoicesDraft>,
    pub(super) options: SessionOptionsReading,
    pub(super) remembered: RwSignal<RememberedSessionChoices>,
    /// Counts the readings begun, so only the latest one lands.
    reading: RwSignal<u64>,
    pub(super) pending: RwSignal<bool>,
    /// Why the latest reading failed.
    pub(super) failure: RwSignal<Option<String>>,
}

impl SessionChoicesControl {
    pub(super) fn new(options: SessionOptionsReading) -> Self {
        Self {
            draft: RwSignal::new(SessionChoicesDraft::default()),
            options,
            remembered: RwSignal::new(RememberedSessionChoices::default()),
            reading: RwSignal::new(0),
            pending: RwSignal::new(false),
            failure: RwSignal::new(None),
        }
    }

    /// Begins a Start: the choices as this browser last started them, within what pwf offered at
    /// its last reading, and pwf's options read again.
    pub(super) fn begin(self, client: MimuxClient, locale: Locale) {
        let remembered = stored_session_choices();
        let mut draft = SessionChoicesDraft::from_remembered(&remembered);
        self.options.with_untracked(|options| {
            if let Some(options) = options {
                draft.retain_offered(options);
            }
        });
        self.remembered.set(remembered);
        self.draft.set(draft);
        self.failure.set(None);
        self.pending.set(true);
        let reading = self.reading.get_untracked() + 1;
        self.reading.set(reading);
        spawn_local(async move {
            let read = read_session_options(&client).await;
            if self.reading.try_get_untracked() != Some(reading) {
                return;
            }
            self.pending.try_set(false);
            match read {
                Ok(options) => {
                    self.draft
                        .try_update(|draft| draft.retain_offered(&options));
                    self.options.try_set(Some(options));
                }
                Err(status) => {
                    self.failure
                        .try_set(Some(module_status_message(locale, &status)));
                }
            }
        });
    }

    /// The choices the command passes, or why the typed ones make none.
    pub(super) fn choices(self) -> Result<TaskSessionChoices, SessionChoicesError> {
        self.draft.with(SessionChoicesDraft::choices)
    }

    /// Remembers a started session's choices in this browser, on top of what it stores now, which
    /// another tab may have changed, and also once the panel that started it has closed.
    pub(super) fn remember(self, choices: &TaskSessionChoices) {
        let mut remembered = stored_session_choices();
        remembered.remember(choices);
        if let Some(storage) = workspace_storage() {
            let _ = SESSION_CHOICES_STORAGE_KEY.write(&storage, &remembered);
        }
        self.remembered.try_set(remembered);
    }
}

fn stored_session_choices() -> RememberedSessionChoices {
    workspace_storage()
        .and_then(|storage| SESSION_CHOICES_STORAGE_KEY.read(&storage).ok().flatten())
        .unwrap_or_default()
}
