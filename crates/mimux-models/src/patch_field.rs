/// Selects how one clearable resource field changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PatchField<T> {
    #[default]
    NoAction,
    Set(T),
    Clear,
}

impl<T> PatchField<T> {
    #[must_use]
    pub const fn is_unchanged(&self) -> bool {
        matches!(self, Self::NoAction)
    }

    #[must_use]
    pub const fn as_ref(&self) -> PatchField<&T> {
        match self {
            Self::NoAction => PatchField::NoAction,
            Self::Set(value) => PatchField::Set(value),
            Self::Clear => PatchField::Clear,
        }
    }

    #[must_use]
    pub fn map<U>(self, map: impl FnOnce(T) -> U) -> PatchField<U> {
        match self {
            Self::NoAction => PatchField::NoAction,
            Self::Set(value) => PatchField::Set(map(value)),
            Self::Clear => PatchField::Clear,
        }
    }

    /// Applies this update and returns the replaced or cleared value.
    pub fn apply(self, target: &mut Option<T>) -> Option<T> {
        match self {
            Self::NoAction => None,
            Self::Set(value) => target.replace(value),
            Self::Clear => target.take(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PatchField;

    #[test]
    fn applying_replaces_clears_or_preserves_the_stored_value() {
        let mut value = Some(1);
        assert_eq!(PatchField::NoAction.apply(&mut value), None);
        assert_eq!(value, Some(1));
        assert_eq!(PatchField::Set(2).apply(&mut value), Some(1));
        assert_eq!(value, Some(2));
        assert_eq!(PatchField::Clear.apply(&mut value), Some(2));
        assert_eq!(value, None);
        assert_eq!(PatchField::Clear.apply(&mut value), None);
        assert_eq!(PatchField::Set(3).apply(&mut value), None);
        assert_eq!(value, Some(3));
    }

    #[test]
    fn mapping_preserves_the_selected_operation() {
        assert_eq!(
            PatchField::Set(2).map(|value| value * 2),
            PatchField::Set(4)
        );
        assert_eq!(
            PatchField::<u8>::Clear.map(|value| value * 2),
            PatchField::Clear
        );
        assert!(PatchField::<u8>::NoAction.is_unchanged());
        assert!(!PatchField::<u8>::Clear.is_unchanged());
    }
}
