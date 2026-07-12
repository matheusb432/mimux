//! Pure toast-list logic behind the notification overlay: append with a cap,
//! remove by id. No web APIs, so these unit-test on the host (mirrors
//! `tab_profiles/edit.rs`). The component shell owns the ids and the timers.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Success,
    Error,
    Warning,
    #[allow(dead_code)] // reserved level: no emitter uses it yet
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub level: ToastLevel,
    pub message: String,
}

/// Most toasts kept on screen at once; a burst drops the oldest so it can
/// never cover the whole viewport.
pub const MAX_TOASTS: usize = 4;

/// Appends a toast carrying `id`, then trims the oldest down to `MAX_TOASTS`.
pub fn push(list: &mut Vec<Toast>, id: u64, level: ToastLevel, message: String) {
    list.push(Toast { id, level, message });
    if list.len() > MAX_TOASTS {
        let overflow = list.len() - MAX_TOASTS;
        list.drain(0..overflow);
    }
}

/// Removes the toast with `id`; a no-op if it already expired.
pub fn dismiss(list: &mut Vec<Toast>, id: u64) {
    list.retain(|t| t.id != id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(list: &[Toast]) -> Vec<&str> {
        list.iter().map(|t| t.message.as_str()).collect()
    }

    #[test]
    fn push_appends_with_the_given_id_and_level() {
        let mut list = Vec::new();
        push(&mut list, 7, ToastLevel::Error, "boom".into());
        assert_eq!(
            list,
            vec![Toast {
                id: 7,
                level: ToastLevel::Error,
                message: "boom".into()
            }]
        );
    }

    #[test]
    fn push_caps_at_max_dropping_oldest() {
        let mut list = Vec::new();
        for i in 0..(MAX_TOASTS as u64 + 2) {
            push(&mut list, i, ToastLevel::Info, format!("m{i}"));
        }
        assert_eq!(list.len(), MAX_TOASTS);
        assert_eq!(msg(&list), vec!["m2", "m3", "m4", "m5"]);
    }

    #[test]
    fn dismiss_removes_by_id() {
        let mut list = Vec::new();
        push(&mut list, 1, ToastLevel::Info, "a".into());
        push(&mut list, 2, ToastLevel::Info, "b".into());
        dismiss(&mut list, 1);
        assert_eq!(msg(&list), vec!["b"]);
    }

    #[test]
    fn dismiss_unknown_id_is_a_noop() {
        let mut list = Vec::new();
        push(&mut list, 1, ToastLevel::Info, "a".into());
        dismiss(&mut list, 99);
        assert_eq!(msg(&list), vec!["a"]);
    }
}
