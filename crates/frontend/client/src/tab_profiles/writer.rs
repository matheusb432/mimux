use std::collections::VecDeque;

pub(super) const MUTATIONS_LEN_MAX: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Admission {
    Start,
    Queued,
    Full,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Status {
    Idle,
    Scheduled,
    InFlight,
}

pub(super) struct MutationWriter<T> {
    status: Status,
    pending: VecDeque<T>,
}

impl<T> MutationWriter<T> {
    pub(super) fn new() -> Self {
        Self {
            status: Status::Idle,
            pending: VecDeque::new(),
        }
    }

    pub(super) fn enqueue(&mut self, mutation: T) -> Admission {
        let mutations_len = self.pending.len() + usize::from(self.status == Status::InFlight);
        if mutations_len >= MUTATIONS_LEN_MAX {
            return Admission::Full;
        }

        self.pending.push_back(mutation);
        if self.status == Status::Idle {
            self.status = Status::Scheduled;
            Admission::Start
        } else {
            Admission::Queued
        }
    }

    pub(super) fn start_next(&mut self) -> Option<T> {
        if self.status != Status::Scheduled {
            return None;
        }

        let mutation = self.pending.pop_front()?;
        self.status = Status::InFlight;
        Some(mutation)
    }

    pub(super) fn complete(&mut self) -> bool {
        debug_assert_eq!(self.status, Status::InFlight);
        self.status = if self.pending.is_empty() {
            Status::Idle
        } else {
            Status::Scheduled
        };
        self.status == Status::Scheduled
    }
}

#[cfg(test)]
mod tests {
    use super::{Admission, MutationWriter};

    #[test]
    fn second_mutation_cannot_start_before_first_completion() {
        let mut writer = MutationWriter::new();

        assert_eq!(writer.enqueue("file-access"), Admission::Start);
        assert_eq!(writer.enqueue("active-profile"), Admission::Queued);
        assert_eq!(writer.start_next(), Some("file-access"));
        assert_eq!(writer.start_next(), None);

        assert!(writer.complete());
        assert_eq!(writer.start_next(), Some("active-profile"));
        assert!(!writer.complete());
    }

    #[test]
    fn pending_and_active_mutations_share_one_capacity_bound() {
        let mut writer = MutationWriter::new();

        assert_eq!(writer.enqueue(0), Admission::Start);
        assert_eq!(writer.start_next(), Some(0));
        for mutation in 1..super::MUTATIONS_LEN_MAX {
            assert_eq!(writer.enqueue(mutation), Admission::Queued);
        }

        assert_eq!(writer.enqueue(super::MUTATIONS_LEN_MAX), Admission::Full);
    }
}
