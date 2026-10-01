use std::{collections::BTreeSet, convert::Infallible, fmt, str::FromStr};

const SEEN_GUIDED_TOURS_MAX: usize = 32;

/// Guided-tour identifiers this device has opened, stored one per line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SeenGuidedTours(BTreeSet<String>);

impl SeenGuidedTours {
    pub(super) fn contains(&self, tour_id: &str) -> bool {
        self.0.contains(tour_id)
    }

    pub(super) fn insert(&mut self, tour_id: &str) {
        self.0.insert(tour_id.to_owned());
    }
}

impl FromStr for SeenGuidedTours {
    type Err = Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(
            value
                .lines()
                .map(str::trim)
                .filter(|tour_id| !tour_id.is_empty())
                .take(SEEN_GUIDED_TOURS_MAX)
                .map(str::to_owned)
                .collect(),
        ))
    }
}

impl fmt::Display for SeenGuidedTours {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, tour_id) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            formatter.write_str(tour_id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_tours_round_trip_and_ignore_blank_lines() {
        let mut seen = "home\n\n  \n".parse::<SeenGuidedTours>().unwrap();
        seen.insert("project-workspace");

        let stored = seen.to_string();

        assert_eq!(stored, "home\nproject-workspace");
        let restored = stored.parse::<SeenGuidedTours>().unwrap();
        assert!(restored.contains("home"));
        assert!(restored.contains("project-workspace"));
        assert!(!restored.contains("files"));
    }

    #[test]
    fn oversized_storage_is_truncated_while_decoding() {
        let stored = (0..SEEN_GUIDED_TOURS_MAX + 8)
            .map(|index| format!("tour-{index:02}"))
            .collect::<Vec<_>>()
            .join("\n");

        let seen = stored.parse::<SeenGuidedTours>().unwrap();

        assert_eq!(seen.0.len(), SEEN_GUIDED_TOURS_MAX);
    }
}
