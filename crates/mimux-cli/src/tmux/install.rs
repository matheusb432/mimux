use std::{
    fs::{self, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use directories::BaseDirs;

use super::{QUIT_AGENT_BLOCK, SCRATCH_COMMAND, tmux_double_quoted};
use crate::{error::Error, process::CommandRunner};

const KEYS: [(&str, &str); 3] = [
    ("M-w", SCRATCH_COMMAND),
    ("C-q", QUIT_AGENT_BLOCK),
    ("C-Q", QUIT_AGENT_BLOCK),
];

pub(crate) fn install() -> Result<String, Error> {
    let dirs = BaseDirs::new()
        .ok_or_else(|| Error::Unavailable("cannot locate the home directory".to_owned()))?;
    let home = dirs.home_dir();
    let default = home.join(".config/tmux");
    let directory = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map_or_else(|| default.clone(), |path| path.join("tmux"));
    let config = install_files(home, &directory, &default)
        .map_err(|error| Error::Unexpected(format!("installing tmux keys failed: {error}")))?;
    let report = format!("Configured tmux keys in {}.", config.display());

    // Reload just the bindings, without re-running the user's startup commands.
    let runner = CommandRunner::new(Duration::from_secs(5));
    let server = runner
        .run("tmux", &["-N".into(), "list-sessions".into()], &[])
        .map_err(|error| Error::Unavailable(format!("{report} Checking tmux failed: {error}")))?;
    if !server.status.success() {
        return Ok(format!(
            "{report} No running tmux server found. Existing bindings take precedence on startup."
        ));
    }
    let result = runner
        .run_with_input(
            "tmux",
            &["-N".into(), "source-file".into(), "-".into()],
            &[],
            Some(bindings(true).as_bytes()),
        )
        .map_err(|error| {
            Error::Unavailable(format!("{report} Applying tmux keys failed: {error}"))
        })?;
    if !result.status.success() {
        return Err(Error::Unavailable(format!(
            "{report} Applying tmux keys failed: {}",
            result.diagnostic()
        )));
    }
    if result.stdout.trim().is_empty() {
        Ok(report)
    } else {
        Ok(format!("{report}\n{}", result.stdout.trim()))
    }
}

fn install_files(home: &Path, directory: &Path, default: &Path) -> io::Result<PathBuf> {
    let legacy = home.join(".tmux.conf");
    let config = directory.join("tmux.conf");
    let fallback = default.join("tmux.conf");
    let config = if legacy.try_exists()? {
        legacy
    } else if !config.try_exists()? && fallback.try_exists()? {
        fallback
    } else {
        config
    };
    let keys = directory.join("mimux-keys.conf");
    let path = keys
        .to_str()
        .filter(|path| !path.contains(['\r', '\n', '*', '?', '[', ']', '\\']))
        .ok_or_else(|| {
            io::Error::other(format!("unsupported tmux source path: {}", keys.display()))
        })?;
    let source = format!("source-file \"{}\"", tmux_double_quoted(path));
    let existing = match fs::read_to_string(&config) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    fs::create_dir_all(directory)?;
    let contents = bindings(false);
    match fs::File::create_new(&keys) {
        Ok(mut file) => file.write_all(contents.as_bytes())?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if fs::read_to_string(&keys)? != contents {
                return Err(io::Error::other(format!(
                    "keeping existing file {}",
                    keys.display()
                )));
            }
        }
        Err(error) => return Err(error),
    }
    if !existing.lines().any(|line| line.trim() == source) {
        let separator = if existing.is_empty() || existing.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&config)?
            .write_all(format!("{separator}{source}\n").as_bytes())?;
    }
    Ok(config)
}

fn bindings(report: bool) -> String {
    // Check in the server loading this file, including bindings from sourced configs.
    KEYS.map(|(key, command)| {
        let warning = if report {
            format!(" {{ display-message -p 'Kept existing tmux binding for {key}.' }}")
        } else {
            String::new()
        };
        format!(
            "if-shell 'tmux list-keys -T root >/dev/null && ! tmux list-keys -T root {key} >/dev/null 2>&1' {{\n  bind -n {key} {command}\n}}{warning}\n"
        )
    }).concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_takes_precedence_and_an_unrelated_keys_file_is_preserved() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let legacy = home.path().join(".tmux.conf");
        let directory = home.path().join("config/tmux");
        fs::create_dir_all(&directory)?;
        let keys = directory.join("mimux-keys.conf");
        fs::write(&legacy, "# user settings\n")?;
        fs::write(&keys, "personal keys")?;
        assert!(install_files(home.path(), &directory, &directory).is_err());
        assert_eq!(fs::read_to_string(&keys)?, "personal keys");
        assert_eq!(fs::read_to_string(&legacy)?, "# user settings\n");
        fs::remove_file(&keys)?;
        assert_eq!(install_files(home.path(), &directory, &directory)?, legacy);
        assert!(fs::read_to_string(legacy)?.starts_with("# user settings\nsource-file "));
        Ok(())
    }
}
