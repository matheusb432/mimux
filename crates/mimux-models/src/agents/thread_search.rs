use thiserror::Error;

pub const AGENT_THREAD_SEARCH_CHARS_MAX: usize = 128;
pub const AGENT_THREAD_SEARCH_WORDS_MAX: usize = 8;

/// Words to find in closed threads: each must appear, ignoring ASCII case, in the thread's
/// session name, title, project name, owner host, or a linked task.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentThreadSearch(Vec<String>);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentThreadSearchError {
    #[error("searches are at most {AGENT_THREAD_SEARCH_CHARS_MAX} characters")]
    TooLong,
    #[error("searches have at most {AGENT_THREAD_SEARCH_WORDS_MAX} words")]
    TooManyWords,
}

impl AgentThreadSearch {
    /// Reads whitespace-separated words, or `None` when the text has none.
    pub fn parse(text: &str) -> Result<Option<Self>, AgentThreadSearchError> {
        if text.chars().count() > AGENT_THREAD_SEARCH_CHARS_MAX {
            return Err(AgentThreadSearchError::TooLong);
        }
        let words: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
        match words.len() {
            0 => Ok(None),
            count if count > AGENT_THREAD_SEARCH_WORDS_MAX => {
                Err(AgentThreadSearchError::TooManyWords)
            }
            _ => Ok(Some(Self(words))),
        }
    }

    #[must_use]
    pub fn words(&self) -> &[String] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_split_on_whitespace_and_blank_text_searches_nothing() {
        assert_eq!(
            AgentThreadSearch::parse("  mimux\tMUX-0464 ")
                .unwrap()
                .unwrap()
                .words(),
            ["mimux", "MUX-0464"]
        );
        assert_eq!(AgentThreadSearch::parse(" \n ").unwrap(), None);
    }

    #[test]
    fn long_or_crowded_searches_are_refused() {
        assert_eq!(
            AgentThreadSearch::parse(&"a".repeat(AGENT_THREAD_SEARCH_CHARS_MAX + 1)),
            Err(AgentThreadSearchError::TooLong)
        );
        let crowded = ["w"; AGENT_THREAD_SEARCH_WORDS_MAX + 1].join(" ");
        assert_eq!(
            AgentThreadSearch::parse(&crowded),
            Err(AgentThreadSearchError::TooManyWords)
        );
    }
}
