use std::collections::HashSet;

use mimux_client::streamed_upload::UploadProgress;

use super::{
    constraints::UploadFileConstraints,
    selection::{UploadSelection, UploadSelectionError},
};
use crate::shared::ui::file_picker::FilePick;

/// A file as the browser handed it over, before validation.
pub(super) struct PickedFile<File> {
    pub(super) file: File,
    pub(super) name: String,
    /// Absent when the browser reported a size that is not an exact byte count.
    pub(super) size_bytes: Option<u64>,
}

#[derive(Clone, Debug)]
pub(super) struct UploadBatchItem<File> {
    file: File,
    selection: UploadSelection,
}

impl<File> UploadBatchItem<File> {
    pub(super) const fn file(&self) -> &File {
        &self.file
    }

    pub(super) const fn selection(&self) -> &UploadSelection {
        &self.selection
    }
}

/// Every file of one pick in the order picked, each valid against the upload constraints.
#[derive(Clone, Debug)]
pub(super) struct UploadBatch<File> {
    /// Holds at least one item.
    items: Vec<UploadBatchItem<File>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum UploadFileRejection {
    SizeUnreadable,
    Selection(UploadSelectionError),
}

/// Why a pick selected nothing, naming the offending file when several were picked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum UploadBatchRejection {
    Single(UploadFileRejection),
    Several {
        file_name: String,
        reason: UploadFileRejection,
    },
}

/// A batch's upload, one file after another, holding the paths of the files already uploaded.
#[derive(Clone, Debug)]
pub(super) struct UploadBatchRun<File> {
    batch: UploadBatch<File>,
    /// The paths of the batch's leading files, so its length is the current file's index.
    uploaded_paths: Vec<String>,
}

/// Places the current file's sent bytes within the whole batch's.
#[derive(Clone, Copy, Debug)]
pub(super) struct UploadBatchProgressScale {
    sent_bytes_before: u64,
    current_size_bytes: u64,
    total_bytes: u64,
}

impl UploadBatchProgressScale {
    pub(super) fn progress(self, current_sent_bytes: u64) -> UploadProgress {
        let sent_bytes = self
            .sent_bytes_before
            .saturating_add(current_sent_bytes.min(self.current_size_bytes));
        UploadProgress::new(sent_bytes, self.total_bytes)
    }
}

pub(super) enum UploadBatchStep<File> {
    Continue(UploadBatchRun<File>),
    Finished(UploadedPaths),
}

/// The stored paths of every file a batch uploaded, in the order picked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UploadedPaths {
    earlier: Vec<String>,
    last: String,
}

impl<File> UploadBatch<File> {
    pub(super) fn validate(
        picked: FilePick<PickedFile<File>>,
        constraints: &UploadFileConstraints,
    ) -> Result<Self, UploadBatchRejection> {
        let several = !picked.rest.is_empty();
        let validate_one = |picked: PickedFile<File>| {
            let selection = match picked.size_bytes {
                None => Err(UploadFileRejection::SizeUnreadable),
                Some(size_bytes) => {
                    UploadSelection::validate(picked.name.clone(), size_bytes, constraints)
                        .map_err(UploadFileRejection::Selection)
                }
            };
            match selection {
                Ok(selection) => Ok(UploadBatchItem {
                    file: picked.file,
                    selection,
                }),
                Err(reason) if several => Err(UploadBatchRejection::Several {
                    file_name: picked.name,
                    reason,
                }),
                Err(reason) => Err(UploadBatchRejection::Single(reason)),
            }
        };
        let items = std::iter::once(picked.first)
            .chain(picked.rest)
            .map(validate_one)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { items })
    }

    pub(super) fn items(&self) -> &[UploadBatchItem<File>] {
        &self.items
    }

    /// Numbers each repeat of a name within the pick, for a destination that refuses a name it
    /// already holds, skipping numbered names that other files of the pick already have.
    #[must_use]
    pub(super) fn number_repeated_names(self) -> Self {
        let picked_names = self
            .items
            .iter()
            .map(|item| item.selection.file_name().to_owned())
            .collect::<HashSet<_>>();
        // Each file blocks at most its picked name and one stored name, so this many numbers
        // always leave a free one.
        let number_max = u16::try_from(self.items.len().saturating_mul(2)).unwrap_or(u16::MAX);
        let mut stored_names = HashSet::new();
        let mut items = Vec::with_capacity(self.items.len());
        for mut item in self.items {
            if stored_names.contains(item.selection.file_name())
                && let Some(numbered) =
                    free_numbered_name(&item.selection, number_max, &picked_names, &stored_names)
            {
                item.selection = numbered;
            }
            stored_names.insert(item.selection.file_name().to_owned());
            items.push(item);
        }
        Self { items }
    }

    pub(super) fn file_count(&self) -> usize {
        self.items.len()
    }

    /// The batch's only file, absent when it holds several.
    pub(super) fn single(&self) -> Option<&UploadBatchItem<File>> {
        match self.items.as_slice() {
            [item] => Some(item),
            _ => None,
        }
    }

    pub(super) fn size_bytes_total(&self) -> u64 {
        sum_size_bytes(&self.items)
    }
}

fn free_numbered_name(
    selection: &UploadSelection,
    number_max: u16,
    picked_names: &HashSet<String>,
    stored_names: &HashSet<String>,
) -> Option<UploadSelection> {
    (1..=number_max)
        .filter_map(|number| selection.numbered(number).ok())
        .find(|numbered| {
            !picked_names.contains(numbered.file_name())
                && !stored_names.contains(numbered.file_name())
        })
}

fn sum_size_bytes<File>(items: &[UploadBatchItem<File>]) -> u64 {
    items
        .iter()
        .map(|item| item.selection.size_bytes())
        .fold(0, u64::saturating_add)
}

impl<File> UploadBatchRun<File> {
    pub(super) fn new(batch: UploadBatch<File>) -> Self {
        Self {
            batch,
            uploaded_paths: Vec::new(),
        }
    }

    pub(super) const fn batch(&self) -> &UploadBatch<File> {
        &self.batch
    }

    /// The file to upload next, which a failed attempt leaves current for its retry.
    pub(super) fn current(&self) -> &UploadBatchItem<File> {
        &self.batch.items[self.uploaded_paths.len()]
    }

    /// The current file's place in the batch, counted from one.
    pub(super) fn current_ordinal(&self) -> usize {
        self.uploaded_paths.len() + 1
    }

    pub(super) fn uploaded_count(&self) -> usize {
        self.uploaded_paths.len()
    }

    /// Records the current file's stored path and moves to the next file, if any is left.
    pub(super) fn record_uploaded(mut self, path: String) -> UploadBatchStep<File> {
        if self.current_ordinal() < self.batch.file_count() {
            self.uploaded_paths.push(path);
            UploadBatchStep::Continue(self)
        } else {
            UploadBatchStep::Finished(UploadedPaths::new(self.uploaded_paths, path))
        }
    }

    pub(super) fn progress_scale(&self) -> UploadBatchProgressScale {
        let uploaded_items = &self.batch.items[..self.uploaded_paths.len()];
        UploadBatchProgressScale {
            sent_bytes_before: sum_size_bytes(uploaded_items),
            current_size_bytes: self.current().selection.size_bytes(),
            total_bytes: self.batch.size_bytes_total(),
        }
    }

    /// The paths of the files uploaded so far, absent before the first.
    pub(super) fn uploaded_paths(&self) -> Option<UploadedPaths> {
        let (last, earlier) = self.uploaded_paths.split_last()?;
        Some(UploadedPaths::new(earlier.to_vec(), last.clone()))
    }
}

impl UploadedPaths {
    pub(crate) fn new(earlier: Vec<String>, last: String) -> Self {
        Self { earlier, last }
    }

    /// The only path, absent when the batch uploaded several files.
    pub(crate) fn single(&self) -> Option<&str> {
        self.earlier.is_empty().then_some(self.last.as_str())
    }

    pub(crate) fn count(&self) -> usize {
        self.earlier.len() + 1
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &str> {
        self.earlier
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.last.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use mimux_wire::pb::GetUploadFileConstraintsResponse;

    use super::*;
    use crate::shared::ui::file_picker::FilePick;

    fn constraints() -> UploadFileConstraints {
        UploadFileConstraints::try_from(GetUploadFileConstraintsResponse {
            size_bytes_max: 1024,
        })
        .unwrap()
    }

    fn picked(name: &str, size_bytes: u64) -> PickedFile<&'static str> {
        PickedFile {
            file: "browser file",
            name: name.to_owned(),
            size_bytes: Some(size_bytes),
        }
    }

    fn batch(files: &[(&str, u64)]) -> UploadBatch<&'static str> {
        let mut picked_files = files.iter().map(|(name, size)| picked(name, *size));
        let first = picked_files.next().unwrap();
        UploadBatch::validate(
            FilePick {
                first,
                rest: picked_files.collect(),
            },
            &constraints(),
        )
        .unwrap()
    }

    fn names(batch: &UploadBatch<&'static str>) -> Vec<String> {
        batch
            .items()
            .iter()
            .map(|item| item.selection().file_name().to_owned())
            .collect()
    }

    fn continued(step: UploadBatchStep<&'static str>) -> Option<UploadBatchRun<&'static str>> {
        match step {
            UploadBatchStep::Continue(run) => Some(run),
            UploadBatchStep::Finished(_) => None,
        }
    }

    fn finished(step: UploadBatchStep<&'static str>) -> Option<UploadedPaths> {
        match step {
            UploadBatchStep::Continue(_) => None,
            UploadBatchStep::Finished(paths) => Some(paths),
        }
    }

    #[test]
    fn batch_keeps_every_picked_file_in_pick_order_and_totals_their_sizes() {
        let batch = batch(&[("b.png", 10), ("a.png", 20), ("c.png", 30)]);

        assert_eq!(names(&batch), ["b.png", "a.png", "c.png"]);
        assert_eq!(batch.file_count(), 3);
        assert_eq!(batch.size_bytes_total(), 60);
        assert!(batch.single().is_none());
    }

    #[test]
    fn batch_of_one_file_is_single() {
        let batch = batch(&[("notes.md", 12)]);

        assert_eq!(
            batch.single().map(|item| item.selection().file_name()),
            Some("notes.md")
        );
    }

    #[test]
    fn batch_keeps_files_that_share_a_name() {
        let batch = batch(&[("IMG_0001.JPG", 10), ("IMG_0001.JPG", 20)]);

        assert_eq!(names(&batch), ["IMG_0001.JPG", "IMG_0001.JPG"]);
    }

    #[test]
    fn batch_rejects_a_lone_invalid_file_without_naming_it() {
        let rejection = UploadBatch::validate(
            FilePick {
                first: picked("big.mov", 1025),
                rest: Vec::new(),
            },
            &constraints(),
        )
        .unwrap_err();

        assert_eq!(
            rejection,
            UploadBatchRejection::Single(UploadFileRejection::Selection(
                UploadSelectionError::TooLarge {
                    size_bytes: 1025,
                    size_bytes_max: 1024,
                }
            )),
        );
    }

    #[test]
    fn batch_with_one_invalid_file_selects_nothing_and_names_that_file() {
        let rejection = UploadBatch::validate(
            FilePick {
                first: picked("small.png", 10),
                rest: vec![picked("big.mov", 1025), picked("other.png", 10)],
            },
            &constraints(),
        )
        .unwrap_err();

        assert_eq!(
            rejection,
            UploadBatchRejection::Several {
                file_name: "big.mov".to_owned(),
                reason: UploadFileRejection::Selection(UploadSelectionError::TooLarge {
                    size_bytes: 1025,
                    size_bytes_max: 1024,
                }),
            },
        );
    }

    #[test]
    fn batch_rejects_a_file_whose_size_the_browser_could_not_report() {
        let rejection = UploadBatch::validate(
            FilePick {
                first: picked("small.png", 10),
                rest: vec![PickedFile {
                    file: "browser file",
                    name: "odd.bin".to_owned(),
                    size_bytes: None,
                }],
            },
            &constraints(),
        )
        .unwrap_err();

        assert_eq!(
            rejection,
            UploadBatchRejection::Several {
                file_name: "odd.bin".to_owned(),
                reason: UploadFileRejection::SizeUnreadable,
            },
        );
    }

    #[test]
    fn run_uploads_files_in_order_and_finishes_with_every_path() {
        let run = UploadBatchRun::new(batch(&[("a.png", 10), ("b.png", 20)]));
        assert_eq!(run.current().selection().file_name(), "a.png");
        assert_eq!(run.current_ordinal(), 1);

        let run = continued(run.record_uploaded("/up/a.png".to_owned())).unwrap();
        assert_eq!(run.current().selection().file_name(), "b.png");
        assert_eq!(run.current_ordinal(), 2);
        assert_eq!(run.uploaded_count(), 1);

        let paths = finished(run.record_uploaded("/up/b-1.png".to_owned())).unwrap();
        assert_eq!(
            paths.iter().collect::<Vec<_>>(),
            ["/up/a.png", "/up/b-1.png"]
        );
    }

    #[test]
    fn run_continues_from_the_file_that_failed_without_the_files_before_it() {
        let run = UploadBatchRun::new(batch(&[("a.png", 10), ("b.png", 20), ("c.png", 30)]));
        let run = continued(run.record_uploaded("/up/a.png".to_owned())).unwrap();

        assert_eq!(run.current().selection().file_name(), "b.png");
        assert_eq!(
            run.uploaded_paths()
                .map(|paths| paths.iter().map(str::to_owned).collect::<Vec<_>>()),
            Some(vec!["/up/a.png".to_owned()]),
        );
    }

    #[test]
    fn run_progress_counts_finished_files_and_the_current_files_sent_bytes_over_the_total() {
        let run = UploadBatchRun::new(batch(&[("a.png", 10), ("b.png", 30), ("c.png", 60)]));
        assert_eq!(run.progress_scale().progress(5).sent_bytes(), 5);
        assert_eq!(run.progress_scale().progress(5).percent(), 5);

        let run = continued(run.record_uploaded("/up/a.png".to_owned())).unwrap();
        assert_eq!(run.progress_scale().progress(0).sent_bytes(), 10);
        assert_eq!(run.progress_scale().progress(15).percent(), 25);
        assert_eq!(
            run.progress_scale().progress(1000).sent_bytes(),
            40,
            "a file never counts more than its own size",
        );
    }

    #[test]
    fn run_has_no_uploaded_paths_before_its_first_file_lands() {
        let run = UploadBatchRun::new(batch(&[("a.png", 10), ("b.png", 20)]));

        assert_eq!(run.uploaded_paths(), None);
    }

    #[test]
    fn numbering_repeated_names_numbers_each_repeat_in_pick_order() {
        let batch = batch(&[
            ("IMG.JPG", 1),
            ("notes.md", 1),
            ("IMG.JPG", 1),
            ("IMG.JPG", 1),
        ]);

        assert_eq!(
            names(&batch.number_repeated_names()),
            ["IMG.JPG", "notes.md", "IMG (1).JPG", "IMG (2).JPG"]
        );
    }

    #[test]
    fn numbering_repeated_names_skips_a_numbered_name_another_picked_file_has() {
        let batch = batch(&[("a.png", 1), ("a.png", 1), ("a (1).png", 1)]);

        assert_eq!(
            names(&batch.number_repeated_names()),
            ["a.png", "a (2).png", "a (1).png"]
        );
    }

    #[test]
    fn numbering_repeated_names_keeps_distinct_names() {
        let batch = batch(&[("a.png", 1), ("b.png", 1)]);

        assert_eq!(names(&batch.number_repeated_names()), ["a.png", "b.png"]);
    }

    #[test]
    fn uploaded_paths_are_single_only_for_one_path() {
        assert_eq!(
            UploadedPaths::new(Vec::new(), "/up/a.png".to_owned()).single(),
            Some("/up/a.png")
        );
        let several = UploadedPaths::new(vec!["/up/a.png".to_owned()], "/up/b.png".to_owned());
        assert_eq!(several.single(), None);
        assert_eq!(several.count(), 2);
    }
}
