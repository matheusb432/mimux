use std::{
    fs,
    io::{self, BufRead as _, IsTerminal as _, Read as _},
    path::Path,
};

use mimux_models::{ProjectPath, TerminalMultiplexer, TerminalShellLifecycle};
use mimux_wire::first_run::{FILE_EXTENSION, FirstRun};

use super::require_multiplexer;
use crate::error::Error;

pub(super) fn choose(database: &Path, non_interactive: bool) -> Result<FirstRun, Error> {
    let interactive =
        cfg!(unix) && !non_interactive && io::stdin().is_terminal() && io::stdout().is_terminal();
    if !interactive && let Some(previous) = pending(database)? {
        if let Some(multiplexer) = previous.lifecycle.multiplexer() {
            require_multiplexer(multiplexer)?;
        }
        return Ok(previous);
    }
    let default = if cfg!(unix) && require_multiplexer(TerminalMultiplexer::Tmux).is_ok() {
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
    if default.multiplexer().is_some() {
        options.push("tmux");
        eprintln!(
            "Mimux shares your normal tmux server. Existing sessions appear in Mimux, \
             and Mimux sessions appear in `tmux ls`."
        );
    }
    if require_multiplexer(TerminalMultiplexer::HerdrCore).is_ok() {
        options.push("herdr-core");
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
    match ask(&format!(
        "Add \"{}\" as the first project in Default? [y/N]",
        path.to_string_lossy().escape_debug()
    ))?
    .as_str()
    {
        "y" | "yes" => ProjectPath::try_new(path)
            .map(Some)
            .map_err(|error| Error::InvalidInvocation(error.to_string())),
        "" | "n" | "no" => Ok(None),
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
