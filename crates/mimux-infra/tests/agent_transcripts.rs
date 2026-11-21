#![cfg(test)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! The transcript index through its application operations, the filesystem adapter, and the
//! SQLite cache, over synthetic transcripts in a temporary home directory.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use mimux_application::agents::{
    catch_up_agent_transcripts::{self, CatchUpAgentTranscripts, CaughtUpAgentTranscripts},
    get_agent_transcript::{self, GetAgentTranscript, GetAgentTranscriptError},
    list_agent_transcripts::{self, ListAgentTranscripts, ListAgentTranscriptsError},
    search_agent_transcripts::{self, SearchAgentTranscripts},
    transcript_files::TranscriptHomeSources,
    transcript_index_store::TranscriptIndexStore as _,
};
use mimux_infra::{
    agent_transcripts::{LocalTranscriptFiles, SqliteTranscriptIndex},
    app_db::SqliteAppDb,
};
use mimux_models::{
    agents::{
        AgentHarness, ClaudeHome,
        transcripts::{
            TranscriptFilterRequest, TranscriptSessionDetail, TranscriptSessionIdPrefix,
            TranscriptSessionRow, TranscriptSessionsPage, TranscriptTextScope, TranscriptTurnIndex,
        },
    },
    claude_usage::{ClaudeAccount, ClaudeAccountName},
};

const CLAUDE_MAIN: &str = "0b9a4c1e-1111-4000-8000-000000000001";
const CLAUDE_WORK: &str = "0b9a4c1e-2222-4000-8000-000000000002";
const CODEX_PARENT: &str = "0b9a4c1e-3333-4000-8000-000000000003";
const CODEX_CHILD: &str = "0b9a4c1e-4444-4000-8000-000000000004";

/// A temporary home directory, the index's database, and an application database for projects.
struct Harness {
    _root: tempfile::TempDir,
    home: PathBuf,
    index_path: PathBuf,
    index: SqliteTranscriptIndex,
    db: SqliteAppDb,
    pool: sqlx::SqlitePool,
}

impl Harness {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let index_path = root.path().join("state").join("agent-transcripts.sqlite");
        let index = SqliteTranscriptIndex::open(&index_path).await.unwrap();
        let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(
            &root.path().join("data"),
        ))
        .await
        .unwrap();
        Self {
            _root: root,
            home,
            index_path,
            index,
            db: SqliteAppDb::new(pool.clone()),
            pool,
        }
    }

    fn sources(&self) -> TranscriptHomeSources {
        TranscriptHomeSources {
            configured: Vec::new(),
            claude_default: Some(self.home.join(".claude")),
            codex_default: Some(self.home.join(".codex")),
            home_directory: self.home.clone(),
        }
    }

    fn write(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.home.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    async fn catch_up(&self) -> CaughtUpAgentTranscripts {
        let caught_up = self.pass(&self.sources(), u64::MAX).await;
        assert_eq!(caught_up.failed, 0, "{:?}", caught_up.failures);
        caught_up
    }

    async fn pass(
        &self,
        sources: &TranscriptHomeSources,
        bytes_max: u64,
    ) -> CaughtUpAgentTranscripts {
        catch_up_agent_transcripts::execute(
            CatchUpAgentTranscripts {
                homes: sources,
                deadline: Instant::now() + Duration::from_secs(30),
                bytes_max,
            },
            &LocalTranscriptFiles,
            &self.index,
        )
        .await
        .unwrap()
    }

    fn append(&self, relative: &str, content: &str) {
        use std::io::Write as _;

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(self.home.join(relative))
            .unwrap();
        file.write_all(content.as_bytes()).unwrap();
    }

    /// Replaces the file with another, which takes a new inode.
    fn replace(&self, relative: &str, content: &str) {
        let path = self.home.join(relative);
        let replacement = path.with_extension("new");
        std::fs::write(&replacement, content).unwrap();
        std::fs::rename(replacement, path).unwrap();
    }

    async fn offsets(&self) -> Vec<u64> {
        let mut offsets: Vec<_> = self
            .index
            .cursors()
            .await
            .unwrap()
            .into_values()
            .map(|cursor| cursor.offset)
            .collect();
        offsets.sort_unstable();
        offsets
    }

    async fn search_hits(&self, query: &str, filter: TranscriptFilterRequest) -> usize {
        search(
            self,
            query,
            TranscriptTextScope::PromptsAndAnswers,
            filter,
            10,
            None,
        )
        .await
        .unwrap()
        .hits
        .len()
    }

    async fn register_project(&self, id: &str, name: &str, directory: &str) {
        sqlx::query(
            "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
             VALUES (?1, ?2, ?3, lower(?1))",
        )
        .bind(id)
        .bind(name)
        .bind(directory)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn list(&self, filter: TranscriptFilterRequest) -> TranscriptSessionsPage {
        self.list_page(filter, 25, None).await.unwrap()
    }

    async fn list_page(
        &self,
        filter: TranscriptFilterRequest,
        page_size: usize,
        page_token: Option<mimux_models::agents::transcripts::TranscriptPageToken>,
    ) -> Result<TranscriptSessionsPage, ListAgentTranscriptsError> {
        list_agent_transcripts::execute(
            ListAgentTranscripts {
                filter,
                page_size,
                page_token,
                now: now(),
            },
            &self.index,
            &self.db,
        )
        .await
    }

    async fn get(&self, prefix: &str) -> Result<TranscriptSessionDetail, GetAgentTranscriptError> {
        get_agent_transcript::execute(
            GetAgentTranscript {
                id: TranscriptSessionIdPrefix::try_new(prefix.to_owned()).unwrap(),
                turns_from: TranscriptTurnIndex::new(0),
                turns_max: 50,
                text_chars_max: 1_000,
            },
            &self.index,
            &self.db,
        )
        .await
    }
}

fn now() -> jiff::Zoned {
    "2026-03-02T00:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .to_zoned(jiff::tz::TimeZone::UTC)
}

fn at(minute: u32) -> String {
    format!("2026-03-01T10:{minute:02}:00.000Z")
}

fn claude_record(kind: &str, minute: u32, cwd: &str, fields: &str) -> String {
    format!(
        r#"{{"type":"{kind}","timestamp":"{}","sessionId":"s","cwd":"{cwd}","gitBranch":"main","version":"2.1.0"{fields}}}"#,
        at(minute)
    ) + "\n"
}

fn claude_prompt(minute: u32, cwd: &str, text: &str) -> String {
    claude_record(
        "user",
        minute,
        cwd,
        &format!(r#","message":{{"role":"user","content":"{text}"}}"#),
    )
}

fn claude_answer(minute: u32, cwd: &str, id: &str, text: &str, output: u64) -> String {
    claude_record(
        "assistant",
        minute,
        cwd,
        &format!(
            r#","message":{{"id":"{id}","model":"claude-test","content":[{{"type":"text","text":"{text}"}}],"usage":{{"input_tokens":10,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":{output}}}}}"#
        ),
    )
}

fn codex_record(ordinal: u64, minute: u32, kind: &str, payload: &str) -> String {
    format!(
        r#"{{"timestamp":"{}","ordinal":{ordinal},"type":"{kind}","payload":{payload}}}"#,
        at(minute)
    ) + "\n"
}

fn codex_rollout(id: &str, parent: Option<&str>, cwd: &str, prompt: &str, answer: &str) -> String {
    let source = parent.map_or_else(
        || r#""cli""#.to_owned(),
        |parent| {
            format!(
                r#"{{"subagent":{{"thread_spawn":{{"parent_thread_id":"{parent}","depth":1}}}}}}"#
            )
        },
    );
    [
        codex_record(
            0,
            20,
            "session_meta",
            &format!(
                r#"{{"id":"{id}","cwd":"{cwd}","originator":"codex_cli_rs","cli_version":"0.9.0","source":{source},"git":{{"branch":"feature"}}}}"#
            ),
        ),
        codex_record(1, 21, "turn_context", r#"{"cwd":"/w","model":"gpt-test"}"#),
        codex_record(
            2,
            21,
            "event_msg",
            &format!(r#"{{"type":"user_message","message":"{prompt}","images":[]}}"#),
        ),
        codex_record(
            3,
            22,
            "event_msg",
            r#"{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":7}}}"#,
        ),
        codex_record(
            4,
            23,
            "event_msg",
            &format!(r#"{{"type":"task_complete","last_agent_message":"{answer}"}}"#),
        ),
    ]
    .concat()
}

fn claude_session(cwd: &str) -> String {
    [
        claude_prompt(0, cwd, "Configuração do servidor"),
        claude_answer(1, cwd, "msg_1", "Servidor configurado.", 5),
        claude_prompt(5, cwd, "Run the release checklist"),
        claude_answer(
            6,
            cwd,
            "msg_2",
            "Checklist done; the migration remains open.",
            3,
        ),
    ]
    .concat()
}

/// Two Claude homes, one with a subagent, a Claude home without projects, and a Codex home with
/// a named thread and the child thread it spawned.
fn write_homes(harness: &Harness) {
    harness.write(
        &format!(".claude/projects/-work-app/{CLAUDE_MAIN}.jsonl"),
        &claude_session("/work/app"),
    );
    harness.write(".claude/projects/.stignore", "*.tmp\n");
    let subagents = format!(".claude/projects/-work-app/{CLAUDE_MAIN}/subagents");
    harness.write(
        &format!("{subagents}/agent-a1.jsonl"),
        &[
            claude_prompt(2, "/work/app", "Find the failing test"),
            claude_answer(3, "/work/app", "msg_s1", "Found it.", 40),
        ]
        .concat(),
    );
    harness.write(
        &format!("{subagents}/agent-a1.meta.json"),
        r#"{"agentType":"Explore","description":"Find the bug"}"#,
    );
    harness.write(
        &format!(".claude-wrk/projects/-work-other/{CLAUDE_WORK}.jsonl"),
        &[
            claude_prompt(10, "/work/other", "Draft the quarterly notes"),
            claude_answer(11, "/work/other", "msg_w", "Drafted.", 2),
        ]
        .concat(),
    );
    harness.write(".claude-empty/settings.json", "{}");
    let day = ".codex/sessions/2026/03/01";
    harness.write(
        &format!("{day}/rollout-2026-03-01T10-20-00-{CODEX_PARENT}.jsonl"),
        &codex_rollout(
            CODEX_PARENT,
            None,
            "/work/app.worktrees/feature",
            "Ship the feature",
            "Shipped.",
        ),
    );
    harness.write(
        &format!("{day}/rollout-2026-03-01T10-21-00-{CODEX_CHILD}.jsonl"),
        &codex_rollout(
            CODEX_CHILD,
            Some(CODEX_PARENT),
            "/work/app.worktrees/feature",
            "Write the tests",
            "Tests written.",
        ),
    );
    harness.write(
        ".codex/session_index.jsonl",
        &format!(r#"{{"id":"{CODEX_PARENT}","thread_name":"Feature thread","updated_at":"2026-03-01T10:30:00Z"}}"#)
            .to_string()
            .replace('}', "}\n"),
    );
}

fn session<'a>(page: &'a TranscriptSessionsPage, id: &str) -> &'a TranscriptSessionRow {
    page.sessions
        .iter()
        .find(|row| row.id.as_ref() == id)
        .unwrap()
}

fn ids(page: &TranscriptSessionsPage) -> Vec<String> {
    page.sessions.iter().map(|row| row.id.to_string()).collect()
}

#[tokio::test]
async fn a_pass_lists_every_homes_sessions_with_their_subagents_and_projects() {
    let harness = Harness::new().await;
    harness.register_project("APP", "app", "/work/app").await;
    write_homes(&harness);
    let caught_up = harness.catch_up().await;
    assert_eq!((caught_up.files_pending, caught_up.bytes_pending), (0, 0));
    assert_eq!(caught_up.unreadable_lines, 0);

    let page = harness.list(TranscriptFilterRequest::default()).await;
    assert_eq!(ids(&page), [CODEX_PARENT, CLAUDE_WORK, CLAUDE_MAIN]);
    let main = session(&page, CLAUDE_MAIN);
    assert_eq!(main.account.name.as_ref(), "main");
    assert_eq!(main.turns, 2);
    assert_eq!(main.tokens.output.get(), 8);
    assert_eq!(main.active, Duration::from_secs(120));
    assert_eq!(main.waiting, Duration::from_secs(240));
    assert_eq!(main.subagents.subagents, 1);
    assert_eq!(main.subagents.tokens.output.get(), 40);
    let work = session(&page, CLAUDE_WORK);
    assert_eq!(
        (work.account.harness, work.account.name.as_ref()),
        (AgentHarness::ClaudeCode, "wrk")
    );
    let codex = session(&page, CODEX_PARENT);
    assert_eq!(codex.account.harness, AgentHarness::Codex);
    assert_eq!(
        codex.title.as_ref().map(AsRef::as_ref),
        Some("Feature thread")
    );
    assert_eq!(codex.model.as_ref().map(AsRef::as_ref), Some("gpt-test"));
    assert_eq!(codex.tokens.cache_read.get(), 60);
    assert_eq!(codex.subagents.subagents, 1);
    assert_eq!(codex.subagents.tokens.input.get(), 40);

    let app = harness
        .list(TranscriptFilterRequest {
            project: Some("App".to_owned()),
            ..TranscriptFilterRequest::default()
        })
        .await;
    assert_eq!(ids(&app), [CODEX_PARENT, CLAUDE_MAIN]);
    assert!(
        app.sessions
            .iter()
            .all(|row| row.project.as_ref().map(|project| project.id.as_ref()) == Some("APP"))
    );
    let codex_only = harness
        .list(TranscriptFilterRequest {
            harness: Some(AgentHarness::Codex),
            ..TranscriptFilterRequest::default()
        })
        .await;
    assert_eq!(ids(&codex_only), [CODEX_PARENT]);
    let work_only = harness
        .list(TranscriptFilterRequest {
            account: Some(ClaudeAccountName::try_new("wrk".to_owned()).unwrap()),
            ..TranscriptFilterRequest::default()
        })
        .await;
    assert_eq!(ids(&work_only), [CLAUDE_WORK]);
    let late = harness
        .list(TranscriptFilterRequest {
            since: Some("2026-03-01T10:15:00Z".to_owned()),
            ..TranscriptFilterRequest::default()
        })
        .await;
    assert_eq!(ids(&late), [CODEX_PARENT]);
    assert!(matches!(
        harness
            .list_page(
                TranscriptFilterRequest {
                    project: Some("missing".to_owned()),
                    ..TranscriptFilterRequest::default()
                },
                25,
                None
            )
            .await,
        Err(ListAgentTranscriptsError::Filter(_))
    ));
}

#[tokio::test]
async fn a_session_shows_its_turns_and_subagents_by_a_unique_id_prefix() {
    let harness = Harness::new().await;
    write_homes(&harness);
    harness.catch_up().await;
    let detail = harness.get("0b9a4c1e-1111").await.unwrap();
    assert_eq!(detail.session.id.as_ref(), CLAUDE_MAIN);
    assert_eq!(detail.turns.len(), 2);
    assert_eq!(detail.turns[0].prompt.as_ref(), "Configuração do servidor");
    assert_eq!(
        detail.turns[1].answer.as_ref().map(AsRef::as_ref),
        Some("Checklist done; the migration remains open.")
    );
    assert_eq!(detail.subagents.len(), 1);
    assert_eq!(
        detail.subagents[0].description.as_ref().map(AsRef::as_ref),
        Some("Find the bug")
    );
    assert_eq!(
        detail.subagents[0].agent_type.as_ref().map(AsRef::as_ref),
        Some("Explore")
    );
    assert!(matches!(
        harness.get("0b9a4c1e").await,
        Err(GetAgentTranscriptError::Ambiguous { .. })
    ));
    assert!(matches!(
        harness.get("ffff").await,
        Err(GetAgentTranscriptError::NotFound(_))
    ));
    assert!(matches!(
        harness.get("agent-a1").await,
        Err(GetAgentTranscriptError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_partial_line_waits_without_keeping_the_index_behind_and_pieces_equal_one_pass() {
    let content = claude_session("/work/app");
    let split = content.find("Run the release").unwrap();
    let relative = format!(".claude/projects/-work-app/{CLAUDE_MAIN}.jsonl");

    let pieces = Harness::new().await;
    pieces.write(&relative, &content[..split]);
    let first = pieces.catch_up().await;
    assert_eq!((first.files_pending, first.bytes_pending), (0, 0));
    let early = pieces.get(CLAUDE_MAIN).await.unwrap();
    assert_eq!(early.session.turns, 1);
    pieces.write(&relative, &content);
    let second = pieces.catch_up().await;
    assert_eq!((second.files_pending, second.bytes_pending), (0, 0));

    let whole = Harness::new().await;
    whole.write(&relative, &content);
    whole.catch_up().await;
    assert_eq!(
        pieces.get(CLAUDE_MAIN).await.unwrap(),
        whole.get(CLAUDE_MAIN).await.unwrap()
    );
}

#[tokio::test]
async fn a_shrunk_file_is_indexed_again_from_the_start() {
    let harness = Harness::new().await;
    let relative = format!(".claude/projects/-work-app/{CLAUDE_MAIN}.jsonl");
    harness.write(&relative, &claude_session("/work/app"));
    harness.catch_up().await;
    harness.write(&relative, &claude_prompt(30, "/work/app", "Start over"));
    harness.catch_up().await;
    let detail = harness.get(CLAUDE_MAIN).await.unwrap();
    assert_eq!(detail.turns.len(), 1);
    assert_eq!(detail.turns[0].prompt.as_ref(), "Start over");
    assert_eq!(detail.session.tokens.output.get(), 0);
    assert_eq!(
        harness
            .search_hits("release", TranscriptFilterRequest::default())
            .await,
        0
    );
}

#[tokio::test]
async fn a_file_replaced_at_its_path_is_indexed_again_whatever_its_size() {
    let harness = Harness::new().await;
    let relative = format!(".claude/projects/-work-app/{CLAUDE_MAIN}.jsonl");
    let original = claude_session("/work/app");
    harness.write(&relative, &original);
    harness.catch_up().await;
    let replacement = [
        claude_prompt(30, "/work/app", "Rotate the signing keys"),
        claude_answer(31, "/work/app", "msg_9", "Keys rotated.", 1),
        claude_prompt(40, "/work/app", "Archive the old keys please"),
        claude_answer(41, "/work/app", "msg_10", "Old keys archived.", 2),
        claude_prompt(50, "/work/app", "Confirm the rotation"),
    ]
    .concat();
    assert!(replacement.len() >= original.len());
    harness.replace(&relative, &replacement);
    harness.catch_up().await;
    let detail = harness.get(CLAUDE_MAIN).await.unwrap();
    let prompts: Vec<_> = detail
        .turns
        .iter()
        .map(|turn| turn.prompt.as_ref())
        .collect();
    assert_eq!(
        prompts,
        [
            "Rotate the signing keys",
            "Archive the old keys please",
            "Confirm the rotation"
        ]
    );
    assert_eq!(detail.session.tokens.output.get(), 3);
    let any = TranscriptFilterRequest::default;
    assert_eq!(harness.search_hits("release", any()).await, 0);
    assert_eq!(harness.search_hits("rotate", any()).await, 1);
}

#[tokio::test]
async fn a_subagent_indexed_before_its_parent_adds_to_the_parent_once_it_appears() {
    let harness = Harness::new().await;
    write_homes(&harness);
    let parent = format!(".claude/projects/-work-app/{CLAUDE_MAIN}.jsonl");
    let parent_content = std::fs::read_to_string(harness.home.join(&parent)).unwrap();
    std::fs::remove_file(harness.home.join(&parent)).unwrap();
    harness.catch_up().await;
    let without_parent = harness.list(TranscriptFilterRequest::default()).await;
    assert_eq!(ids(&without_parent), [CODEX_PARENT, CLAUDE_WORK]);

    harness.write(&parent, &parent_content);
    harness.catch_up().await;
    let page = harness.list(TranscriptFilterRequest::default()).await;
    let main = session(&page, CLAUDE_MAIN);
    assert_eq!(main.subagents.subagents, 1);
    assert_eq!(main.subagents.tokens.output.get(), 40);
}

#[tokio::test]
async fn a_codex_child_read_over_several_passes_stays_under_its_parent() {
    let harness = Harness::new().await;
    write_homes(&harness);
    let child =
        format!(".codex/sessions/2026/03/01/rollout-2026-03-01T10-21-00-{CODEX_CHILD}.jsonl");
    let content = std::fs::read_to_string(harness.home.join(&child)).unwrap();
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    for count in 1..=lines.len() {
        harness.write(&child, &lines[..count].concat());
        harness.catch_up().await;
        let page = harness.list(TranscriptFilterRequest::default()).await;
        assert_eq!(
            ids(&page),
            [CODEX_PARENT, CLAUDE_WORK, CLAUDE_MAIN],
            "{count} lines"
        );
        assert_eq!(
            session(&page, CODEX_PARENT).subagents.subagents,
            1,
            "{count} lines"
        );
    }
}

fn codex_token_count(ordinal: u64, minute: u32, input: u64, cached: u64, output: u64) -> String {
    codex_record(
        ordinal,
        minute,
        "event_msg",
        &format!(
            r#"{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"output_tokens":{output}}}}}}}"#
        ),
    )
}

#[tokio::test]
async fn a_codex_total_that_restarts_in_a_later_pass_adds_to_the_earlier_total() {
    let relative =
        format!(".codex/sessions/2026/03/01/rollout-2026-03-01T10-20-00-{CODEX_PARENT}.jsonl");
    let head = codex_rollout(CODEX_PARENT, None, "/work/app", "Ship it", "Shipped.");
    let tail = [
        codex_record(
            5,
            25,
            "event_msg",
            r#"{"type":"user_message","message":"Resume the work","images":[]}"#,
        ),
        codex_token_count(6, 26, 30, 10, 2),
        codex_token_count(7, 27, 50, 10, 4),
    ]
    .concat();

    let pieces = Harness::new().await;
    pieces.write(&relative, &head);
    pieces.catch_up().await;
    pieces.append(&relative, &tail);
    pieces.catch_up().await;
    let detail = pieces.get(CODEX_PARENT).await.unwrap();
    let tokens = detail.session.tokens;
    assert_eq!(
        (
            tokens.input.get(),
            tokens.cache_read.get(),
            tokens.output.get()
        ),
        (80, 70, 11)
    );
    assert_eq!(detail.turns[1].tokens.input.get(), 40);

    let whole = Harness::new().await;
    whole.write(&relative, &(head + &tail));
    whole.catch_up().await;
    assert_eq!(whole.get(CODEX_PARENT).await.unwrap(), detail);
}

#[tokio::test]
async fn files_gone_from_a_home_leave_the_index_and_archived_rollouts_stay() {
    let harness = Harness::new().await;
    write_homes(&harness);
    harness.catch_up().await;
    std::fs::remove_file(harness.home.join(format!(
        ".claude-wrk/projects/-work-other/{CLAUDE_WORK}.jsonl"
    )))
    .unwrap();
    let name = format!("rollout-2026-03-01T10-20-00-{CODEX_PARENT}.jsonl");
    std::fs::create_dir_all(harness.home.join(".codex/archived_sessions")).unwrap();
    std::fs::rename(
        harness.home.join(".codex/sessions/2026/03/01").join(&name),
        harness.home.join(".codex/archived_sessions").join(&name),
    )
    .unwrap();
    let caught_up = harness.catch_up().await;
    assert_eq!(caught_up.files_removed, 2);

    let page = harness.list(TranscriptFilterRequest::default()).await;
    assert_eq!(ids(&page), [CODEX_PARENT, CLAUDE_MAIN]);
    let codex = session(&page, CODEX_PARENT);
    assert_eq!(
        codex.title.as_ref().map(AsRef::as_ref),
        Some("Feature thread")
    );
    assert_eq!(codex.subagents.subagents, 1);
    let any = TranscriptFilterRequest::default;
    assert_eq!(harness.search_hits("quarterly", any()).await, 0);
    assert_eq!(harness.search_hits("\"the feature\"", any()).await, 1);
    assert_eq!(harness.index.cursors().await.unwrap().len(), 5);
}

#[tokio::test]
async fn a_renamed_account_moves_its_sessions_without_reading_them_again() {
    let harness = Harness::new().await;
    write_homes(&harness);
    harness.catch_up().await;
    let mut renamed = harness.sources();
    renamed.configured.push(ClaudeAccount {
        name: ClaudeAccountName::try_new("work".to_owned()).unwrap(),
        home: ClaudeHome::try_new(harness.home.join(".claude-wrk").display().to_string()).unwrap(),
        harness: AgentHarness::ClaudeCode,
    });
    let caught_up = harness.pass(&renamed, u64::MAX).await;
    assert_eq!((caught_up.files_moved, caught_up.bytes_read), (1, 0));

    let page = harness.list(TranscriptFilterRequest::default()).await;
    assert_eq!(session(&page, CLAUDE_WORK).account.name.as_ref(), "work");
    let work = harness
        .list(TranscriptFilterRequest {
            account: Some(ClaudeAccountName::try_new("work".to_owned()).unwrap()),
            ..TranscriptFilterRequest::default()
        })
        .await;
    assert_eq!(ids(&work), [CLAUDE_WORK]);
}

#[tokio::test]
async fn only_a_spent_budget_leaves_files_pending() {
    let harness = Harness::new().await;
    write_homes(&harness);
    let stopped = harness.pass(&harness.sources(), 1).await;
    assert!(stopped.files_pending > 0);
    assert!(stopped.bytes_pending > 0);
    let rest = harness.catch_up().await;
    assert_eq!((rest.files_pending, rest.bytes_pending), (0, 0));
    assert_eq!(
        ids(&harness.list(TranscriptFilterRequest::default()).await).len(),
        3
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_that_fails_to_read_is_reported_keeps_its_cursor_and_is_not_pending() {
    use std::os::unix::fs::PermissionsExt as _;

    let harness = Harness::new().await;
    let relative = format!(".claude/projects/-work-app/{CLAUDE_MAIN}.jsonl");
    let content = claude_session("/work/app");
    let split = content.find("Run the release").unwrap();
    let path = harness.write(&relative, &content[..split]);
    harness.catch_up().await;
    let before = harness.offsets().await;
    harness.append(&relative, &content[split..]);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&path).is_ok() {
        return;
    }
    let failed = harness.pass(&harness.sources(), u64::MAX).await;
    assert_eq!(failed.failed, 1);
    assert_eq!((failed.files_pending, failed.bytes_pending), (0, 0));
    assert_eq!(harness.offsets().await, before);

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    harness.catch_up().await;
    assert_eq!(harness.get(CLAUDE_MAIN).await.unwrap().turns.len(), 2);
}

async fn search(
    harness: &Harness,
    query: &str,
    scope: TranscriptTextScope,
    filter: TranscriptFilterRequest,
    page_size: usize,
    page_token: Option<mimux_models::agents::transcripts::TranscriptPageToken>,
) -> Result<
    mimux_models::agents::transcripts::TranscriptSearchPage,
    search_agent_transcripts::SearchAgentTranscriptsError,
> {
    search_agent_transcripts::execute(
        SearchAgentTranscripts {
            filter,
            query: query.to_owned(),
            scope,
            page_size,
            page_token,
            now: now(),
        },
        &harness.index,
        &harness.db,
    )
    .await
}

#[tokio::test]
async fn search_ignores_diacritics_keeps_to_its_texts_and_pages_within_its_request() {
    let harness = Harness::new().await;
    write_homes(&harness);
    harness.catch_up().await;
    let both = TranscriptTextScope::PromptsAndAnswers;
    let any = TranscriptFilterRequest::default;

    let hits = search(&harness, "configuracao", both, any(), 10, None)
        .await
        .unwrap();
    assert_eq!(hits.hits.len(), 1);
    assert_eq!(hits.hits[0].session.id.as_ref(), CLAUDE_MAIN);
    assert_eq!(
        hits.hits[0].prompt_snippet.as_ref().map(AsRef::as_ref),
        Some("«Configuração» do servidor")
    );
    assert_eq!(hits.hits[0].answer_snippet, None);
    let answers_only = search(
        &harness,
        "configuracao",
        TranscriptTextScope::Answers,
        any(),
        10,
        None,
    )
    .await
    .unwrap();
    assert_eq!(answers_only.hits.len(), 0);
    let prompts_only = search(
        &harness,
        "servidor",
        TranscriptTextScope::Prompts,
        any(),
        10,
        None,
    )
    .await
    .unwrap();
    assert_eq!(prompts_only.hits.len(), 1);
    assert_eq!(prompts_only.hits[0].answer_snippet, None);

    let subagent_text = search(&harness, "failing", both, any(), 10, None)
        .await
        .unwrap();
    assert_eq!(subagent_text.hits.len(), 0);
    let codex = search(
        &harness,
        "\"the feature\"",
        both,
        TranscriptFilterRequest {
            harness: Some(AgentHarness::Codex),
            ..any()
        },
        10,
        None,
    )
    .await
    .unwrap();
    assert_eq!(codex.hits.len(), 1);
    assert_eq!(codex.hits[0].session.id.as_ref(), CODEX_PARENT);

    let first = search(&harness, "the", both, any(), 1, None).await.unwrap();
    assert_eq!(first.hits.len(), 1);
    let token = first.next_page_token.clone().unwrap();
    let second = search(&harness, "the", both, any(), 1, Some(token.clone()))
        .await
        .unwrap();
    assert_eq!(second.hits.len(), 1);
    assert_ne!(
        (first.hits[0].session.id.clone(), first.hits[0].turn),
        (second.hits[0].session.id.clone(), second.hits[0].turn)
    );
    assert!(
        search(&harness, "release", both, any(), 1, Some(token.clone()))
            .await
            .is_err()
    );

    let page = harness.list_page(any(), 2, None).await.unwrap();
    assert_eq!(ids(&page), [CODEX_PARENT, CLAUDE_WORK]);
    let rest = harness
        .list_page(any(), 2, page.next_page_token.clone())
        .await
        .unwrap();
    assert_eq!(ids(&rest), [CLAUDE_MAIN]);
    assert_eq!(rest.next_page_token, None);
    assert!(matches!(
        harness
            .list_page(
                TranscriptFilterRequest {
                    harness: Some(AgentHarness::Codex),
                    ..any()
                },
                2,
                page.next_page_token
            )
            .await,
        Err(ListAgentTranscriptsError::PageToken(_))
    ));
}

#[tokio::test]
async fn search_keeps_the_turns_prompted_in_its_time_range() {
    let harness = Harness::new().await;
    write_homes(&harness);
    harness.catch_up().await;
    let any = TranscriptFilterRequest::default;
    let since = |at: &str| TranscriptFilterRequest {
        since: Some(at.to_owned()),
        ..any()
    };
    assert_eq!(
        harness
            .search_hits("configuracao", since("2026-03-01T10:03:00Z"))
            .await,
        0
    );
    assert_eq!(
        harness
            .search_hits("release", since("2026-03-01T10:03:00Z"))
            .await,
        1
    );
    let until = TranscriptFilterRequest {
        until: Some("2026-03-01T10:03:00Z".to_owned()),
        ..any()
    };
    assert_eq!(harness.search_hits("release", until.clone()).await, 0);
    assert_eq!(harness.search_hits("configuracao", until).await, 1);
}

#[tokio::test]
async fn an_index_from_another_schema_version_is_rebuilt_empty() {
    let harness = Harness::new().await;
    write_homes(&harness);
    harness.catch_up().await;
    assert!(!harness.index.cursors().await.unwrap().is_empty());
    harness.index.close().await;
    set_user_version(&harness.index_path, 99).await;
    let reopened = SqliteTranscriptIndex::open(&harness.index_path)
        .await
        .unwrap();
    assert!(reopened.cursors().await.unwrap().is_empty());
}

async fn set_user_version(path: &Path, version: i64) {
    use sqlx::Connection as _;

    let mut connection = sqlx::SqliteConnection::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "PRAGMA user_version = {version}"
    )))
    .execute(&mut connection)
    .await
    .unwrap();
    connection.close().await.unwrap();
}
