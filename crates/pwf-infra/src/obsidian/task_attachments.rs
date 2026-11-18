//! Locates the plan file and documents directory kept beside a task file.

use std::path::Path;

use pwf_models::task::TaskId;
use pwf_wire::task::{TaskAttachment, TaskAttachments};

/// Reports `<ID>.plan.md` and `<ID>/` in the task file's directory, whether or not they exist.
pub(crate) fn task_attachments(task_file: &Path, id: &TaskId) -> TaskAttachments {
    let directory = task_file.parent().unwrap_or_else(|| Path::new(""));
    let plan = directory.join(format!("{id}.plan.md"));
    let docs = directory.join(id.as_ref());
    TaskAttachments {
        plan: TaskAttachment {
            exists: plan.is_file(),
            path: plan,
        },
        docs: TaskAttachment {
            exists: docs.is_dir(),
            path: docs,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_conventional_paths_and_only_existing_kinds() {
        let directory = tempfile::tempdir().unwrap();
        let id = TaskId::try_new("PWF-0218").unwrap();
        let task_file = directory.path().join("PWF-0218.md");
        let empty = task_attachments(&task_file, &id);
        assert_eq!(empty.plan.path, directory.path().join("PWF-0218.plan.md"));
        assert_eq!(empty.docs.path, directory.path().join("PWF-0218"));
        assert_eq!(empty.existing().count(), 0);

        std::fs::write(directory.path().join("PWF-0218.plan.md"), "# Plan\n").unwrap();
        std::fs::write(directory.path().join("PWF-0218"), "not a directory").unwrap();
        let attachments = task_attachments(&task_file, &id);
        assert!(attachments.plan.exists);
        assert!(!attachments.docs.exists);
    }
}
