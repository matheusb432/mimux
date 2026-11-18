use std::{
    fs::OpenOptions,
    io::{self, Read as _},
    path::Path,
};

use pwf_application::ports::task_source_file::TaskSourceFileReader;

// Task records include both body and source within the 4 MiB response limit.
const SOURCE_BYTES_MAX: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalTaskSourceFileReader;

impl TaskSourceFileReader for LocalTaskSourceFileReader {
    fn read_task_source_file(&self, path: &Path) -> io::Result<String> {
        require_regular_file(&std::fs::metadata(path)?)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        let file = options.open(path)?;
        require_regular_file(&file.metadata()?)?;
        let mut body = String::new();
        file.take(SOURCE_BYTES_MAX + 1).read_to_string(&mut body)?;
        if body.len() as u64 > SOURCE_BYTES_MAX {
            return Err(source_too_large());
        }
        Ok(body)
    }
}

fn require_regular_file(metadata: &std::fs::Metadata) -> io::Result<()> {
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "task source must be a regular file",
        ));
    }
    if metadata.len() > SOURCE_BYTES_MAX {
        return Err(source_too_large());
    }
    Ok(())
}

fn source_too_large() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "task source exceeds the 1 MiB limit",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_exact_utf8_bytes_and_rejects_oversized_sources() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("task.md");
        std::fs::write(&path, "# Authored\r\n\n/é\n").unwrap();
        assert_eq!(
            LocalTaskSourceFileReader
                .read_task_source_file(&path)
                .unwrap(),
            "# Authored\r\n\n/é\n"
        );
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(SOURCE_BYTES_MAX + 1).unwrap();
        assert_eq!(
            LocalTaskSourceFileReader
                .read_task_source_file(&path)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            LocalTaskSourceFileReader
                .read_task_source_file(root.path())
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }
}
