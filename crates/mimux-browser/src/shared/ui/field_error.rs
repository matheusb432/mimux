use leptos::prelude::*;

fn field_error_message_for_transition(
    message_current: Option<String>,
    message_previous: Option<&String>,
) -> String {
    message_current
        .or_else(|| message_previous.cloned())
        .unwrap_or_default()
}

/// Renders a stable one-line validation slot with an assertive announcement.
#[component]
pub fn FieldError(message: Signal<Option<String>>, id: Option<String>) -> impl IntoView {
    let has_error = Signal::derive(move || message.with(Option::is_some));
    let message_displayed = Memo::new(move |message_previous| {
        field_error_message_for_transition(message.get(), message_previous)
    });

    view! {
        <p id=id class="ui-field-error" class:ui-field-error-visible=move || has_error.get()>
            <span aria-hidden="true">{move || message_displayed.get()}</span>
            <span class="ui-accessible-label" role="alert" aria-atomic="true">
                {move || message.get()}
            </span>
        </p>
    }
}

#[cfg(test)]
mod tests {
    use super::field_error_message_for_transition;

    #[test]
    fn transition_retains_the_last_error_after_it_clears() {
        let message = field_error_message_for_transition(Some("Required field".to_owned()), None);

        assert_eq!(
            field_error_message_for_transition(None, Some(&message)),
            "Required field"
        );
    }
}
