//! One frame of Clawd and his props, in art pixels: x grows rightward, y grows up from the ground.

/// Which side of Clawd, as the viewer sees him.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// `raise` slides the arm up Clawd's side: 0 rests at the logo's arm row, 1 reaches the top row,
/// past 1.2 clears the head. `reach` stretches it outward; `inward` brings it in front of the body.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Arm {
    pub raise: f32,
    pub reach: f32,
    pub inward: f32,
}

impl Arm {
    pub const REST: Self = Self {
        raise: 0.0,
        reach: 0.0,
        inward: 0.0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eyes {
    Open,
    Happy,
    Wide,
    Dizzy,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub lift: f32,
    /// Positive widens and flattens the body, negative stretches it tall; the area holds.
    pub squash: f32,
    /// How far the body's top shears sideways from its bottom.
    pub lean: f32,
    pub gaze: (f32, f32),
    /// Which way the body faces, from -1 toward the viewer's left to 1 toward their right. It
    /// follows the gaze, behind the eyes.
    pub turn: f32,
    pub eyes: Eyes,
    pub eye_openness: f32,
    pub blush: f32,
    pub arms: [Arm; 2],
    pub leg_lifts: [f32; 4],
    /// 1 folds the legs away, as Clawd sits.
    pub tuck: f32,
}

/// A prop beside Clawd stands at `anchor_x`, where he took up the work, so it stays put if he
/// shifts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prop {
    Laptop,
    Terminal {
        side: Side,
        anchor_x: f32,
        typed_lines: f32,
        is_cursor_shown: bool,
        line_seed: u32,
    },
    Book {
        is_grimoire: bool,
        page_turn: Option<f32>,
        line_seed: u32,
    },
    Hammer {
        side: Side,
        anchor_x: f32,
        /// 0 holds the hammer raised over the shoulder, 1 lands it on the nail.
        swing: f32,
        nail_height: f32,
    },
    Surf {
        wave_phase: f32,
    },
    /// A laptop seen side on, as radio Clawd carries it and types on it.
    SideLaptop {
        side: Side,
        anchor_x: f32,
        hold: LaptopHold,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LaptopHold {
    /// In his hand, its lid opened from shut at 0 to upright at 1.
    InHand { lid: f32 },
    /// Swinging from his hand down to the floor, from 0 to 1.
    Landing { progress: f32 },
    /// Open on the floor beside him; a key held down lights under his hand.
    OnFloor { is_key_down: bool },
}

pub const BODY_WIDTH: f32 = 12.0;
pub const BODY_HEIGHT: f32 = 8.0;
pub const LEG_HEIGHT: f32 = 2.0;
pub const HALF_SPAN: f32 = 9.0;

/// The surf's water line: Clawd's board rides it.
pub fn wave_height(x: f32, wave_phase: f32) -> f32 {
    0.9 + 0.55 * (x * 0.16 + wave_phase).sin() + 0.25 * (x * 0.41 - wave_phase * 1.7).sin()
}

/// Where the body sits for a pose: its bottom, size, and the head's top center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub center_x: f32,
    pub bottom: f32,
    pub width: f32,
    pub height: f32,
    pub lean: f32,
}

impl Body {
    pub fn from_pose(pose: &Pose) -> Self {
        let stretch = 1.0 + pose.squash.clamp(-0.45, 0.6);
        Self {
            center_x: pose.x,
            bottom: pose.lift + LEG_HEIGHT * (1.0 - pose.tuck.clamp(0.0, 1.0)),
            width: BODY_WIDTH * stretch,
            height: BODY_HEIGHT / stretch,
            lean: pose.lean,
        }
    }

    pub fn top(&self) -> f32 {
        self.bottom + self.height
    }

    /// The body's middle at a height, following its shear.
    pub fn center_at(&self, y: f32) -> f32 {
        self.center_x + self.lean * ((y - self.bottom) / self.height).clamp(0.0, 1.5)
    }

    pub fn head(&self) -> (f32, f32) {
        (self.center_at(self.top()), self.top())
    }

    /// A height given as a fraction of the body, from its bottom.
    pub fn y_at(&self, fraction: f32) -> f32 {
        self.bottom + fraction * self.height
    }
}
