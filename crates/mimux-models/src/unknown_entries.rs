/// Whether a value a client read from a server left out entries of kinds this build does not
/// know, such as a widget a newer server added. A client can show such a value, but saving it
/// back would delete what it left out.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum UnknownEntries {
    #[default]
    Absent,
    LeftOut,
}

impl UnknownEntries {
    #[must_use]
    pub const fn allows_saving(self) -> bool {
        matches!(self, Self::Absent)
    }

    /// `LeftOut` when either value left entries out.
    #[must_use]
    pub const fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Absent, Self::Absent) => Self::Absent,
            _ => Self::LeftOut,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_value_that_left_nothing_out_can_be_saved_back() {
        assert!(UnknownEntries::Absent.allows_saving());
        assert!(!UnknownEntries::LeftOut.allows_saving());
        assert!(
            !UnknownEntries::Absent
                .or(UnknownEntries::LeftOut)
                .allows_saving()
        );
        assert!(
            UnknownEntries::Absent
                .or(UnknownEntries::Absent)
                .allows_saving()
        );
    }
}
