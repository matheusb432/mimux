//! Bounded semantic task ranking through the configured external provider.

mod claude;
mod openai_decisions;

use std::{sync::Arc, time::Duration};

use claude::ClaudeTaskSearchRanker;
use openai_decisions::OpenAiDecisionsTaskSearchRanker;
use pwf_application::ports::task_search::TaskSearchRanker;
use pwf_models::settings::TaskSearchBackend;

const RANK_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum RankError {
    #[error("could not run claude: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("task ranking did not answer within {} seconds", RANK_TIMEOUT.as_secs())]
    TimedOut,
    #[error("claude exited with {0}")]
    Failed(std::process::ExitStatus),
    #[error("claude answer exceeded 64 KiB")]
    AnswerTooLarge,
    #[error("claude returned no candidate IDs")]
    NoMatches,
    #[error("four semantic task searches are already in progress")]
    Busy,
    #[error("could not read the OpenAI API key file: {0}")]
    ApiKeyRead(#[source] std::io::Error),
    #[error("the OpenAI API key file is empty, exceeds 4 KiB, or contains an invalid key")]
    ApiKeyInvalid,
    #[error("OpenAI Decisions request failed: {0}")]
    Http(#[source] reqwest::Error),
    #[error("OpenAI Decisions request exceeded 1 MiB")]
    RequestTooLarge,
    #[error("OpenAI Decisions answer exceeded 512 KiB")]
    ResponseTooLarge,
    #[error("OpenAI Decisions JSON is invalid: {0}")]
    Json(#[source] serde_json::Error),
    #[error("OpenAI Decisions did not return one valid score for every candidate")]
    InvalidAnswers,
}

#[derive(Debug, Clone)]
pub struct ConfiguredTaskSearchRanker {
    claude: ClaudeTaskSearchRanker,
    decisions: OpenAiDecisionsTaskSearchRanker,
    permits: Arc<tokio::sync::Semaphore>,
}

impl Default for ConfiguredTaskSearchRanker {
    fn default() -> Self {
        Self {
            claude: ClaudeTaskSearchRanker::default(),
            decisions: OpenAiDecisionsTaskSearchRanker::default(),
            permits: Arc::new(tokio::sync::Semaphore::new(4)),
        }
    }
}

impl TaskSearchRanker for ConfiguredTaskSearchRanker {
    type Error = RankError;

    async fn rank(
        &self,
        backend: &TaskSearchBackend,
        query: &str,
        candidates: &[(&str, &str)],
        limit: usize,
    ) -> Result<Vec<String>, RankError> {
        if candidates.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let result = self
            .rank_within_bounds(backend, query, candidates, limit)
            .await;
        if let Err(error) = &result {
            let provider = match backend {
                TaskSearchBackend::Claude { .. } => "claude",
                TaskSearchBackend::OpenAiDecisions { .. } => "openai-decisions",
            };
            tracing::warn!(
                provider,
                candidates = candidates.len(),
                %error,
                "semantic task search fell back to local ranking"
            );
        }
        result
    }
}

impl ConfiguredTaskSearchRanker {
    async fn rank_within_bounds(
        &self,
        backend: &TaskSearchBackend,
        query: &str,
        candidates: &[(&str, &str)],
        limit: usize,
    ) -> Result<Vec<String>, RankError> {
        let _permit = self.permits.try_acquire().map_err(|_| RankError::Busy)?;
        tokio::time::timeout(RANK_TIMEOUT, async {
            match backend {
                TaskSearchBackend::Claude { model } => {
                    self.claude.rank(model, query, candidates, limit).await
                }
                TaskSearchBackend::OpenAiDecisions { api_key_file } => {
                    self.decisions
                        .rank(api_key_file, query, candidates, limit)
                        .await
                }
            }
        })
        .await
        .map_err(|_| RankError::TimedOut)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collects formatted events from the current thread's subscriber.
    #[derive(Clone, Default)]
    struct LogBuffer(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl LogBuffer {
        fn take(&self) -> String {
            String::from_utf8(std::mem::take(&mut *self.0.lock().unwrap())).unwrap()
        }
    }

    #[tokio::test]
    async fn empty_searches_skip_credentials_and_fallbacks_log_their_reason() {
        let logs = LogBuffer::default();
        let writer = logs.clone();
        let _subscriber = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish(),
        );
        let directory = tempfile::tempdir().unwrap();
        let backend = TaskSearchBackend::OpenAiDecisions {
            api_key_file: directory
                .path()
                .join("absent-key")
                .display()
                .to_string()
                .parse()
                .unwrap(),
        };
        let ranker = ConfiguredTaskSearchRanker::default();
        assert_eq!(
            ranker.rank(&backend, "query", &[], 5).await.unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(logs.take(), "");
        assert!(matches!(
            ranker
                .rank(&backend, "query", &[("SYN-0001", "task")], 5)
                .await,
            Err(RankError::ApiKeyRead(_))
        ));
        let logged = logs.take();
        assert!(
            logged.contains("WARN")
                && logged.contains("semantic task search fell back to local ranking")
                && logged.contains("provider=\"openai-decisions\"")
                && logged.contains("candidates=1")
                && logged.contains("could not read the OpenAI API key file"),
            "{logged}"
        );
        let _permits = ranker.permits.acquire_many(4).await.unwrap();
        assert!(matches!(
            ranker
                .rank(&backend, "query", &[("SYN-0001", "task")], 5)
                .await,
            Err(RankError::Busy)
        ));
        let logged = logs.take();
        assert!(
            logged.contains("four semantic task searches are already in progress"),
            "{logged}"
        );
    }

    #[tokio::test]
    #[ignore = "calls paid OpenAI API and optionally Claude using synthetic tasks"]
    async fn live_decisions_ranking() {
        let key_file = std::env::var("PWF_OPENAI_API_KEY_FILE").unwrap();
        let mut backends = vec![(
            "decisions",
            TaskSearchBackend::OpenAiDecisions {
                api_key_file: key_file.parse().unwrap(),
            },
        )];
        if std::env::var_os("PWF_COMPARE_CLAUDE").is_some() {
            backends.push((
                "haiku",
                TaskSearchBackend::Claude {
                    model: "claude-haiku-5-5".parse().unwrap(),
                },
            ));
        }
        let mut candidates = vec![
            (
                "SYN-0001".to_owned(),
                "Resume interrupted coding-agent sessions".to_owned(),
            ),
            (
                "SYN-0002".to_owned(),
                "Fix certificate trust for local HTTPS endpoints".to_owned(),
            ),
            (
                "SYN-0003".to_owned(),
                "Remap terminal keyboard shortcuts".to_owned(),
            ),
            (
                "SYN-0004".to_owned(),
                "Show agent execution history".to_owned(),
            ),
            (
                "SYN-0005".to_owned(),
                "notes: sort old travel photo album".to_owned(),
            ),
            ("SYN-0006".to_owned(), "docs: write setup guide".to_owned()),
            (
                "SYN-0007".to_owned(),
                "alternative launcher with cli".to_owned(),
            ),
        ];
        candidates.extend((8..=400).map(|number| {
            (
                format!("SYN-{number:04}"),
                format!("Align table columns in billing report {number}"),
            )
        }));
        let offered: Vec<_> = candidates
            .iter()
            .map(|(id, title)| (id.as_str(), title.as_str()))
            .collect();
        let ranker = ConfiguredTaskSearchRanker::default();
        for (provider, backend) in backends {
            check_live_backend(&ranker, &backend, provider, &offered).await;
        }
    }

    async fn check_live_backend(
        ranker: &ConfiguredTaskSearchRanker,
        backend: &TaskSearchBackend,
        provider: &str,
        offered: &[(&str, &str)],
    ) {
        for (query, expected) in [
            ("recover unfinished agent work", Some("SYN-0001")),
            (
                "trust development server TLS certificates",
                Some("SYN-0002"),
            ),
            ("change terminal hotkeys", Some("SYN-0003")),
            ("bake a lemon cake", None),
            ("Infallible", None),
            ("DropGuard", None),
            ("scopeguard", None),
            ("freezedetect", None),
        ] {
            let started = std::time::Instant::now();
            let result = ranker.rank(backend, query, &offered[..32], 5).await;
            let result = match result {
                Err(RankError::NoMatches) if expected.is_none() => Vec::new(),
                other => other.unwrap(),
            };
            eprintln!(
                "provider={provider} candidates=32 elapsed_ms={} query={query:?} result={result:?}",
                started.elapsed().as_millis()
            );
            assert_eq!(result.first().map(String::as_str), expected);
        }
        for trial in 1..=3 {
            let started = std::time::Instant::now();
            let result = ranker
                .rank(backend, "recover unfinished agent work", offered, 1)
                .await
                .unwrap();
            eprintln!(
                "provider={provider} candidates=400 trial={trial} elapsed_ms={} result={result:?}",
                started.elapsed().as_millis()
            );
            assert_eq!(result, ["SYN-0001"]);
        }
    }
}
