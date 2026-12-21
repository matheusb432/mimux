use std::{
    fs,
    io::{self, BufRead as _, IsTerminal as _, Read as _},
    path::Path,
};

use mimux_models::{ProjectPath, TerminalMultiplexer, TerminalShellLifecycle};
use mimux_wire::first_run::{FILE_EXTENSION, FirstRun};

use super::require_multiplexer;
use crate::error::Error;

pub(super) fn interactive(non_interactive: bool) -> bool {
    cfg!(unix) && !non_interactive && io::stdin().is_terminal() && io::stdout().is_terminal()
}

pub(super) fn choose(database: &Path, interactive: bool) -> Result<FirstRun, Error> {
    if !interactive && let Some(previous) = pending(database)? {
        if let Some(multiplexer) = previous.lifecycle.multiplexer() {
            require_multiplexer(multiplexer)?;
        }
        return Ok(previous);
    }
    let tmux = cfg!(unix) && require_multiplexer(TerminalMultiplexer::Tmux).is_ok();
    let herdr_core = interactive && require_multiplexer(TerminalMultiplexer::HerdrCore).is_ok();
    let default = if herdr_core {
        TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::HerdrCore)
    } else if tmux {
        TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux)
    } else {
        TerminalShellLifecycle::Shell
    };
    if !interactive {
        return Ok(FirstRun {
            lifecycle: default,
            directory: None,
        });
    }

    let mut options = vec!["shell"];
    if tmux {
        options.push("tmux");
        eprintln!(
            "Mimux shares your normal tmux server. Existing sessions appear in Mimux, \
             and Mimux sessions appear in `tmux ls`."
        );
    }
    if herdr_core {
        options.push("herdr-core");
        eprintln!(
            "Recommended: herdr-core lets you switch to a scratch shell, Git (gtl) or tasks (pwf) \
             in the same tab without closing your agent."
        );
    }
    eprintln!(
        "Plain shells (shell) end when Mimux stops. Agent status, attention push and \
         mimux-gui need tmux or herdr-core (hc)."
    );
    let options_text = options.join(", ");
    let answer = ask(&format!(
        "Run terminals with {options_text}? [{}]",
        default.as_str()
    ))?;
    let lifecycle = if answer.is_empty() {
        default
    } else {
        TerminalShellLifecycle::try_from(answer.as_str())
            .ok()
            .filter(|choice| options.contains(&choice.as_str()))
            .ok_or_else(|| Error::InvalidInvocation(format!("choose one of {options_text}")))?
    };
    Ok(FirstRun {
        lifecycle,
        directory: offer_directory()?,
    })
}

fn offer_directory() -> Result<Option<ProjectPath>, Error> {
    let Some(path) = std::env::current_dir()
        .ok()
        .filter(|path| path.to_str().is_some())
    else {
        eprintln!("Cannot read this directory as UTF-8. Add a project after startup.");
        return Ok(None);
    };
    if confirm(&format!(
        "Add \"{}\" as the first project in Default?",
        path.to_string_lossy().escape_debug()
    ))? {
        ProjectPath::try_new(path)
            .map(Some)
            .map_err(|error| Error::InvalidInvocation(error.to_string()))
    } else {
        Ok(None)
    }
}

#[cfg(unix)]
pub(super) fn offer_tmux_bindings() -> Result<bool, Error> {
    confirm(
        "Add Alt+w (scratch shell) and Ctrl+Q (quit Claude Code or Codex) to your shared tmux configuration?",
    )
}

fn confirm(prompt: &str) -> Result<bool, Error> {
    confirmation(&ask(&format!("{prompt} [y/N]"))?)
}

fn confirmation(answer: &str) -> Result<bool, Error> {
    match answer {
        "y" | "yes" => Ok(true),
        "" | "n" | "no" => Ok(false),
        _ => Err(Error::InvalidInvocation("answer yes or no".to_owned())),
    }
}

fn ask(prompt: &str) -> Result<String, Error> {
    eprint!("{prompt} ");
    let mut line = String::new();
    io::stdin()
        .lock()
        .take(128)
        .read_line(&mut line)
        .map_err(|error| Error::Unexpected(format!("reading the setup answer failed: {error}")))?;
    if !line.ends_with('\n') {
        return Err(Error::InvalidInvocation(
            "setup answer missing or too long".to_owned(),
        ));
    }
    Ok(line.trim().to_ascii_lowercase())
}

pub(super) fn pending(database: &Path) -> Result<Option<FirstRun>, Error> {
    let path = database.with_added_extension(FILE_EXTENSION);
    match fs::File::open(&path).and_then(FirstRun::read_from) {
        Ok(choices) => Ok(Some(choices)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Unexpected(format!(
            "reading first-run choices at {} failed: {error}",
            path.display()
        ))),
    }
}

pub(super) fn save(database: &Path, choices: &FirstRun) -> Result<(), Error> {
    let path = database.with_added_extension(FILE_EXTENSION);
    let directory = path.parent().ok_or_else(|| {
        Error::Unexpected("the Mimux database has no parent directory".to_owned())
    })?;
    let save = || -> io::Result<()> {
        fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        choices.write_to(&mut temporary)?;
        temporary.persist(&path)?;
        Ok(())
    };
    save().map_err(|error| {
        Error::Unexpected(format!(
            "saving first-run choices at {} failed: {error}",
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_tmux_configuration_requires_an_explicit_yes() {
        assert!(!confirmation("").unwrap());
        assert!(!confirmation("n").unwrap());
        assert!(confirmation("y").unwrap());
        assert!(confirmation("yes").unwrap());
        assert!(confirmation("maybe").is_err());
    }
}
