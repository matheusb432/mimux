use super::*;
use crate::{
    director::Fidget,
    pose::{Body, Eyes, Legs},
    report::{Activity, EndedTurn, TurnEnding, WorkKind},
};

const POSE_S: f32 = 0.1;

fn idle() -> CrowdReport {
    CrowdReport {
        activity: Activity::Idle,
        prompt_serial: 0,
        ended_turn: None,
    }
}

#[test]
fn changing_the_range_and_putting_clawd_down_keep_his_walk_inside_it() {
    let mut stage = Stage::new(Layout::new(480, 120), 7);
    for activity in [
        Activity::Idle,
        Activity::Thinking,
        Activity::Working {
            work: WorkKind::Surfing,
        },
    ] {
        let report = CrowdReport { activity, ..idle() };
        for _ in 0..180 {
            stage.advance(&report, CacheAlert::Quiet, POSE_S);
        }
        let layout = Layout::new(180, 120);
        stage.relocate(layout, -500.0);
        assert!((stage.x_px() - 60.0).abs() < f32::EPSILON);
        stage.pick_up();
        stage.carry_by((300, -40));
        stage.relocate(layout, 2000.0);
        stage.put_down();
        assert!((stage.x_px() - 120.0).abs() < f32::EPSILON);
        for _ in 0..1200 {
            stage.advance(&report, CacheAlert::Quiet, POSE_S);
            assert!((59.9..=120.1).contains(&stage.x_px()), "{}", stage.x_px());
        }
    }
}

#[test]
fn the_stage_takes_a_tick_a_pose_however_its_timing_jitters() {
    let mut stage = Stage::new(Layout::new(480, 120), 7);
    let report = CrowdReport {
        activity: Activity::Working {
            work: WorkKind::Hammering,
        },
        ..idle()
    };
    let mut nail_cycles = 0;
    let mut previous = None;
    for index in 0..100 {
        let delta_s = if index % 2 == 0 { 0.097 } else { 0.103 };
        stage.advance(&report, CacheAlert::Quiet, delta_s);
        let swing = match stage.prop() {
            Some(Prop::Hammer { swing, .. }) => Some(swing),
            _ => None,
        };
        if swing != previous && swing == Some(crate::pose::Swing::Struck) {
            nail_cycles += 1;
        }
        previous = swing;
    }

    assert_eq!(nail_cycles, 10, "a strike every ten ticks");
    stage.advance(&report, CacheAlert::Quiet, 0.03);
    let held = *stage.pose();
    stage.advance(&report, CacheAlert::Quiet, 0.0);
    assert_eq!(*stage.pose(), held);
}

/// Takes `pose_count` poses a tenth of a second apart, painting each with a badge and a cord, and
/// counts the poses whose pixels differ from the pose before.
fn paint_poses(
    stage: &mut Stage,
    report: &CrowdReport,
    cache_alert: CacheAlert,
    pose_count: u32,
) -> u32 {
    let layout = stage.layout;
    let mut canvas = Canvas::new(layout.width_px, layout.height_px);
    let mut previous = Canvas::new(layout.width_px, layout.height_px);
    let mut changes = 0;
    for _ in 0..pose_count {
        stage.advance(report, cache_alert, POSE_S);
        canvas.clear();
        stage.paint_into(&mut canvas, DoneBadge::new(2), true);
        if canvas.bytes() != previous.bytes() {
            changes += 1;
        }
        std::mem::swap(&mut canvas, &mut previous);
    }
    changes
}

#[test]
fn every_act_paints_through_its_whole_course() {
    let mut stage = Stage::new(Layout::new(480, 120), 7);
    let working = |work| Activity::Working { work };
    let activities = [
        Activity::Thinking,
        Activity::Answering,
        working(WorkKind::Typing),
        working(WorkKind::Reading),
        working(WorkKind::Studying),
        working(WorkKind::Hammering),
        working(WorkKind::Surfing),
        working(WorkKind::Delegating),
        working(WorkKind::Asking),
    ];
    let endings = [TurnEnding::Answer, TurnEnding::Aborted, TurnEnding::Error];
    for (serial, activity) in (1_u64..).zip(activities) {
        let turn = CrowdReport {
            activity,
            prompt_serial: serial,
            ended_turn: None,
        };
        assert!(paint_poses(&mut stage, &turn, CacheAlert::Quiet, 200) > 0);
        assert!(paint_poses(&mut stage, &turn, CacheAlert::Cooling, 40) > 0);
        let ended = CrowdReport {
            activity: Activity::Idle,
            prompt_serial: serial,
            ended_turn: Some(EndedTurn {
                serial,
                ending: endings[usize::try_from(serial).unwrap_or(0) % endings.len()],
            }),
        };
        paint_poses(&mut stage, &ended, CacheAlert::Quiet, 50);
    }
    for fidget in Fidget::ALL {
        stage.start_fidget(fidget);
        paint_poses(&mut stage, &idle(), CacheAlert::Quiet, 30);
    }
    stage.pick_up();
    paint_poses(&mut stage, &idle(), CacheAlert::Quiet, 20);
    stage.fall();
    paint_poses(&mut stage, &idle(), CacheAlert::Quiet, 10);
    stage.put_down();
    paint_poses(&mut stage, &idle(), CacheAlert::Quiet, 10);
    // Idling up to sleep repeats the idle poses above, so it goes unpainted; dozing off and a
    // dream's every beat are painted.
    stage.skip_to_dozing(&idle(), CacheAlert::Quiet);
    paint_poses(&mut stage, &idle(), CacheAlert::Quiet, 100);
    assert_eq!(stage.pose().legs, Legs::Tucked, "he did not sit to sleep");
}

#[test]
fn carrying_interrupts_work_and_lands_before_resuming_the_latest_report() {
    let mut stage = Stage::new(Layout::new(480, 120), 7);
    let working = CrowdReport {
        activity: Activity::Working {
            work: WorkKind::Surfing,
        },
        ..idle()
    };
    for _ in 0..10 {
        stage.advance(&working, CacheAlert::Quiet, POSE_S);
    }
    assert!(matches!(stage.prop(), Some(Prop::Surf { .. })));

    stage.pick_up();
    for _ in 0..10 {
        stage.carry_by((12, -3));
        stage.advance(&working, CacheAlert::Quiet, POSE_S);
        assert_eq!(stage.prop(), None);
    }
    let held = *stage.pose();
    assert_eq!(held.eyes, Eyes::Happy);
    assert!(held.lift >= 2 && held.blush);

    stage.fall();
    for _ in 0..5 {
        stage.advance(&working, CacheAlert::Quiet, POSE_S);
        assert_eq!(stage.pose().eyes, Eyes::Wide);
        assert!(stage.prop().is_none() && stage.head_mark.is_none());
    }
    stage.put_down();
    let mut bodies = Vec::new();
    for _ in 0..6 {
        stage.advance(&idle(), CacheAlert::Quiet, POSE_S);
        bodies.push(stage.pose().body);
        assert_eq!(stage.prop(), None);
    }
    assert!(
        bodies.contains(&Body::Squash),
        "putting him down gives him a soft landing"
    );
    for _ in 0..3 {
        stage.advance(&idle(), CacheAlert::Quiet, POSE_S);
    }
    assert!(stage.carry.is_none());
    assert_eq!(
        stage.prop(),
        None,
        "the old work must not resume over the latest report"
    );
    assert_eq!(stage.pose().lift, 0);
}

/// MUX-0384: an idle Clawd holds his pose between the few beats his idling authors, and a
/// sleeping one changes only on his slow breaths. Counted over a minute of painted poses, ten a
/// second, as the desk takes them.
#[test]
fn an_idle_and_a_sleeping_clawd_redraw_only_on_their_beats() {
    let minute = 600;
    let mut awake = Stage::new(Layout::new(480, 120), 7);
    let awake_changes = paint_poses(&mut awake, &idle(), CacheAlert::Quiet, minute);
    let mut asleep = Stage::new(Layout::new(480, 120), 7);
    asleep.skip_to_dozing(&idle(), CacheAlert::Quiet);
    paint_poses(&mut asleep, &idle(), CacheAlert::Quiet, 20);
    let asleep_changes = paint_poses(&mut asleep, &idle(), CacheAlert::Quiet, minute);

    assert!(
        awake_changes <= 120,
        "awake: {awake_changes} redraws in a minute"
    );
    assert!(
        asleep_changes <= 36,
        "asleep: {asleep_changes} redraws in a minute"
    );
}
