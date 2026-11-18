#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Forward,
    Backward,
}

impl Direction {
    pub const fn step(self, value: usize, amount: usize) -> usize {
        match self {
            Self::Forward => value.saturating_add(amount),
            Self::Backward => value.saturating_sub(amount),
        }
    }
}
