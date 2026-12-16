//! Plays a scripted scene offscreen, so a review sees Mimo as he ships without opening a window.
//! It writes one straight-alpha RGBA frame per pose to standard output, ten a second, and the
//! second each part of the scene starts at, by name, to a marks file.

use std::{io::Write as _, path::PathBuf};

use mimux_wire::pet::PetLook;

use crate::{
    FrameSize,
    canvas::Canvas,
    director::{CacheAlert, Fidget},
    paint::DoneBadge,
    report::{Activity, CrowdReport, EndedTurn, TurnEnding, WorkKind},
    stage::Stage,
};

const POSE_S: f32 = 0.1;
const POSES_PER_SECOND: u16 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum SceneName {
    /// The audition's scene: idle, a wander, a prompt, thinking, typing, the answer, a nap.
    #[default]
    Audition,
    /// Every act he plays, one after another.
    Tour,
}

#[derive(clap::Args)]
pub struct ClipRequest {
    #[command(flatten)]
    size: FrameSize,
    #[arg(long, value_enum, default_value_t)]
    scene: SceneName,
    /// Render violet-radio-bot, mint-sprout or coral-owl.
    #[arg(long, value_parser = parse_look)]
    look: Option<PetLook>,
    /// Seeds his wandering, glances, and blinks.
    #[arg(long, default_value_t = 7)]
    seed: u64,
    /// Where to write each part's start, in seconds, as a JSON object.
    #[arg(long)]
    marks: Option<PathBuf>,
}

fn parse_look(value: &str) -> Result<PetLook, serde::de::value::Error> {
    use serde::Deserialize as _;
    PetLook::deserialize(serde::de::value::StrDeserializer::new(value))
}

/// What happens as a part of the scene starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cue {
    None,
    Prompt,
    Ended(TurnEnding),
    Fidget(Fidget),
    PickUp,
    /// He idles until just short of falling asleep.
    Doze,
}

/// A stretch of the scene: its name, how many poses it lasts, what the sessions report, and what
/// happens as it starts.
#[derive(Clone, Copy, Debug)]
struct Part {
    name: &'static str,
    poses: u16,
    activity: Activity,
    cue: Cue,
    cache_alert: CacheAlert,
    is_unplugged: bool,
    badge: usize,
}

const fn part(name: &'static str, poses: u16, activity: Activity, cue: Cue) -> Part {
    Part {
        name,
        poses,
        activity,
        cue,
        cache_alert: CacheAlert::Quiet,
        is_unplugged: false,
        badge: 0,
    }
}

const fn working(work: WorkKind) -> Activity {
    Activity::Working { work }
}

const IDLE: Activity = Activity::Idle;

/// The audition's scene, with the cues the audition clips were made with.
const AUDITION: [Part; 8] = [
    part("idle", 20, IDLE, Cue::None),
    part("walk", 30, IDLE, Cue::None),
    part("prompt", 10, Activity::Thinking, Cue::Prompt),
    part("think", 20, Activity::Thinking, Cue::None),
    part("type", 55, working(WorkKind::Typing), Cue::None),
    Part {
        badge: 1,
        ..part("cheer", 20, IDLE, Cue::Ended(TurnEnding::Answer))
    },
    Part {
        badge: 1,
        ..part("rest", 15, IDLE, Cue::None)
    },
    Part {
        badge: 1,
        ..part("doze", 40, IDLE, Cue::Doze)
    },
];

const TOUR: [Part; 27] = [
    part("idle", 20, IDLE, Cue::None),
    part("walk", 30, IDLE, Cue::None),
    part("stretch", 20, IDLE, Cue::Fidget(Fidget::Stretch)),
    part("hop", 12, IDLE, Cue::Fidget(Fidget::Hop)),
    part("wave", 20, IDLE, Cue::Fidget(Fidget::Wave)),
    part("look-around", 26, IDLE, Cue::Fidget(Fidget::LookAround)),
    part("hum", 28, IDLE, Cue::Fidget(Fidget::Hum)),
    part("notice", 12, Activity::Thinking, Cue::Prompt),
    part("think", 40, Activity::Thinking, Cue::None),
    part("write", 40, Activity::Answering, Cue::None),
    part("type", 80, working(WorkKind::Typing), Cue::None),
    part("ponder", 30, Activity::Thinking, Cue::None),
    part("delegate", 40, working(WorkKind::Delegating), Cue::None),
    part("read", 50, working(WorkKind::Reading), Cue::None),
    part("study", 50, working(WorkKind::Studying), Cue::None),
    part("hammer", 60, working(WorkKind::Hammering), Cue::None),
    part("surf", 80, working(WorkKind::Surfing), Cue::None),
    part("ask", 50, working(WorkKind::Asking), Cue::None),
    Part {
        badge: 1,
        ..part("celebrate", 25, IDLE, Cue::Ended(TurnEnding::Answer))
    },
    part("oops", 25, IDLE, Cue::Ended(TurnEnding::Error)),
    part("shrug", 20, IDLE, Cue::Ended(TurnEnding::Aborted)),
    Part {
        cache_alert: CacheAlert::Cooling,
        ..part("cache-warning", 50, IDLE, Cue::None)
    },
    Part {
        is_unplugged: true,
        ..part("unplugged", 30, IDLE, Cue::None)
    },
    part("held", 20, IDLE, Cue::PickUp),
    part("falling", 16, IDLE, Cue::None),
    part("sleep", 60, IDLE, Cue::Doze),
    part("notice-from-sleep", 20, Activity::Thinking, Cue::Prompt),
];

/// The serials the sessions report, which grow once for each prompt and each ended turn.
#[derive(Default)]
struct Serials {
    prompt: u64,
    ended: Option<EndedTurn>,
}

impl Serials {
    fn report(&self, activity: Activity) -> CrowdReport {
        CrowdReport {
            activity,
            prompt_serial: self.prompt,
            ended_turn: self.ended,
        }
    }

    fn take(&mut self, cue: Cue) {
        match cue {
            Cue::Prompt => self.prompt += 1,
            Cue::Ended(ending) => {
                let serial = self.ended.map_or(0, |ended| ended.serial) + 1;
                self.ended = Some(EndedTurn { serial, ending });
            }
            Cue::None | Cue::Fidget(_) | Cue::PickUp | Cue::Doze => {}
        }
    }
}

pub fn write(request: &ClipRequest) -> anyhow::Result<()> {
    let parts: &[Part] = match request.scene {
        SceneName::Audition => &AUDITION,
        SceneName::Tour => &TOUR,
    };
    let layout = request.size.layout();
    let mut stage = Stage::new(layout, request.seed);
    stage.set_look(request.look.unwrap_or_default());
    let mut canvas = Canvas::new(layout.width_px, layout.height_px);
    let mut output = std::io::stdout().lock();
    let mut serials = Serials::default();
    let mut marks = Vec::with_capacity(parts.len());
    let mut pose_index: u32 = 0;
    for part in parts {
        let starts_s = f64::from(pose_index) / f64::from(POSES_PER_SECOND);
        marks.push(format!("\"{}\": {starts_s:.1}", part.name));
        serials.take(part.cue);
        let report = serials.report(part.activity);
        match part.cue {
            Cue::Fidget(fidget) => stage.start_fidget(fidget),
            Cue::PickUp => stage.pick_up(),
            Cue::Doze => stage.skip_to_dozing(&report, part.cache_alert),
            Cue::None | Cue::Prompt | Cue::Ended(_) => {}
        }
        for pose in 0..part.poses {
            if part.name == "held" && pose < 10 {
                stage.carry_by((8, 0));
            }
            if part.name == "falling" && pose == 0 {
                stage.fall();
            }
            if part.name == "falling" && pose == 6 {
                stage.put_down();
            }
            if pose_index > 0 {
                stage.advance(&report, part.cache_alert, POSE_S);
            }
            canvas.clear();
            stage.paint_into(&mut canvas, DoneBadge::new(part.badge), part.is_unplugged);
            output.write_all(canvas.bytes())?;
            pose_index += 1;
        }
    }
    if let Some(path) = &request.marks {
        std::fs::write(path, format!("{{{}}}\n", marks.join(", ")))?;
    }
    Ok(())
}
