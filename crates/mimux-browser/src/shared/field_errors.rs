//! Validation errors a form derives from its current values, keyed by the field they belong to.

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FieldErrors<Field, Error> {
    entries: Vec<(Field, Error)>,
}

impl<Field: Copy + PartialEq, Error> FieldErrors<Field, Error> {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub(crate) fn add(&mut self, field: Field, error: Error) {
        self.entries.push((field, error));
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn has(&self, field: Field) -> bool {
        self.entries.iter().any(|(entry, _)| *entry == field)
    }

    /// The field's errors in the order validation found them.
    pub(crate) fn for_field(&self, field: Field) -> impl Iterator<Item = &Error> {
        self.entries
            .iter()
            .filter(move |(entry, _)| *entry == field)
            .map(|(_, error)| error)
    }
}

impl<Field: Copy + PartialEq, Error> Default for FieldErrors<Field, Error> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_stay_with_their_field_in_validation_order() {
        let mut errors = FieldErrors::new();
        errors.add("label", "too_long");
        errors.add("icon", "invalid");
        errors.add("label", "control_character");

        assert!(!errors.is_empty());
        assert!(errors.has("icon"));
        assert!(!errors.has("text"));
        assert_eq!(
            errors.for_field("label").copied().collect::<Vec<_>>(),
            ["too_long", "control_character"]
        );
        assert!(FieldErrors::<&str, &str>::new().is_empty());
    }
}
