//! Dispatch options: snippets, agent and effort, reset, invalid models and prompts, recent values,
//! and saved choices pwf no longer offers.

use super::*;

#[test]
fn snippets_toggle_by_position_and_pass_in_pwfs_order() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    for position in [3, 0, 1, 2, 2] {
        fixture.run(TaskPickerCommand::ToggleSnippet(position));
    }
    let view = fixture.view();
    assert_eq!(
        view.command_line,
        ready("pwf session ALP-0012 -y -w:w,g,sub")
    );
    assert_eq!(
        view.snippets[1],
        TaskPickerSnippetChip {
            number: Some(2),
            id: snippet("g"),
            on: true,
            tooltip: Some("Commit as you go.".to_owned()),
        }
    );
    assert_eq!(
        view.snippets.iter().map(|chip| chip.on).collect::<Vec<_>>(),
        [true, true, false, true]
    );

    fixture.run(TaskPickerCommand::ToggleSnippet(4));
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint("pwf offers no snippet 5.".to_owned()))
    );
}

#[test]
fn agent_and_effort_cycle_from_pwfs_default_both_ways_and_wrap() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    let agent = |fixture: &Fixture| fixture.view().agent.label;
    assert_eq!(
        fixture.view().agent,
        TaskPickerChip {
            label: "default".to_owned(),
            tooltip: Some("pwf's default agent, claude:personal".to_owned()),
        }
    );
    let mut forward = Vec::new();
    for _ in 0..5 {
        fixture.run(TaskPickerCommand::CycleAgent { forward: true });
        forward.push(agent(&fixture));
    }
    assert_eq!(
        forward,
        [
            "claude",
            "claude:personal",
            "claude:work",
            "codex",
            "default"
        ]
    );
    fixture.run(TaskPickerCommand::CycleAgent { forward: false });
    assert_eq!(agent(&fixture), "codex");
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -a codex")
    );

    fixture.run(TaskPickerCommand::CycleEffort { forward: false });
    assert_eq!(fixture.view().effort.label, "max");
    fixture.run(TaskPickerCommand::CycleEffort { forward: true });
    assert_eq!(fixture.view().effort.label, "default");
    fixture.run(TaskPickerCommand::CycleEffort { forward: true });
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -a codex -e low")
    );
}

#[test]
fn reset_returns_every_option_to_pwfs_defaults_and_keeps_the_prompt() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleSnippet(0));
    fixture.run(TaskPickerCommand::CycleAgent { forward: true });
    fixture.run(TaskPickerCommand::CycleEffort { forward: true });
    fixture.type_text(TaskPickerField::Model, "sonnet");
    fixture.type_text(TaskPickerField::Prompt, "Start with the tests");
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -a claude -w:w -p 'Start with the tests' -m sonnet -e low")
    );

    fixture.run(TaskPickerCommand::ResetOptions);
    let view = fixture.view();
    assert_eq!(
        view.command_line,
        ready("pwf session ALP-0012 -y -p 'Start with the tests'")
    );
    assert_eq!(
        (
            view.agent.label.as_str(),
            view.effort.label.as_str(),
            view.model.text.as_str()
        ),
        ("default", "default", "")
    );
    assert!(view.snippets.iter().all(|chip| !chip.on));
}

#[test]
fn an_invalid_model_or_prompt_blocks_the_dispatch_and_says_why() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.type_text(TaskPickerField::Model, "--dangerously-skip-permissions");
    let reason = "The model is a model name, which does not start with '-'.";
    let view = fixture.view();
    assert_eq!(view.model.error.as_deref(), Some(reason));
    assert_eq!(
        view.command_line,
        TaskPickerCommandLine::Blocked(reason.to_owned())
    );
    assert_eq!(fixture.dispatch(TaskPickerTab::New), None);
    assert_eq!(fixture.notice(), Some(Notice::Failure(reason.to_owned())));

    fixture.type_text(TaskPickerField::Model, "  ");
    fixture.type_text(TaskPickerField::Prompt, "two\nlines");
    assert_eq!(fixture.dispatch(TaskPickerTab::Current), None);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Failure(
            "The prompt is text on one line, without tabs or other control characters.".to_owned()
        ))
    );
    assert_eq!(fixture.view().model.error, None, "blank leaves pwf's model");
}

#[test]
fn fields_walk_their_recent_values_and_esc_returns_to_the_search() {
    let mut fixture = Fixture::new();
    fixture.picker.restore(TaskPickerState {
        model_recents: TaskPickerRecents::new([model("sonnet"), model("opus")]),
        ..TaskPickerState::default()
    });
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Focus(TaskPickerField::Model));
    fixture.type_text(TaskPickerField::Model, "hai");
    let model_text = |fixture: &Fixture| fixture.view().model.text;
    let mut walked = Vec::new();
    for earlier in [true, true, true, false, false, false] {
        fixture.run(TaskPickerCommand::WalkRecents { earlier });
        walked.push(model_text(&fixture));
    }
    assert_eq!(walked, ["sonnet", "opus", "opus", "sonnet", "hai", "hai"]);

    let view = fixture.view();
    assert_eq!(view.focus, TaskPickerField::Model);
    assert_eq!(
        view.hints.last().map(|hint| hint.label.as_str()),
        Some("search")
    );
    fixture.run(TaskPickerCommand::Focus(TaskPickerField::Prompt));
    fixture.run(TaskPickerCommand::WalkRecents { earlier: true });
    assert_eq!(fixture.view().prompt.text, "", "the prompt has no recents");
    fixture.run(TaskPickerCommand::Focus(TaskPickerField::Search));
    assert_eq!(fixture.view().focus, TaskPickerField::Search);
    fixture.run(TaskPickerCommand::Close);
    assert!(!fixture.picker.is_shown());
}

#[test]
fn recents_keep_each_value_once_most_recent_first_up_to_their_bound() {
    let mut recents: TaskPickerRecents<u8, 3> = TaskPickerRecents::new([1, 2, 1, 3, 4]);
    assert_eq!(recents.as_slice(), [1, 2, 3]);
    recents.remember(3);
    assert_eq!(recents.as_slice(), [3, 1, 2]);
    recents.remember(9);
    assert_eq!(recents.as_slice(), [9, 3, 1]);
}

#[test]
fn saved_choices_pwf_no_longer_offers_are_dropped_once_its_options_arrive() {
    let mut fixture = Fixture::new();
    fixture.picker.restore(TaskPickerState {
        last_dispatch: TaskPickerChoices {
            snippets: vec![snippet("gone"), snippet("g")],
            agent: Some(AgentChoice {
                harness: AgentHarness::ClaudeCode,
                account: Some(account("removed")),
            }),
            effort: Some(TaskSessionEffort::High),
            model: Some(model("opus")),
        },
        ..TaskPickerState::default()
    });
    let fetch = fixture.open();
    assert_eq!(
        fixture.dispatch(TaskPickerTab::New),
        None,
        "nothing runs before pwf's options arrive"
    );
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "pwf's session options have not loaded yet.".to_owned()
        ))
    );

    let mut offered = options();
    offered
        .efforts
        .retain(|effort| *effort != TaskSessionEffort::High);
    fixture.fetched(fetch, Ok(listing()), Ok(offered));
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -w:g -m opus")
    );
    let dispatch = fixture.dispatch(TaskPickerTab::New).unwrap();
    let saved = fixture.answer(dispatch.id, TaskPickerDispatchOutcome::Started);
    assert!(matches!(
        saved,
        Some(TaskPickerRequest::Save(state))
            if state.last_dispatch.agent.is_none() && state.last_dispatch.snippets == [snippet("g")]
    ));
}
