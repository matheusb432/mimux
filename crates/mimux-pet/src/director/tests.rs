use super::*;
use crate::{
    marks::{Glyph, HOURGLASS_STEP_LAST},
    pose::{Cover, Lid, Page},
    report::EndedTurn,
};

const STAGE_WIDTH: i32 = 72;

fn quiet() -> CrowdReport {
    CrowdReport {
        activity: Activity::Idle,
        prompt_serial: 0,
        ended_turn: None,
    }
}

fn reporting(activity: Activity) -> CrowdReport {
    CrowdReport {
        activity,
        ..quiet()
    }
}

/// Each tick's direction over `tick_count` ticks of `report`, and the marks left.
fn perform(
    director: &mut Director,
    report: &CrowdReport,
    cache_alert: CacheAlert,
    tick_count: usize,
) -> (Vec<Direction>, Marks) {
    let mut marks = Marks::default();
    let directions = (0..tick_count)
        .map(|_| {
            marks.step();
            director.direct(report, cache_alert, &mut marks)
        })
        .collect();
    (directions, marks)
}

fn head_glyph(direction: &Direction) -> Option<Glyph> {
    direction.head_mark.map(|mark| mark.glyph)
}

fn laptop(direction: &Direction) -> Option<(Lid, Option<u8>)> {
    match direction.prop {
        Some(Prop::Laptop { lid, lit_key, .. }) => Some((lid, lit_key)),
        _ => None,
    }
}

fn count_shown(marks: &Marks, glyphs: &[Glyph]) -> usize {
    marks
        .shown()
        .filter(|mark| glyphs.contains(&mark.glyph))
        .count()
}

#[test]
fn typing_sets_a_laptop_down_beside_him_and_types_for_as_long_as_the_command_runs() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let (setup, _) = perform(&mut director, &reporting(TYPING), CacheAlert::Quiet, 30);
    let (typing, _) = perform(&mut director, &reporting(TYPING), CacheAlert::Quiet, 600);

    assert!(
        setup
            .iter()
            .any(|direction| matches!(direction.prop, Some(Prop::LaptopInHand { .. })))
    );
    assert!(
        typing
            .iter()
            .all(|direction| laptop(direction).is_some_and(|(lid, _)| lid == Lid::Open))
    );
    for window in typing.chunks(90) {
        assert!(
            window
                .iter()
                .any(|direction| laptop(direction).is_some_and(|(_, lit)| lit.is_some()))
        );
    }
}

#[test]
fn he_ponders_at_the_laptop_between_commands_and_types_on_without_setting_up_again() {
    let mut director = Director::new(1, STAGE_WIDTH);
    perform(&mut director, &reporting(TYPING), CacheAlert::Quiet, 30);

    let (pondering, _) = perform(
        &mut director,
        &reporting(Activity::Thinking),
        CacheAlert::Quiet,
        90,
    );
    let (resumed, _) = perform(&mut director, &reporting(TYPING), CacheAlert::Quiet, 90);

    assert!(
        pondering
            .iter()
            .all(|direction| laptop(direction) == Some((Lid::Open, None)))
    );
    assert!(
        pondering
            .iter()
            .all(|direction| matches!(head_glyph(direction), Some(Glyph::Ellipsis { .. })))
    );
    assert!(resumed.iter().all(|direction| laptop(direction).is_some()));
    assert!(
        resumed
            .iter()
            .any(|direction| laptop(direction).is_some_and(|(_, lit)| lit.is_some()))
    );
}

#[test]
fn a_fresh_report_does_not_replay_the_cues_it_already_carries() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let report = CrowdReport {
        prompt_serial: 4,
        ended_turn: Some(EndedTurn {
            serial: 2,
            ending: TurnEnding::Answer,
        }),
        ..quiet()
    };

    perform(&mut director, &report, CacheAlert::Quiet, 1);

    assert_eq!(director.reaction, None);
}

#[test]
fn a_new_prompt_makes_him_leap_under_an_exclamation_mark() {
    let mut director = Director::new(1, STAGE_WIDTH);
    perform(&mut director, &quiet(), CacheAlert::Quiet, 1);
    let prompted = CrowdReport {
        prompt_serial: 1,
        activity: Activity::Thinking,
        ..quiet()
    };

    let (directions, _) = perform(&mut director, &prompted, CacheAlert::Quiet, 12);

    assert!(directions.iter().any(|direction| direction.pose.lift >= 4));
    assert!(
        directions
            .iter()
            .any(|direction| head_glyph(direction) == Some(Glyph::Exclaim))
    );
    assert_eq!(directions[0].pose.body, Body::Squash, "he crouches first");
}

#[test]
fn a_prompt_that_wakes_him_leaps_higher_from_where_he_sat() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let sleep_ticks = usize::try_from(SLEEP_AFTER_TICKS).unwrap_or(0) + 40;
    let (asleep, _) = perform(&mut director, &quiet(), CacheAlert::Quiet, sleep_ticks);
    assert_eq!(
        asleep.last().map(|direction| direction.pose.legs),
        Some(Legs::Tucked)
    );
    let prompted = CrowdReport {
        prompt_serial: 1,
        activity: Activity::Thinking,
        ..quiet()
    };

    let (directions, _) = perform(&mut director, &prompted, CacheAlert::Quiet, 12);

    assert_eq!(directions[0].pose.legs, Legs::Tucked);
    assert_eq!(directions[0].pose.eyes, Eyes::Wide);
    assert_eq!(
        directions.iter().map(|direction| direction.pose.lift).max(),
        Some(5)
    );
}

#[test]
fn asleep_he_sits_with_his_eyes_shut_and_dreams_on_slow_beats() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let awake_ticks = usize::try_from(SLEEP_AFTER_TICKS).unwrap_or(0) + 10;
    perform(&mut director, &quiet(), CacheAlert::Quiet, awake_ticks);

    let (asleep, _) = perform(&mut director, &quiet(), CacheAlert::Quiet, 120);

    assert!(
        asleep
            .iter()
            .all(|direction| direction.pose.legs == Legs::Tucked)
    );
    assert!(
        asleep
            .iter()
            .all(|direction| direction.pose.eyes == Eyes::Closed)
    );
    assert!(
        asleep
            .iter()
            .any(|direction| head_glyph(direction) == Some(Glyph::SmallZ))
    );
    assert!(
        asleep
            .iter()
            .any(|direction| head_glyph(direction) == Some(Glyph::BigZ))
    );
}

#[test]
fn idle_he_holds_up_a_running_hourglass_while_a_cache_cools() {
    let mut director = Director::new(1, STAGE_WIDTH);

    let (directions, _) = perform(&mut director, &quiet(), CacheAlert::Cooling, 120);

    let glyphs: Vec<Option<Glyph>> = directions.iter().map(head_glyph).collect();
    assert!(glyphs.iter().all(|glyph| matches!(
        glyph,
        Some(Glyph::Hourglass { .. } | Glyph::HourglassTurning)
    )));
    assert!(glyphs.contains(&Some(Glyph::Hourglass { sand_step: 0 })));
    assert!(glyphs.contains(&Some(Glyph::Hourglass {
        sand_step: HOURGLASS_STEP_LAST
    })));
    assert!(glyphs.contains(&Some(Glyph::HourglassTurning)));
    assert!(
        directions
            .iter()
            .any(|direction| direction.pose.arms.contains(&Arm::Point))
    );
    let (quieted, _) = perform(&mut director, &quiet(), CacheAlert::Quiet, 120);
    assert!(
        quieted
            .iter()
            .all(|direction| direction.head_mark.is_none())
    );
}

#[test]
fn a_cooling_cache_never_lets_him_fall_asleep() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let tick_count = usize::try_from(SLEEP_AFTER_TICKS).unwrap_or(0) + 50;

    let (directions, _) = perform(&mut director, &quiet(), CacheAlert::Cooling, tick_count);

    assert!(
        directions
            .iter()
            .all(|direction| direction.pose.legs != Legs::Tucked)
    );
}

#[test]
fn working_he_wears_the_hourglass_over_his_act() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let hammering = reporting(Activity::Working {
        work: WorkKind::Hammering,
    });

    let (directions, _) = perform(&mut director, &hammering, CacheAlert::Cooling, 120);

    assert!(directions.iter().all(|direction| matches!(
        head_glyph(direction),
        Some(Glyph::Hourglass { .. } | Glyph::HourglassTurning)
    )));
}

#[test]
fn an_asking_session_keeps_the_question_mark_over_a_cooling_cache() {
    let mut director = Director::new(1, STAGE_WIDTH);

    let (directions, _) = perform(&mut director, &reporting(ASKING), CacheAlert::Cooling, 120);

    assert!(
        directions
            .iter()
            .all(|direction| head_glyph(direction) == Some(Glyph::Question))
    );
}

#[test]
fn clamp_to_stage_leaves_room_for_a_prop_beside_him() {
    let x = clamp_to_stage(60, STAGE_WIDTH, work_reach(), Side::Right);

    assert!(x + work_reach() <= STAGE_WIDTH - STAGE_MARGIN);
}

fn work_reach() -> i32 {
    17
}

/// Plays a celebration from `start` and counts its hearts and sparkles twelve ticks in.
fn celebrate_from(start: Tick) -> (usize, usize) {
    let mut director = Director::new(1, STAGE_WIDTH);
    director.now = start;
    perform(&mut director, &quiet(), CacheAlert::Quiet, 1);
    let answered = CrowdReport {
        ended_turn: Some(EndedTurn {
            serial: 1,
            ending: TurnEnding::Answer,
        }),
        ..quiet()
    };
    let (_, marks) = perform(&mut director, &answered, CacheAlert::Quiet, 13);
    (
        count_shown(&marks, &[Glyph::Heart]),
        count_shown(&marks, &[Glyph::Sparkle]),
    )
}

#[test]
fn a_celebration_after_days_of_uptime_plays_its_hearts_and_sparkles_once() {
    let four_days = Tick::START.after(4 * 24 * 60 * 60 * 10);

    assert_eq!(celebrate_from(four_days), (2, 2));
    assert_eq!(celebrate_from(Tick::START), (2, 2));
}

#[test]
fn a_hammer_scene_reopened_after_a_landing_waits_for_its_first_strike() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let hammering = reporting(Activity::Working {
        work: WorkKind::Hammering,
    });
    perform(&mut director, &hammering, CacheAlert::Quiet, 300);

    director.relocate(STAGE_WIDTH, 36);
    let (_, marks) = perform(&mut director, &hammering, CacheAlert::Quiet, 1);

    assert_eq!(marks.shown().count(), 0);
}

#[test]
fn hammering_sinks_the_nail_strike_by_strike_and_pops_up_a_new_one() {
    let mut director = Director::new(1, STAGE_WIDTH);
    let hammering = reporting(Activity::Working {
        work: WorkKind::Hammering,
    });

    let (directions, _) = perform(&mut director, &hammering, CacheAlert::Quiet, 80);

    let heights: Vec<u8> = directions
        .iter()
        .filter_map(|direction| match direction.prop {
            Some(Prop::Hammer { nail_height, .. }) => Some(nail_height),
            _ => None,
        })
        .collect();
    assert!(heights.contains(&0));
    assert!(heights.contains(&4), "a new nail pops up past its height");
    assert!(
        heights
            .windows(2)
            .all(|pair| pair[1] <= pair[0] || pair[1] >= 3)
    );
}

#[test]
fn one_report_of_a_new_prompt_and_an_ended_turn_reacts_to_the_later_one() {
    for (activity, expected) in [
        (Activity::Thinking, Reaction::Notice { was_asleep: false }),
        (Activity::Idle, Reaction::Celebrate),
    ] {
        let mut director = Director::new(1, STAGE_WIDTH);
        perform(&mut director, &quiet(), CacheAlert::Quiet, 1);
        let report = CrowdReport {
            activity,
            prompt_serial: 1,
            ended_turn: Some(EndedTurn {
                serial: 1,
                ending: TurnEnding::Answer,
            }),
        };

        perform(&mut director, &report, CacheAlert::Quiet, 1);

        assert_eq!(
            director.reaction.map(|(reaction, _)| reaction),
            Some(expected)
        );
    }
}

#[test]
fn writing_an_answer_bobs_his_hands_behind_a_laptop_in_front_of_him() {
    let mut director = Director::new(1, STAGE_WIDTH);
    perform(&mut director, &quiet(), CacheAlert::Quiet, 1);

    let (directions, marks) = perform(
        &mut director,
        &reporting(Activity::Answering),
        CacheAlert::Quiet,
        60,
    );

    assert!(
        directions
            .iter()
            .all(|direction| matches!(direction.prop, Some(Prop::LaptopInFront { .. })))
    );
    assert!(directions.iter().all(|direction| {
        direction
            .pose
            .arms
            .iter()
            .all(|arm| matches!(arm, Arm::Raise | Arm::Rest))
    }));
    assert!(count_shown(&marks, &[Glyph::Dash, Glyph::Dot]) > 0);
}

#[test]
fn thinking_dots_fill_then_empty_over_his_head() {
    let mut director = Director::new(1, STAGE_WIDTH);

    let (directions, _) = perform(
        &mut director,
        &reporting(Activity::Thinking),
        CacheAlert::Quiet,
        60,
    );

    let mut steps: Vec<u8> = Vec::new();
    for direction in &directions {
        let Some(Glyph::Ellipsis { step }) = head_glyph(direction) else {
            continue;
        };
        if steps.last() != Some(&step) {
            steps.push(step);
        }
    }
    assert!(steps.starts_with(&[0, 1, 2, 3, 4, 5, 0]), "{steps:?}");
}

#[test]
fn a_cooling_cache_outranks_the_thinking_dots() {
    let mut director = Director::new(1, STAGE_WIDTH);

    let (directions, _) = perform(
        &mut director,
        &reporting(Activity::Thinking),
        CacheAlert::Cooling,
        10,
    );

    assert!(
        directions
            .iter()
            .all(|direction| matches!(head_glyph(direction), Some(Glyph::Hourglass { .. })))
    );
}

#[test]
fn delegating_types_at_the_laptop_while_notes_rise() {
    let mut director = Director::new(1, STAGE_WIDTH);

    let (directions, marks) = perform(
        &mut director,
        &reporting(DELEGATING),
        CacheAlert::Quiet,
        150,
    );

    assert!(
        directions
            .iter()
            .any(|direction| laptop(direction).is_some_and(|(_, lit)| lit.is_some()))
    );
    assert!(
        directions
            .iter()
            .all(|direction| direction.head_mark.is_none())
    );
    assert!(count_shown(&marks, &[Glyph::Note]) > 0);
}

#[test]
fn reading_scans_the_page_and_turns_it_and_studying_floats_over_runes() {
    for (work, cover) in [
        (WorkKind::Reading, Cover::Book),
        (WorkKind::Studying, Cover::Grimoire),
    ] {
        let mut director = Director::new(1, STAGE_WIDTH);

        let (directions, marks) = perform(
            &mut director,
            &reporting(Activity::Working { work }),
            CacheAlert::Quiet,
            80,
        );

        let pages: Vec<Page> = directions
            .iter()
            .filter_map(|direction| match direction.prop {
                Some(Prop::Book {
                    cover: shown, page, ..
                }) if shown == cover => Some(page),
                _ => None,
            })
            .collect();
        assert_eq!(pages.len(), directions.len());
        assert!(pages.contains(&Page::Upright), "{work:?}");
        let floats = directions.iter().all(|direction| direction.pose.lift > 0);
        assert_eq!(floats, cover == Cover::Grimoire, "{work:?}");
        assert_eq!(
            count_shown(&marks, &[Glyph::Rune, Glyph::Twinkle]) > 0,
            cover == Cover::Grimoire
        );
    }
}

#[test]
fn surfing_rides_the_waves_from_one_lane_to_the_other() {
    let mut director = Director::new(1, STAGE_WIDTH);

    let (directions, _) = perform(
        &mut director,
        &reporting(Activity::Working {
            work: WorkKind::Surfing,
        }),
        CacheAlert::Quiet,
        200,
    );

    let places: Vec<i32> = directions
        .iter()
        .map(|direction| direction.pose.x)
        .collect();
    assert!(
        directions
            .iter()
            .all(|direction| matches!(direction.prop, Some(Prop::Surf { .. })))
    );
    assert!(directions.iter().all(|direction| direction.pose.lift >= 2));
    assert!(
        places.iter().max().copied().unwrap_or(0) - places.iter().min().copied().unwrap_or(0) > 10
    );
}

#[test]
fn errors_and_aborts_play_their_own_reactions() {
    for (ending, expected) in [
        (TurnEnding::Error, Eyes::Dizzy),
        (TurnEnding::Aborted, Eyes::Half),
    ] {
        let mut director = Director::new(1, STAGE_WIDTH);
        perform(&mut director, &quiet(), CacheAlert::Quiet, 1);
        let ended = CrowdReport {
            ended_turn: Some(EndedTurn { serial: 1, ending }),
            ..quiet()
        };

        let (directions, marks) = perform(&mut director, &ended, CacheAlert::Quiet, 8);

        assert!(
            directions
                .iter()
                .any(|direction| direction.pose.eyes == expected),
            "{ending:?}"
        );
        let glyph = if ending == TurnEnding::Error {
            Glyph::Sweat
        } else {
            Glyph::Dot
        };
        assert!(count_shown(&marks, &[glyph]) > 0, "{ending:?}");
    }
}

#[test]
fn a_walk_hops_a_pixel_a_tick_and_settles_facing_the_way_it_went() {
    let mut x = 30;
    let mut walk = Walk::new(x, 22, Tick::START);
    let mut poses = Vec::new();
    let mut now = Tick::START;
    while !walk.is_done(now) && poses.len() < 40 {
        poses.push(walk.step(&mut x, now));
        now = now.next();
    }

    assert_eq!(x, 22);
    assert!(
        poses
            .windows(2)
            .all(|pair| (pair[0].x - pair[1].x).abs() <= 1)
    );
    assert!(poses.iter().all(|pose| pose.facing == Facing::Left));
    assert!(
        poses
            .iter()
            .any(|pose| pose.lift == 2 && pose.legs == Legs::Kick)
    );
    assert_eq!(poses.last().map(|pose| pose.body), Some(Body::Normal));
}
