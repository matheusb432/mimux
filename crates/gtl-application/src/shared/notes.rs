#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLevel {
    Info,
    Warn,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub level: NoteLevel,
    pub text: String,
}

impl Note {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            level: NoteLevel::Info,
            text: text.into(),
        }
    }

    pub fn warn(text: impl Into<String>) -> Self {
        Self {
            level: NoteLevel::Warn,
            text: text.into(),
        }
    }

    /// Names the command that reported the note, as command-line output does.
    #[must_use]
    pub fn labelled(self, label: &str) -> Self {
        Self {
            text: format!("{label}: {}", self.text),
            ..self
        }
    }
}
