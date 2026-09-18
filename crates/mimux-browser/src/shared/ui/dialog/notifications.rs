use leptos::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct DialogNotifications {
    pub active: RwSignal<Vec<usize>>,
    next_id: RwSignal<usize>,
    pub content: StoredValue<ViewFn>,
}

#[component]
pub(super) fn DialogNotificationLayer(
    notifications: Option<(DialogNotifications, usize)>,
) -> impl IntoView {
    view! {
        <Show when=move || {
            notifications
                .is_some_and(|(notifications, id)| {
                    notifications.active.with(|active| active.last() == Some(&id))
                })
        }>
            {move || {
                notifications.map(|(notifications, _)| notifications.content.get_value().run())
            }}
        </Show>
    }
}

impl DialogNotifications {
    pub fn allocate(self) -> usize {
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        id
    }

    pub fn activate(self, id: usize) {
        self.active.update(|active| {
            active.retain(|current| current != &id);
            active.push(id);
        });
    }

    pub fn deactivate(self, id: usize) {
        self.active
            .try_update(|active| active.retain(|current| *current != id));
    }
}

/// Keeps notifications inside the active modal's interactive and accessible layer.
#[component]
pub fn DialogNotificationProvider(content: ViewFn, children: Children) -> impl IntoView {
    let notifications = DialogNotifications {
        active: RwSignal::new(Vec::new()),
        next_id: RwSignal::new(0),
        content: StoredValue::new(content),
    };
    provide_context(notifications);
    view! {
        {children()}
        <Show when=move || {
            notifications.active.with(Vec::is_empty)
        }>{move || notifications.content.get_value().run()}</Show>
    }
}
