//! One frame of Clawd as drawn: whole art pixels and named part states, so no pose can stand
//! between pixels. x grows rightward and y grows up from the ground.

/// How far either side of his middle line his widest pose reaches, arms included.
pub const HALF_SPAN: u8 = 9;
/// The stage's height in art pixels.
pub const STAGE_HEIGHT: i32 = 20;

/// A side of Clawd, as the viewer sees him.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn sign(self) -> i32 {
        match self {
            Self::Left => -1,
            Self::Right => 1,
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }

    /// The side `distance` points toward; zero counts as right.
    pub fn from_distance(distance: i32) -> Self {
        if distance < 0 {
            Self::Left
        } else {
            Self::Right
        }
    }
}

/// Which way he faces, with nothing between.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Facing {
    Left,
    #[default]
    Front,
    Right,
}

impl Facing {
    pub fn toward(side: Side) -> Self {
        match side {
            Side::Left => Self::Left,
            Side::Right => Self::Right,
        }
    }

    pub fn side(self) -> Option<Side> {
        match self {
            Self::Left => Some(Side::Left),
            Self::Front => None,
            Self::Right => Some(Side::Right),
        }
    }
}

/// His body's drawing: its size in art pixels, which squash and stretch swap whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Body {
    #[default]
    Normal,
    /// A breath: one row shorter.
    Dip,
    Squash,
    Stretch,
    /// Landing hard: wider and a row shorter.
    Wide,
}

impl Body {
    /// Width and height in art pixels; widths stay even so both sides match.
    pub fn size(self) -> (i32, i32) {
        match self {
            Self::Normal => (12, 8),
            Self::Dip => (12, 7),
            Self::Squash => (14, 6),
            Self::Stretch => (10, 10),
            Self::Wide => (14, 7),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Legs {
    #[default]
    Stand,
    /// The first and third legs lift a pixel.
    StepA,
    /// The second and fourth legs lift a pixel.
    StepB,
    /// The inner legs lift, as he kicks in the air.
    Kick,
    /// Folded away: he sits on the ground.
    Tucked,
}

impl Legs {
    pub fn height(self) -> i32 {
        match self {
            Self::Tucked => 0,
            Self::Stand | Self::StepA | Self::StepB | Self::Kick => 2,
        }
    }
}

/// One arm's drawing, out from the body's edge on its side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arm {
    #[default]
    Rest,
    Low,
    /// Raised halfway up his side.
    Raise,
    /// Raised to his head.
    Up,
    /// Thrown up and out over his head.
    Upright,
    /// Straight up, pointing over his head.
    Point,
    Out,
    /// Out with the hand turned up.
    Shrug,
    Reach,
    /// Reaching out and down, pressing a key.
    Press,
    /// Lifted forward, holding something up.
    Hold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Eyes {
    #[default]
    Open,
    Half,
    Closed,
    Happy,
    Wide,
    Dizzy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GazeX {
    Left,
    #[default]
    Middle,
    Right,
}

impl GazeX {
    pub fn offset(self) -> i32 {
        match self {
            Self::Left => -1,
            Self::Middle => 0,
            Self::Right => 1,
        }
    }

    pub fn toward(side: Side) -> Self {
        match side {
            Side::Left => Self::Left,
            Side::Right => Self::Right,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GazeY {
    Down,
    #[default]
    Level,
    Up,
}

impl GazeY {
    pub fn offset(self) -> i32 {
        match self {
            Self::Down => -1,
            Self::Level => 0,
            Self::Up => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pose {
    /// His middle line, between two columns, in art pixels from the stage's left.
    pub x: i32,
    pub lift: u8,
    pub facing: Facing,
    pub body: Body,
    pub legs: Legs,
    /// The viewer's left arm, then the right.
    pub arms: [Arm; 2],
    pub eyes: Eyes,
    pub gaze: (GazeX, GazeY),
    pub blush: bool,
}

impl Pose {
    pub fn standing(x: i32) -> Self {
        Self {
            x,
            lift: 0,
            facing: Facing::Front,
            body: Body::Normal,
            legs: Legs::Stand,
            arms: [Arm::Rest; 2],
            eyes: Eyes::Open,
            gaze: (GazeX::Middle, GazeY::Level),
            blush: false,
        }
    }

    pub fn arm_mut(&mut self, side: Side) -> &mut Arm {
        &mut self.arms[side.index()]
    }

    /// The body's left edge, bottom, width, and height in art pixels.
    pub fn body_box(&self) -> BodyBox {
        let (width, height) = self.body.size();
        BodyBox {
            left: self.x - width / 2,
            bottom: i32::from(self.lift) + self.legs.height(),
            width,
            height,
        }
    }

    /// The row just above his head.
    pub fn head_top(&self) -> i32 {
        self.body_box().top()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyBox {
    pub left: i32,
    pub bottom: i32,
    pub width: i32,
    pub height: i32,
}

impl BodyBox {
    pub fn right(&self) -> i32 {
        self.left + self.width
    }

    pub fn top(&self) -> i32 {
        self.bottom + self.height
    }

    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        (self.left..self.right()).contains(&x) && (self.bottom..self.top()).contains(&y)
    }
}

/// A prop beside or in front of him. Where it stays put as he shifts, it carries the column it
/// stands at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    /// A laptop seen side on, shut, in the hand on `side`.
    LaptopInHand { side: Side },
    /// A laptop seen side on, on the floor on `side`; its keys start at `near_x` and run away
    /// from him, and its lid rises from the far end.
    Laptop {
        side: Side,
        near_x: i32,
        lid: Lid,
        lit_key: Option<u8>,
    },
    /// A laptop seen from behind, its lid toward the viewer, in front of him as he writes.
    LaptopInFront { middle_x: i32 },
    /// An open book or grimoire held in front of him.
    Book {
        cover: Cover,
        page: Page,
        line_seed: u32,
    },
    /// A nail in a plank on `side`, its shaft `nail_height` pixels tall, and the hammer in his
    /// hand there.
    Hammer {
        side: Side,
        nail_x: i32,
        nail_height: u8,
        swing: Swing,
    },
    /// The water follows him; the waves' crests have moved `wave_phase` columns.
    Surf { wave_phase: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lid {
    Shut,
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Book,
    Grimoire,
}

/// A page turning over from the right half of the book to the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Still,
    Lifting,
    Upright,
    Falling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swing {
    Raised,
    Back,
    Forward,
    Struck,
}

/// The surf's water line under column `x`: one or two pixels, its crests moving with the phase.
pub fn wave_height(x: i32, wave_phase: u8) -> i32 {
    const CRESTS: [i32; 12] = [1, 1, 1, 2, 2, 2, 2, 1, 1, 1, 1, 1];
    let index = (x - i32::from(wave_phase)).rem_euclid(12);
    CRESTS[usize::try_from(index).unwrap_or(0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_box_keeps_his_middle_and_stands_on_his_legs() {
        let mut pose = Pose::standing(40);
        for body in [
            Body::Normal,
            Body::Dip,
            Body::Squash,
            Body::Stretch,
            Body::Wide,
        ] {
            pose.body = body;
            let body_box = pose.body_box();

            assert_eq!(body_box.left + body_box.width / 2, 40);
            assert_eq!(body_box.bottom, 2);
        }
        pose.legs = Legs::Tucked;
        assert_eq!(pose.body_box().bottom, 0);
    }

    #[test]
    fn the_waves_crest_two_pixels_and_move_with_their_phase() {
        let heights: Vec<i32> = (0..12).map(|x| wave_height(x, 0)).collect();

        assert!(heights.iter().all(|height| (1..=2).contains(height)));
        assert_eq!(wave_height(3, 0), wave_height(4, 1));
    }
}
