/// Selects an update to a field that cannot be cleared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SetField<T> {
    #[default]
    NoAction,
    Set(T),
}

impl<T> SetField<T> {
    #[must_use]
    pub const fn is_unchanged(&self) -> bool {
        matches!(self, Self::NoAction)
    }

    #[must_use]
    pub const fn as_ref(&self) -> SetField<&T> {
        match self {
            Self::NoAction => SetField::NoAction,
            Self::Set(value) => SetField::Set(value),
        }
    }

    #[must_use]
    pub fn map<U>(self, map: impl FnOnce(T) -> U) -> SetField<U> {
        match self {
            Self::NoAction => SetField::NoAction,
            Self::Set(value) => SetField::Set(map(value)),
        }
    }

    pub fn apply(self, target: &mut T) {
        if let Self::Set(value) = self {
            *target = value;
        }
    }

    /// Encodes no action as absence and replacement as presence.
    #[must_use]
    pub fn into_option(self) -> Option<T> {
        match self {
            Self::NoAction => None,
            Self::Set(value) => Some(value),
        }
    }
}

impl<T: PartialEq> SetField<T> {
    /// Selects `value` only when it differs from the value currently stored.
    #[must_use]
    pub fn edit(current: &T, value: T) -> Self {
        if value == *current {
            Self::NoAction
        } else {
            Self::Set(value)
        }
    }
}

/// Interprets absence as no action and presence as replacement.
impl<T> From<Option<T>> for SetField<T> {
    fn from(value: Option<T>) -> Self {
        match value {
            None => Self::NoAction,
            Some(value) => Self::Set(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SetField;

    #[test]
    fn omission_preserves_the_value_and_replacement_moves_its_allocation() {
        let mut title = String::from("original title");
        let original_allocation = title.as_ptr();
        SetField::from(None).apply(&mut title);
        assert_eq!(title, "original title");
        assert_eq!(title.as_ptr(), original_allocation);

        let replacement = String::from("updated title");
        let replacement_allocation = replacement.as_ptr();
        SetField::from(Some(replacement)).apply(&mut title);
        assert_eq!(title, "updated title");
        assert_eq!(title.as_ptr(), replacement_allocation);
    }

    #[test]
    fn editing_selects_only_values_that_differ_from_the_current_one() {
        assert_eq!(SetField::edit(&"same", "same"), SetField::NoAction);
        assert_eq!(SetField::edit(&"old", "new"), SetField::Set("new"));
        assert_eq!(SetField::Set(3).into_option(), Some(3));
        assert_eq!(SetField::<u8>::NoAction.into_option(), None);
    }
}
