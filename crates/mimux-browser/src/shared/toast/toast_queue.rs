//! Pure, bounded toast queue operations.

/// Visual severity of a toast notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastLevel {
    Success,
    Error,
    Warning,
}

impl ToastLevel {
    /// Names the level for styling hooks and browser tests, independent of copy.
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// One queued toast notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Toast {
    pub(super) id: u64,
    pub(super) level: ToastLevel,
    pub(super) message: String,
}

/// Maximum visible toasts. New entries evict the oldest beyond this limit.
const MAX_TOASTS: usize = 4;

/// Appends a toast and trims the queue to [`MAX_TOASTS`].
pub(super) fn push(list: &mut Vec<Toast>, id: u64, level: ToastLevel, message: String) {
    list.push(Toast { id, level, message });
    if list.len() > MAX_TOASTS {
        let overflow = list.len() - MAX_TOASTS;
        list.drain(0..overflow);
    }
}

/// Removes the toast with `id`; a no-op if it already expired.
pub(super) fn dismiss(list: &mut Vec<Toast>, id: u64) {
    list.retain(|t| t.id != id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(list: &[Toast]) -> Vec<&str> {
        list.iter().map(|t| t.message.as_str()).collect()
    }

    #[test]
    fn push_discards_oldest_items_at_capacity() {
        let mut list = Vec::new();
        for i in 0..(MAX_TOASTS as u64 + 2) {
            push(&mut list, i, ToastLevel::Success, format!("m{i}"));
        }
        assert_eq!(list.len(), MAX_TOASTS);
        assert_eq!(messages(&list), vec!["m2", "m3", "m4", "m5"]);
    }
}
