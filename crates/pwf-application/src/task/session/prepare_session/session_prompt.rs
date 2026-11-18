//! Composes a session's context and prompt from values already resolved, with no effects.

use std::{collections::BTreeMap, fmt::Write as _};

use pwf_models::{
    project::ProjectLanding,
    session::{PushedPrompt, SessionSnippetId},
};
use pwf_wire::task::{
    TaskAttachments, TaskFilePath,
    session::{PlannedWorktree, SessionSnippetSummary},
};

use super::PrepareSessionError;

/// Fails before any task, filesystem, or Git read when a snippet is not configured.
pub(super) fn reject_unknown_snippets(
    snippet_ids: &[SessionSnippetId],
    snippets: &BTreeMap<SessionSnippetId, PushedPrompt>,
) -> Result<(), PrepareSessionError> {
    match snippet_ids
        .iter()
        .find(|id| !id.is_worktree() && !snippets.contains_key(*id))
    {
        Some(id) => Err(PrepareSessionError::UnknownSnippet { id: id.clone() }),
        None => Ok(()),
    }
}

/// Appends selected snippets to the pushed prompt and describes what each one adds or does.
pub(super) fn compose_session_context(
    pushed_prompt: Option<&PushedPrompt>,
    snippet_ids: &[SessionSnippetId],
    snippets: &BTreeMap<SessionSnippetId, PushedPrompt>,
    worktree: Option<&PlannedWorktree>,
    landing: &ProjectLanding,
) -> Result<(Option<PushedPrompt>, Vec<SessionSnippetSummary>), PrepareSessionError> {
    let mut context = pushed_prompt.cloned();
    let mut summaries = Vec::with_capacity(snippet_ids.len());
    for id in snippet_ids {
        let (text, description) = snippet_text(id, snippets, worktree, landing)?;
        context = Some(match context {
            Some(prefix) => PushedPrompt::try_new(format!("{prefix}\n\n{text}"))
                .map_err(PrepareSessionError::SessionContext)?,
            None => text,
        });
        summaries.push(SessionSnippetSummary {
            id: id.clone(),
            description,
        });
    }
    Ok((context, summaries))
}

/// Resolves one snippet's context text and how confirmation describes it.
fn snippet_text(
    id: &SessionSnippetId,
    snippets: &BTreeMap<SessionSnippetId, PushedPrompt>,
    worktree: Option<&PlannedWorktree>,
    landing: &ProjectLanding,
) -> Result<(PushedPrompt, String), PrepareSessionError> {
    if let Some(worktree) = worktree.filter(|_| id.is_worktree()) {
        return Ok((
            worktree_context(worktree, landing)?,
            worktree_action(worktree),
        ));
    }
    let text = snippets
        .get(id)
        .ok_or_else(|| PrepareSessionError::UnknownSnippet { id: id.clone() })?;
    Ok((text.clone(), text.to_string()))
}

/// Tells the agent where the built-in `w` snippet started it and, when the project lands its
/// tasks, how to finish.
fn worktree_context(
    worktree: &PlannedWorktree,
    landing: &ProjectLanding,
) -> Result<PushedPrompt, PrepareSessionError> {
    let mut text = format!(
        "Work in the Git worktree {} on branch `{}`.",
        worktree.path.display(),
        worktree.branch
    );
    if let Some(setup) = &worktree.setup {
        let _ = write!(
            text,
            " Its setup command `{setup}` started with the session and runs in the background."
        );
    }
    if landing.is_on() {
        text.push_str(WORKTREE_LANDING);
    }
    PushedPrompt::try_new(text).map_err(PrepareSessionError::SessionContext)
}

const WORKTREE_LANDING: &str = " Once the task is verified, squash its commits into their major outcomes and land them with the `task_land` tool (or `pwf task land`), which moves main, closes the tasks with your report, and removes this worktree; end your report with its status line.";

fn worktree_action(worktree: &PlannedWorktree) -> String {
    let mut action = format!(
        "start in {} (branch {}, {})",
        worktree.path.display(),
        worktree.branch,
        if worktree.exists { "existing" } else { "new" }
    );
    if let Some(setup) = &worktree.setup {
        let _ = write!(action, ", then run `{setup}`");
    }
    action
}

/// One task's `<pwf_task>` content: where its file, plan, and documents live, in the lines
/// `task_get` shows them in, then a blank line and the file's source.
pub(super) fn task_content(
    file: &TaskFilePath,
    attachments: Option<&TaskAttachments>,
    source: &str,
) -> String {
    let state = |exists: bool| if exists { "" } else { " (not created)" };
    let mut content = format!("file: {file}\n");
    if let Some(TaskAttachments { plan, docs }) = attachments {
        let _ = writeln!(
            content,
            "plan: {}{}",
            plan.path.display(),
            state(plan.exists)
        );
        let _ = writeln!(
            content,
            "docs: {}/{}",
            docs.path.display(),
            state(docs.exists)
        );
    }
    content.push('\n');
    content.push_str(source);
    content
}

const SESSION_CONTEXT_OPEN: &str = "<pwf_session_context>\n";
const SESSION_CONTEXT_CLOSE: &str = "\n</pwf_session_context>";
const PWF_TASK_OPEN: &str = "<pwf_task>\n";
const PWF_TASK_CLOSE: &str = "</pwf_task>";

fn session_context_rendered_len(pushed_prompt: Option<&PushedPrompt>) -> usize {
    let Some(pushed_prompt) = pushed_prompt else {
        return 0;
    };

    SESSION_CONTEXT_OPEN.len() + SESSION_CONTEXT_CLOSE.len() + pushed_prompt.as_ref().len()
}

fn write_session_context(output: &mut String, pushed_prompt: Option<&PushedPrompt>) {
    let Some(pushed_prompt) = pushed_prompt else {
        return;
    };

    output.push_str(SESSION_CONTEXT_OPEN);
    output.push_str(pushed_prompt.as_ref());
    output.push_str(SESSION_CONTEXT_CLOSE);
}

pub(super) fn launch_prompt(
    task_contents: &[&str],
    pushed_prompt: Option<&PushedPrompt>,
) -> String {
    let session_context_len = session_context_rendered_len(pushed_prompt);
    let separator_len = usize::from(session_context_len > 0) * 2;
    let tasks_len = task_contents
        .iter()
        .map(|task_content| {
            PWF_TASK_OPEN.len()
                + task_content.len()
                + usize::from(!task_content.ends_with('\n'))
                + PWF_TASK_CLOSE.len()
        })
        .sum::<usize>()
        + task_contents.len().saturating_sub(1) * 2;
    let prompt_len = session_context_len + separator_len + tasks_len;
    let mut prompt = String::with_capacity(prompt_len);
    write_session_context(&mut prompt, pushed_prompt);
    if session_context_len > 0 {
        prompt.push_str("\n\n");
    }
    for (index, task_content) in task_contents.iter().enumerate() {
        if index > 0 {
            prompt.push_str("\n\n");
        }
        prompt.push_str(PWF_TASK_OPEN);
        prompt.push_str(task_content);
        if !task_content.ends_with('\n') {
            prompt.push('\n');
        }
        prompt.push_str(PWF_TASK_CLOSE);
    }
    debug_assert_eq!(prompt.len(), prompt_len);
    prompt
}

#[cfg(test)]
mod tests {
    use pwf_models::session::SessionTaskIds;

    use super::*;

    #[test]
    fn session_snippets_keep_the_combined_context_within_the_prompt_limit() {
        let id: SessionSnippetId = "g".parse().unwrap();
        let snippets = BTreeMap::from([(id.clone(), PushedPrompt::try_new("éé").unwrap())]);
        let prefix = PushedPrompt::try_new("é".repeat(1996)).unwrap();
        assert!(
            compose_session_context(
                Some(&prefix),
                std::slice::from_ref(&id),
                &snippets,
                None,
                &ProjectLanding::Off
            )
            .is_ok()
        );
        let prefix = PushedPrompt::try_new("é".repeat(1997)).unwrap();
        assert!(matches!(
            compose_session_context(Some(&prefix), &[id], &snippets, None, &ProjectLanding::Off),
            Err(PrepareSessionError::SessionContext(_))
        ));
    }

    #[test]
    fn the_built_in_worktree_snippet_describes_its_worktree_and_setup() {
        let worktree = PlannedWorktree {
            checkout: "/src/app".into(),
            path: "/src/app.app7".into(),
            branch: SessionTaskIds::try_new(["APP-0007".parse().unwrap()])
                .unwrap()
                .branch(),
            exists: false,
            setup: Some("just test".parse().unwrap()),
        };
        let user: SessionSnippetId = "g".parse().unwrap();
        let snippets =
            BTreeMap::from([(user.clone(), PushedPrompt::try_new("grill me.").unwrap())]);
        let selected = [user, "w".parse().unwrap()];
        let (context, summaries) = compose_session_context(
            None,
            &selected,
            &snippets,
            Some(&worktree),
            &ProjectLanding::Off,
        )
        .unwrap();
        assert_eq!(
            context.unwrap().as_ref(),
            "grill me.\n\nWork in the Git worktree /src/app.app7 on branch \
             `app7`. Its setup command `just test` started with the session and runs in the \
             background."
        );
        assert_eq!(
            summaries
                .iter()
                .map(|summary| (summary.id.as_ref(), summary.description.as_str()))
                .collect::<Vec<_>>(),
            [
                ("g", "grill me."),
                (
                    "w",
                    "start in /src/app.app7 (branch app7, new), then run `just test`"
                ),
            ]
        );

        let (context, _) = compose_session_context(
            None,
            &selected[1..],
            &snippets,
            Some(&worktree),
            &ProjectLanding::Builtin,
        )
        .unwrap();
        assert!(context.unwrap().as_ref().ends_with(
            "runs in the background. Once the task is verified, squash its commits into \
                 their major outcomes and land them with the `task_land` tool (or `pwf task \
                 land`), which moves main, closes the tasks with your report, and removes this \
                 worktree; end your report with its status line."
        ));
    }

    #[test]
    fn task_content_lists_the_task_file_plan_and_docs_before_the_source() {
        use pwf_wire::task::TaskAttachment;

        let attachments = TaskAttachments {
            plan: TaskAttachment {
                path: "/tasks/FOO-0001.plan.md".into(),
                exists: true,
            },
            docs: TaskAttachment {
                path: "/tasks/FOO-0001".into(),
                exists: false,
            },
        };
        let file = TaskFilePath::new("/tasks/FOO-0001.md".into());

        assert_eq!(
            task_content(
                &file,
                Some(&attachments),
                "---\nid: FOO-0001\n---\n\nBody\n"
            ),
            concat!(
                "file: /tasks/FOO-0001.md\n",
                "plan: /tasks/FOO-0001.plan.md\n",
                "docs: /tasks/FOO-0001/ (not created)\n",
                "\n",
                "---\nid: FOO-0001\n---\n\nBody\n",
            )
        );
        assert_eq!(
            task_content(&file, None, "Body"),
            "file: /tasks/FOO-0001.md\n\nBody"
        );
    }

    #[test]
    fn launch_prompt_wraps_the_task_without_rendering_an_empty_session_context() {
        assert_eq!(
            launch_prompt(&["task content"], None),
            "<pwf_task>\ntask content\n</pwf_task>"
        );
    }

    #[test]
    fn launch_prompt_orders_all_session_context_content_before_the_task() {
        let pushed_prompt = PushedPrompt::try_new("extra context").unwrap();

        assert_eq!(
            launch_prompt(&["task content"], Some(&pushed_prompt)),
            concat!(
                "<pwf_session_context>\n",
                "extra context\n",
                "</pwf_session_context>\n\n",
                "<pwf_task>\n",
                "task content\n",
                "</pwf_task>",
            )
        );
    }

    #[test]
    fn task_wrapper_preserves_an_existing_trailing_newline_without_adding_a_blank_line() {
        assert_eq!(
            launch_prompt(&["task content\n"], None),
            "<pwf_task>\ntask content\n</pwf_task>"
        );
    }

    #[test]
    fn launch_prompt_wraps_multiple_tasks_in_supplied_order_after_one_context() {
        let pushed_prompt = PushedPrompt::try_new("shared context").unwrap();

        assert_eq!(
            launch_prompt(&["task twenty-three", "task fifteen"], Some(&pushed_prompt),),
            concat!(
                "<pwf_session_context>\n",
                "shared context\n",
                "</pwf_session_context>\n\n",
                "<pwf_task>\n",
                "task twenty-three\n",
                "</pwf_task>\n\n",
                "<pwf_task>\n",
                "task fifteen\n",
                "</pwf_task>",
            )
        );
    }

    #[test]
    fn unknown_snippets_are_rejected_except_the_built_in_worktree() {
        let known: SessionSnippetId = "g".parse().unwrap();
        let snippets = BTreeMap::from([(known.clone(), PushedPrompt::try_new("text").unwrap())]);

        assert!(reject_unknown_snippets(&[known.clone(), "w".parse().unwrap()], &snippets).is_ok());
        assert!(matches!(
            reject_unknown_snippets(&[known, "missing".parse().unwrap()], &snippets),
            Err(PrepareSessionError::UnknownSnippet { id }) if id.as_ref() == "missing"
        ));
    }
}
