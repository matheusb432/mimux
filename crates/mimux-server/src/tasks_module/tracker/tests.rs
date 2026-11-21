use pwf_models::settings::SessionSettings;

use super::*;

#[test]
fn tiers_follow_pwfs_grades_from_low_to_highest() {
    assert_eq!(tier(1).unwrap(), TrackedTaskTier::Low);
    assert_eq!(tier(4).unwrap(), TrackedTaskTier::Highest);
    assert!(tier(0).is_err());
}

#[test]
fn a_listed_task_reads_its_date_blockers_claim_and_group() {
    let task = listed_task(pb::ListedTask {
        id: "BET-0010".into(),
        heading: "ship".into(),
        body: "Plan".into(),
        created_at: Some("2026-03-05T10:00:00Z".into()),
        effort: Some(4),
        priority: Some(1),
        blocked_by: vec!["BET-0009".into()],
        claim: Some(pb::TaskClaim {
            task_id: "BET-0010".into(),
            agent: "claude".into(),
            box_name: Some("desk".into()),
            ..pb::TaskClaim::default()
        }),
        group: Some("charts/axes".into()),
        ..pb::ListedTask::default()
    })
    .unwrap();
    assert_eq!(task.id.as_ref(), "BET-0010");
    assert_eq!(task.created_on.to_string(), "2026-03-05");
    assert_eq!(task.effort, Some(TrackedTaskTier::Highest));
    assert_eq!(task.priority, Some(TrackedTaskTier::Low));
    assert_eq!(task.blocked_by.len(), 1);
    assert!(task.claim.is_some());
    assert_eq!(task.group.unwrap().as_ref(), "charts/axes");
}

#[test]
fn a_bare_session_offers_the_worktree_snippet_and_pwfs_default_agent() {
    let options = session_options(&SessionSettings::default()).unwrap();
    assert_eq!(options.snippets[0].id.as_str(), "w");
    assert!(options.snippets[0].text.is_none());
    assert_ne!(options.agents.len(), 0);
    assert_ne!(options.efforts.len(), 0);
}
