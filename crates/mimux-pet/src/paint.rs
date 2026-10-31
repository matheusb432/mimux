//! Draws a frame of Clawd, his props and particles. Shapes are laid out in art pixels and placed
//! at whole screen pixels, so motion stays smooth while edges stay crisp.

mod radio;

use std::{f32::consts::PI, num::NonZeroUsize};

use crate::{
    canvas::{Canvas, Rgba, to_f32},
    particles::{Anchor, Glyph, Particle},
    pose::{Arm, BODY_WIDTH, Body, Eyes, HALF_SPAN, LaptopHold, Pose, Prop, Side, wave_height},
    sprites::{self, Sprite},
};

pub const BODY: Rgba = Rgba::rgb(0xd7, 0x77, 0x57);
const BODY_SHADE: Rgba = Rgba::rgb(0xb4, 0x5c, 0x40);
const EYE: Rgba = Rgba::rgb(0x1a, 0x12, 0x10);
const WHITE: Rgba = Rgba::rgb(0xff, 0xff, 0xff);
/// An empty mark, such as an unfilled dot of the thinking ellipsis, shows faintly in its color.
const HOLLOW_OPACITY: f32 = 0.35;
const BLUSH: Rgba = Rgba::rgb(0xf2, 0x8f, 0x8f);
pub const SAND: Rgba = Rgba::rgb(0xf5, 0xe0, 0xdc);
const SHADOW: Rgba = Rgba::rgb(0x00, 0x00, 0x00);
const LID: Rgba = Rgba::rgb(0xb9, 0xbd, 0xc7);
const LAPTOP_BASE: Rgba = Rgba::rgb(0x6b, 0x70, 0x7a);
const MONITOR_FRAME: Rgba = Rgba::rgb(0x4a, 0x4e, 0x58);
const MONITOR_SCREEN: Rgba = Rgba::rgb(0x12, 0x15, 0x1b);
const SCREEN_TEXT: Rgba = Rgba::rgb(0xa4, 0xe0, 0x9c);
const KEYBOARD: Rgba = Rgba::rgb(0x5a, 0x5e, 0x68);
const KEYCAP: Rgba = Rgba::rgb(0x9a, 0x9e, 0xa8);
const BOOK_COVER: Rgba = Rgba::rgb(0x5c, 0x8f, 0xd6);
const GRIMOIRE_COVER: Rgba = Rgba::rgb(0x8e, 0x5c, 0xd0);
const PAGE: Rgba = Rgba::rgb(0xef, 0xe6, 0xd4);
const GRIMOIRE_PAGE: Rgba = Rgba::rgb(0xe9, 0xdc, 0xf7);
const TURNING_PAGE: Rgba = Rgba::rgb(0xd9, 0xcf, 0xbb);
const INK: Rgba = Rgba::rgb(0x8c, 0x84, 0x78);
const PLANK: Rgba = Rgba::rgb(0xa7, 0x7a, 0x4c);
const STEEL: Rgba = Rgba::rgb(0xbc, 0xc2, 0xcc);
const HANDLE: Rgba = Rgba::rgb(0x8a, 0x5a, 0x34);
const WATER: Rgba = Rgba::rgb(0x3f, 0x7f, 0xbf);
const WATER_MARGIN_PX: f32 = 40.0;
const FOAM: Rgba = Rgba::rgb(0xa9, 0xdc, 0xf5);
const BOARD: Rgba = Rgba::rgb(0xf2, 0xe8, 0xd5);
const SIDE_LAPTOP: Rgba = Rgba::rgb(0x6e, 0x72, 0x7c);
const SIDE_LAPTOP_LID: Rgba = Rgba::rgb(0xa9, 0xae, 0xb8);
const SIDE_LAPTOP_SCREEN_GLOW: Rgba = Rgba::rgb(0xc4, 0xec, 0xff);
const SIDE_LAPTOP_KEY_LIT: Rgba = Rgba::rgb(0xff, 0xf4, 0xd6);
pub const DONE_BADGE: Rgba = Rgba::rgb(0xa6, 0xe3, 0xa1);
const DONE_BADGE_INK: Rgba = Rgba::rgb(0x11, 0x11, 0x1b);
const DONE_BADGE_RADIUS: f32 = 2.5;
const DONE_BADGE_RIM: f32 = 0.5;
const DONE_BADGE_DIGIT_PIXEL: f32 = 0.5;
/// How far the badge's middle stands out from the body's top right corner, clear of his eyes.
const DONE_BADGE_OFFSET: (f32, f32) = (1.5, 2.0);
/// The loose cord leaves his body this far in from its back edge and above its bottom, drops to
/// the floor this far behind him, and ends in a plug this far behind him.
const CORD_START_INSET: (f32, f32) = (1.0, 1.0);
const CORD_ELBOW_OFFSET: f32 = 2.0;
const CORD_END_OFFSET: f32 = 9.0;
const CORD_HEIGHT: f32 = 0.35;
const CORD_THICKNESS: f32 = 0.5;
/// He shows his back to the left once he turns past this toward the right.
const CORD_TURN_MIN: f32 = 0.05;
const PLUG_SIZE: (f32, f32) = (3.0, 2.0);
const PRONG_SIZE: (f32, f32) = (1.25, 0.4);
/// Each prong's bottom above the floor.
const PRONG_BOTTOMS: [f32; 2] = [0.25, 1.35];

const STAGE_HEIGHT: f32 = 20.0;
const GROUND_MARGIN: f32 = 1.0;
const LEG_LEFTS: [f32; 4] = [-5.0, -3.0, 2.0, 4.0];
const ARM_SIZE: f32 = 2.0;
const ARM_REST_FRACTION: f32 = 0.375;
const EYE_FRACTION: f32 = 0.625;
const EYE_SPREAD: f32 = 3.5;
const HAMMER_HANDLE_LENGTH: f32 = 4.5;
// Radians from pointing straight out at shoulder height; positive swings down.
const HAMMER_RAISED_ANGLE: f32 = -1.9;
const HAMMER_HEAD_THICKNESS: f32 = 1.6;
pub const NAIL_HEIGHT_MAX: f32 = 2.5;
pub const TERMINAL_LINE_COUNT: usize = 3;
const TERMINAL_OFFSET: f32 = HALF_SPAN + 7.5;
pub const NAIL_OFFSET: f32 = BODY_WIDTH / 2.0 + ARM_SIZE + 4.0;
/// How far each side prop reaches from Clawd's middle to its far edge.
pub const TERMINAL_REACH: f32 = TERMINAL_OFFSET + 6.5;
pub const HAMMER_REACH: f32 = NAIL_OFFSET + 4.5;
/// Where the side-on laptop's hinge lies from Clawd's middle once it is open on the floor.
pub const SIDE_LAPTOP_HINGE_OFFSET: f32 = 11.0;
pub const SIDE_LAPTOP_REACH: f32 = SIDE_LAPTOP_HINGE_OFFSET + 3.5;
const SIDE_LAPTOP_LENGTH: f32 = 5.0;
const SIDE_LAPTOP_THICKNESS: f32 = 0.5;
/// Half the laptop's width, foreshortened as it sits turned toward Clawd.
const SIDE_LAPTOP_HALF_WIDTH_SEEN: f32 = 1.5;
const SIDE_LAPTOP_KEY_COUNT: usize = 8;
/// Radians the lid opens past shut while the laptop sits on the floor, leaning back.
const SIDE_LAPTOP_FLOOR_LID: f32 = 2.0;

/// The sprite that draws Clawd. Every look shares one skeleton, so each act and prop lines up
/// alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Look {
    /// The Claude Code logo, seen face on.
    Classic,
    /// Clawd as a solid box in a deeper orange, who turns toward where he looks.
    #[default]
    Radio,
}

impl Look {
    fn body_color(self) -> Rgba {
        match self {
            Self::Classic => BODY,
            Self::Radio => radio::BODY,
        }
    }
}

/// How a box of pixels maps to art pixels: whole screen pixels per art pixel, sized so the stage
/// stands twenty art pixels tall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width_px: usize,
    pub height_px: usize,
    pub scale_px: f32,
    pub screen_scale: f32,
    pub ground_px: f32,
}

impl Layout {
    pub fn new(width_px: usize, height_px: usize) -> Self {
        let scale_px = (to_f32(height_px) / STAGE_HEIGHT).floor().max(1.0);
        Self {
            width_px,
            height_px,
            scale_px,
            screen_scale: 1.0,
            ground_px: to_f32(height_px) - GROUND_MARGIN * scale_px,
        }
    }

    pub fn width_art(&self) -> f32 {
        to_f32(self.width_px) / self.scale_px
    }
}

pub struct Scene<'particles> {
    pub look: Look,
    pub pose: Pose,
    pub prop: Option<Prop>,
    pub particles: &'particles [Particle],
    pub done_badge: Option<DoneBadge>,
    /// Mimux's server is lost: a cord trails from his back to a plug on the floor.
    pub is_unplugged: bool,
}

/// How many sessions finished a turn the user has not acknowledged, counted on a badge at Clawd's
/// top right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoneBadge {
    session_count: NonZeroUsize,
}

impl DoneBadge {
    pub fn new(session_count: usize) -> Option<Self> {
        NonZeroUsize::new(session_count).map(|session_count| Self { session_count })
    }

    fn count_sprite(self) -> Sprite {
        sprites::BADGE_COUNTS[self.session_count.get().min(sprites::BADGE_COUNTS.len()) - 1]
    }
}

pub(crate) fn paint_into(layout: Layout, scene: &Scene, canvas: &mut Canvas) {
    let mut painter = Painter {
        canvas,
        layout,
        look: scene.look,
    };
    let pose = &scene.pose;
    let body = Body::from_pose(pose);
    match scene.prop {
        Some(Prop::Surf { wave_phase }) => painter.water(pose.x, wave_phase),
        _ => painter.shadow(pose),
    }
    if scene.is_unplugged {
        painter.loose_cord(pose, &body);
    }
    if let Some(prop) = scene.prop {
        painter.prop_behind(pose, prop);
    }
    match scene.look {
        Look::Classic => painter.clawd(pose, &body, scene.prop),
        Look::Radio => painter.radio_clawd(pose, &body, scene.prop),
    }
    if let Some(prop) = scene.prop {
        painter.prop_in_front(pose, &body, prop);
    }
    for particle in scene.particles {
        painter.particle(&body, particle);
    }
    if let Some(done_badge) = scene.done_badge {
        painter.done_badge(&body, done_badge);
    }
}

struct Painter<'canvas> {
    canvas: &'canvas mut Canvas,
    layout: Layout,
    look: Look,
}

impl Painter<'_> {
    fn to_screen(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (
            x * self.layout.scale_px,
            self.layout.ground_px - y * self.layout.scale_px,
        )
    }

    fn rect(&mut self, left: f32, bottom: f32, width: f32, height: f32, color: Rgba) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let (screen_left, screen_top) = self.to_screen((left, bottom + height));
        let (screen_right, screen_bottom) = self.to_screen((left + width, bottom));
        self.canvas
            .fill_rect(screen_left, screen_top, screen_right, screen_bottom, color);
    }

    fn polygon(&mut self, corners: &[(f32, f32); 4], color: Rgba) {
        let screen = corners.map(|corner| self.to_screen(corner));
        self.canvas.fill_convex(&screen, color);
    }

    fn bar(&mut self, start: (f32, f32), end: (f32, f32), thickness: f32, color: Rgba) {
        let (dx, dy) = (end.0 - start.0, end.1 - start.1);
        let length = dx.hypot(dy);
        if length <= f32::EPSILON {
            return;
        }
        let (nx, ny) = (
            -dy / length * thickness / 2.0,
            dx / length * thickness / 2.0,
        );
        self.polygon(
            &[
                (start.0 + nx, start.1 + ny),
                (end.0 + nx, end.1 + ny),
                (end.0 - nx, end.1 - ny),
                (start.0 - nx, start.1 - ny),
            ],
            color,
        );
    }

    fn ellipse(&mut self, center: (f32, f32), radius_x: f32, radius_y: f32, color: Rgba) {
        let scale = self.layout.scale_px;
        let screen_center = self.to_screen(center);
        self.canvas
            .fill_ellipse(screen_center, radius_x * scale, radius_y * scale, color);
    }

    fn sprite(
        &mut self,
        sprite: Sprite,
        (left, bottom): (f32, f32),
        pixel: f32,
        palette: &dyn Fn(char) -> Option<Rgba>,
    ) {
        let row_count = sprites::height(sprite);
        for (row_index, row) in sprite.iter().enumerate() {
            let row_bottom = bottom + to_f32(row_count - 1 - row_index) * pixel;
            let painted = row
                .chars()
                .enumerate()
                .filter_map(|(column, character)| palette(character).map(|color| (column, color)));
            for (column, color) in painted {
                self.rect(
                    left + to_f32(column) * pixel,
                    row_bottom,
                    pixel,
                    pixel,
                    color,
                );
            }
        }
    }

    fn sprite_centered(
        &mut self,
        sprite: Sprite,
        center: (f32, f32),
        pixel: f32,
        palette: &dyn Fn(char) -> Option<Rgba>,
    ) {
        let width = to_f32(sprites::width(sprite)) * pixel;
        let height = to_f32(sprites::height(sprite)) * pixel;
        self.sprite(
            sprite,
            (center.0 - width / 2.0, center.1 - height / 2.0),
            pixel,
            palette,
        );
    }

    fn shadow(&mut self, pose: &Pose) {
        let height_factor = (1.0 - pose.lift / 12.0).clamp(0.35, 1.0);
        self.ellipse(
            (pose.x, 0.0),
            7.5 * height_factor,
            0.75,
            SHADOW.faded(0.28 * height_factor),
        );
    }

    fn clawd(&mut self, pose: &Pose, body: &Body, prop: Option<Prop>) {
        let leg_scale = body.width / BODY_WIDTH;
        let leg_height = body.bottom - pose.lift;
        for (left, lift) in LEG_LEFTS.iter().zip(pose.leg_lifts) {
            let lifted = lift.clamp(0.0, leg_height);
            let leg_left = pose.x + (left + 0.5) * leg_scale - 0.5;
            self.rect(leg_left, pose.lift + lifted, 1.0, leg_height - lifted, BODY);
        }
        let sides = [Side::Left, Side::Right];
        for (side, arm) in sides.into_iter().zip(pose.arms) {
            if arm.inward < 0.5 {
                self.arm(body, side, arm, BODY);
            }
        }
        if body.lean.abs() < 0.05 {
            self.rect(
                body.center_x - body.width / 2.0,
                body.bottom,
                body.width,
                body.height,
                BODY,
            );
        } else {
            let half = body.width / 2.0;
            let top = body.top();
            self.polygon(
                &[
                    (body.center_x - half, body.bottom),
                    (body.center_x + half, body.bottom),
                    (body.center_at(top) + half, top),
                    (body.center_at(top) - half, top),
                ],
                BODY,
            );
        }
        self.eyes(pose, body);
        if matches!(prop, Some(Prop::Book { .. })) {
            self.prop_held(body, prop);
        }
        for (side, arm) in sides.into_iter().zip(pose.arms) {
            if arm.inward >= 0.5 {
                self.arm(body, side, arm, BODY_SHADE);
            }
        }
    }

    fn arm(&mut self, body: &Body, side: Side, arm: Arm, color: Rgba) {
        let sign = side.sign();
        let raise = arm.raise.min(1.0);
        let center_y = body.y_at(ARM_REST_FRACTION + raise * 0.5);
        let edge_x = body.center_at(center_y) + sign * body.width / 2.0;
        let length = ARM_SIZE + arm.reach.max(0.0);
        let inward = arm.inward.clamp(0.0, 1.0);
        let outward_near = edge_x;
        let inward_near = edge_x - sign * 3.5;
        let near = outward_near + (inward_near - outward_near) * inward;
        let width = length + (ARM_SIZE - length) * inward;
        let left = if sign > 0.0 { near } else { near - width };
        self.rect(left, center_y - ARM_SIZE / 2.0, width, ARM_SIZE, color);
        let overhead = (arm.raise - 1.0).max(0.0);
        if overhead > 0.0 && inward < 0.5 {
            let hand_x = left + sign * overhead * 1.5;
            let hand_bottom = center_y + ARM_SIZE / 2.0 + overhead * 0.5;
            self.rect(
                hand_x,
                hand_bottom - 0.25,
                width,
                ARM_SIZE * overhead.min(1.0) + 0.25,
                color,
            );
        }
    }

    fn hand_of(&self, pose: &Pose, body: &Body, side: Side) -> (f32, f32) {
        match self.look {
            Look::Classic => Self::hand(body, side, pose.arms[arm_index(side)]),
            Look::Radio => radio::hand(pose, body, side),
        }
    }

    /// Where the hand of an outstretched arm ends, for whatever it holds.
    fn hand(body: &Body, side: Side, arm: Arm) -> (f32, f32) {
        let sign = side.sign();
        let center_y = body.y_at(ARM_REST_FRACTION + arm.raise.min(1.0) * 0.5);
        let edge_x = body.center_at(center_y) + sign * body.width / 2.0;
        (
            edge_x + sign * (ARM_SIZE + arm.reach.max(0.0) - 0.5),
            center_y,
        )
    }

    fn eyes(&mut self, pose: &Pose, body: &Body) {
        let scale = body.width / BODY_WIDTH;
        let center_y = body.y_at(EYE_FRACTION) + pose.gaze.1 * 0.6;
        for side in [Side::Left, Side::Right] {
            let sign = side.sign();
            let center_x = body.center_at(center_y) + sign * EYE_SPREAD * scale + pose.gaze.0 * 0.8;
            self.eye(pose, (center_x, center_y));
            if pose.blush > 0.01 {
                let blush_x = center_x + sign * 1.6 * scale - 0.75;
                self.rect(blush_x, center_y - 1.6, 1.5, 0.75, BLUSH.faded(pose.blush));
            }
        }
    }

    fn eye(&mut self, pose: &Pose, (x, y): (f32, f32)) {
        let ink = |character| (character == '#').then_some(EYE);
        match pose.eyes {
            Eyes::Open if pose.eye_openness >= 0.25 => {
                let height = 2.0 * pose.eye_openness.min(1.0);
                self.rect(x - 0.5, y - 1.0, 1.0, height, EYE);
            }
            Eyes::Open | Eyes::Closed => self.rect(x - 0.75, y - 1.0, 1.5, 0.5, EYE),
            Eyes::Wide => {
                self.rect(x - 0.75, y - 1.25, 1.5, 2.5, EYE);
                self.rect(x - 0.5, y + 0.5, 0.5, 0.5, WHITE);
            }
            Eyes::Happy => self.sprite_centered(sprites::HAPPY_EYE, (x, y - 0.25), 0.6, &ink),
            Eyes::Dizzy => self.sprite_centered(sprites::DIZZY_EYE, (x, y), 0.6, &ink),
        }
    }

    fn prop_behind(&mut self, pose: &Pose, prop: Prop) {
        match prop {
            Prop::Terminal {
                side,
                anchor_x,
                typed_lines,
                is_cursor_shown,
                line_seed,
            } => self.terminal(
                anchor_x + side.sign() * TERMINAL_OFFSET,
                typed_lines,
                is_cursor_shown,
                line_seed,
            ),
            Prop::Hammer {
                side,
                anchor_x,
                nail_height,
                ..
            } => {
                let nail_x = nail_x(anchor_x, side);
                self.rect(nail_x - 4.5, 0.0, 9.0, 1.0, PLANK);
                self.rect(nail_x - 0.25, 1.0, 0.5, nail_height, STEEL);
                if nail_height > 0.2 {
                    self.rect(nail_x - 0.75, 0.5 + nail_height, 1.5, 0.5, STEEL);
                }
            }
            Prop::Surf { wave_phase } => {
                let surface = wave_height(pose.x, wave_phase);
                let slope =
                    wave_height(pose.x + 1.0, wave_phase) - wave_height(pose.x - 1.0, wave_phase);
                let half = 7.5;
                let tilt = (slope / 2.0).atan();
                let (dx, dy) = (half * tilt.cos(), half * tilt.sin());
                let start = (pose.x - dx, surface - dy + 0.5);
                let end = (pose.x + dx, surface + dy + 0.5);
                self.bar(start, end, 1.0, BOARD);
                self.bar(
                    (pose.x - dx * 0.2, surface - dy * 0.2 + 0.5),
                    (pose.x + dx * 0.2, surface + dy * 0.2 + 0.5),
                    1.0,
                    self.look.body_color(),
                );
            }
            Prop::Laptop | Prop::Book { .. } | Prop::SideLaptop { .. } => {}
        }
    }

    fn prop_in_front(&mut self, pose: &Pose, body: &Body, prop: Prop) {
        match prop {
            Prop::Laptop => {
                self.rect(pose.x - 6.0, 1.0, 12.0, 5.0, LID);
                self.rect(pose.x - 8.0, 0.0, 16.0, 1.0, LAPTOP_BASE);
                let body_color = self.look.body_color();
                let logo = |character| (character == '#').then_some(body_color);
                self.sprite_centered(sprites::STARBURST, (pose.x, 3.5), 0.7, &logo);
            }
            Prop::Terminal { .. } => {
                let center_x = body.center_at(body.bottom + 2.0);
                let bottom = body.bottom + 1.0;
                self.rect(center_x - 5.0, bottom, 10.0, 1.5, KEYBOARD);
                for key in 0..4 {
                    self.rect(
                        center_x - 4.0 + to_f32(key) * 2.25,
                        bottom + 0.75,
                        1.25,
                        0.5,
                        KEYCAP,
                    );
                }
            }
            Prop::Hammer {
                side,
                anchor_x,
                swing,
                nail_height,
            } => {
                let hand = self.hand_of(pose, body, side);
                let struck_head = (
                    nail_x(anchor_x, side),
                    1.0 + nail_height + HAMMER_HEAD_THICKNESS / 2.0,
                );
                let to_struck = (struck_head.0 - hand.0, struck_head.1 - hand.1);
                let struck_angle = (-to_struck.1).atan2(to_struck.0.abs());
                let swing = swing.clamp(0.0, 1.0);
                let angle = HAMMER_RAISED_ANGLE + (struck_angle - HAMMER_RAISED_ANGLE) * swing;
                let length = HAMMER_HANDLE_LENGTH
                    + (to_struck.0.hypot(to_struck.1) - HAMMER_HANDLE_LENGTH) * swing;
                let direction = (side.sign() * angle.cos(), -angle.sin());
                let head = (hand.0 + direction.0 * length, hand.1 + direction.1 * length);
                self.bar(hand, head, 0.8, HANDLE);
                let across = (-direction.1, direction.0);
                self.bar(
                    (head.0 - across.0 * 1.5, head.1 - across.1 * 1.5),
                    (head.0 + across.0 * 1.5, head.1 + across.1 * 1.5),
                    HAMMER_HEAD_THICKNESS,
                    STEEL,
                );
            }
            Prop::SideLaptop {
                side,
                anchor_x,
                hold,
            } => self.side_laptop(pose, body, (side, anchor_x), hold),
            Prop::Book { .. } | Prop::Surf { .. } => {}
        }
    }

    /// The laptop's hinge is its end away from Clawd; its base runs back toward him and its lid
    /// opens up from the hinge. It sits turned toward him, so its width shows foreshortened and
    /// the lid shows its back.
    fn side_laptop(
        &mut self,
        pose: &Pose,
        body: &Body,
        (side, anchor_x): (Side, f32),
        hold: LaptopHold,
    ) {
        let outward = side.sign();
        let hand = self.hand_of(pose, body, side);
        let in_hand_hinge = (hand.0 + outward * SIDE_LAPTOP_LENGTH, hand.1);
        let floor_hinge = (
            anchor_x + outward * SIDE_LAPTOP_HINGE_OFFSET,
            SIDE_LAPTOP_THICKNESS / 2.0,
        );
        let upright = PI / 2.0;
        let (hinge, lid) = match hold {
            LaptopHold::InHand { lid } => (in_hand_hinge, lid.clamp(0.0, 1.0) * upright),
            LaptopHold::Landing { progress } => {
                let progress = progress.clamp(0.0, 1.0);
                let arc = (progress * PI).sin() * 1.5;
                (
                    (
                        in_hand_hinge.0 + (floor_hinge.0 - in_hand_hinge.0) * progress,
                        in_hand_hinge.1 + (floor_hinge.1 - in_hand_hinge.1) * progress + arc,
                    ),
                    upright + (SIDE_LAPTOP_FLOOR_LID - upright) * progress,
                )
            }
            LaptopHold::OnFloor { .. } => (floor_hinge, SIDE_LAPTOP_FLOOR_LID),
        };
        let half_width = SIDE_LAPTOP_HALF_WIDTH_SEEN;
        let base_end = (hinge.0 - outward * SIDE_LAPTOP_LENGTH, hinge.1);
        let lid_end = (
            hinge.0 - outward * SIDE_LAPTOP_LENGTH * lid.cos(),
            hinge.1 + SIDE_LAPTOP_LENGTH * lid.sin(),
        );
        let base_left = hinge.0.min(base_end.0) - half_width;
        let base_bottom = hinge.1 - SIDE_LAPTOP_THICKNESS / 2.0;
        let base_width = SIDE_LAPTOP_LENGTH + 2.0 * half_width;
        self.rect(
            base_left,
            base_bottom,
            base_width,
            SIDE_LAPTOP_THICKNESS,
            SIDE_LAPTOP,
        );
        if let LaptopHold::OnFloor { is_key_down } = hold {
            self.side_laptop_keys(
                (base_left, base_bottom + SIDE_LAPTOP_THICKNESS),
                base_width,
                is_key_down.then_some(hand.0),
            );
        }
        let toward_edge =
            |point: (f32, f32), sign: f32| (point.0 + sign * outward * half_width, point.1);
        let (near_hinge, far_hinge) = (toward_edge(hinge, -1.0), toward_edge(hinge, 1.0));
        let (near_lid_end, far_lid_end) = (toward_edge(lid_end, -1.0), toward_edge(lid_end, 1.0));
        self.polygon(
            &[near_hinge, far_hinge, far_lid_end, near_lid_end],
            SIDE_LAPTOP_LID,
        );
        self.bar(far_hinge, far_lid_end, SIDE_LAPTOP_THICKNESS, SIDE_LAPTOP);
        if lid > upright {
            self.bar(
                near_hinge,
                near_lid_end,
                SIDE_LAPTOP_THICKNESS,
                SIDE_LAPTOP_SCREEN_GLOW,
            );
        }
        if lid > 0.5 {
            let center = (
                f32::midpoint(hinge.0, lid_end.0),
                f32::midpoint(hinge.1, lid_end.1),
            );
            let body_color = self.look.body_color();
            let logo = |character| (character == '#').then_some(body_color);
            self.sprite_centered(sprites::STARBURST, center, 0.5, &logo);
        }
    }

    /// A row of keys peeks over the deck; the one under a pressing hand lights up.
    fn side_laptop_keys(&mut self, (left, bottom): (f32, f32), width: f32, pressed_x: Option<f32>) {
        let spacing = width / to_f32(SIDE_LAPTOP_KEY_COUNT);
        for index in 0..SIDE_LAPTOP_KEY_COUNT {
            let key_left = left + to_f32(index) * spacing;
            let is_lit = pressed_x.is_some_and(|x| (key_left..key_left + spacing).contains(&x));
            let color = if is_lit { SIDE_LAPTOP_KEY_LIT } else { KEYCAP };
            self.rect(key_left + 0.25, bottom, 0.5, 0.5, color);
        }
    }

    fn prop_held(&mut self, body: &Body, prop: Option<Prop>) {
        let Some(Prop::Book {
            is_grimoire,
            page_turn,
            line_seed,
        }) = prop
        else {
            return;
        };
        let (cover, page) = if is_grimoire {
            (GRIMOIRE_COVER, GRIMOIRE_PAGE)
        } else {
            (BOOK_COVER, PAGE)
        };
        let center_x = body.center_at(body.bottom + 2.0);
        let bottom = body.bottom - 0.5;
        self.rect(center_x - 6.5, bottom, 13.0, 4.5, cover);
        for page_left in [center_x - 6.0, center_x + 0.5] {
            self.rect(page_left, bottom + 0.5, 5.5, 3.5, page);
        }
        for (line, line_y) in [bottom + 2.75, bottom + 1.25].into_iter().enumerate() {
            for (page, page_left) in [center_x - 5.5, center_x + 1.0].into_iter().enumerate() {
                let seed = line_seed.wrapping_add(u32::try_from(line * 2 + page).unwrap_or(0));
                self.page_line(is_grimoire, (page_left, line_y), seed);
            }
        }
        if let Some(progress) = page_turn {
            let edge_x = center_x + 6.0 * (progress * PI).cos();
            let rise = (progress * PI).sin() * 1.5;
            self.polygon(
                &[
                    (center_x, bottom + 0.5),
                    (edge_x, bottom + 0.5 + rise * 0.5),
                    (edge_x, bottom + 4.0 + rise),
                    (center_x, bottom + 4.0),
                ],
                TURNING_PAGE,
            );
        }
    }

    /// A line of words on a book's page, or a rune in a grimoire.
    fn page_line(&mut self, is_grimoire: bool, (left, y): (f32, f32), seed: u32) {
        let variation = small_to_f32(seed % 3);
        if is_grimoire {
            let rune = |character| (character == '#').then_some(GRIMOIRE_COVER);
            self.sprite(sprites::RUNE, (left + variation, y - 0.25), 0.5, &rune);
        } else {
            self.rect(left, y, 2.5 + variation * 0.75, 0.5, INK);
        }
    }

    fn terminal(&mut self, center_x: f32, typed_lines: f32, is_cursor_shown: bool, line_seed: u32) {
        self.rect(center_x - 3.0, 0.0, 6.0, 0.5, MONITOR_FRAME);
        self.rect(center_x - 1.0, 0.5, 2.0, 1.0, MONITOR_FRAME);
        self.rect(center_x - 6.5, 1.5, 13.0, 9.0, MONITOR_FRAME);
        self.rect(center_x - 5.5, 2.5, 11.0, 7.0, MONITOR_SCREEN);
        let typed = typed_lines.max(0.0);
        let full_lines = typed.floor();
        let scrolled = (full_lines - to_f32(TERMINAL_LINE_COUNT - 1)).max(0.0);
        let mut cursor = (center_x - 5.0, 8.0);
        for row in 0..TERMINAL_LINE_COUNT {
            let line = scrolled + to_f32(row);
            if line > full_lines {
                break;
            }
            let line_number = line_seed.wrapping_add(float_to_u32(line));
            let length = 3.0 + small_to_f32((line_number.wrapping_mul(2_654_435_761) >> 28) % 6);
            let shown = if line < full_lines {
                length
            } else {
                length * (typed - full_lines)
            };
            let y = 8.0 - to_f32(row) * 2.0;
            self.rect(center_x - 5.0, y, 1.0, 1.0, self.look.body_color());
            self.rect(center_x - 3.5, y + 0.25, shown, 0.5, SCREEN_TEXT);
            cursor = (center_x - 3.5 + shown + 0.25, y);
        }
        if is_cursor_shown {
            self.rect(cursor.0, cursor.1, 1.0, 1.0, SCREEN_TEXT);
        }
    }

    fn water(&mut self, center_x: f32, wave_phase: f32) {
        let margin_px = (WATER_MARGIN_PX / self.layout.screen_scale).floor();
        let half_width = HALF_SPAN + margin_px / self.layout.scale_px;
        let left = (center_x - half_width).max(0.0);
        let right = (center_x + half_width).min(self.layout.width_art());
        let mut column = left.floor();
        while column < right {
            let start = column.max(left);
            let width = (column + 1.0).min(right) - start;
            let surface = wave_height(column + 0.5, wave_phase);
            self.rect(start, -GROUND_MARGIN, width, surface + GROUND_MARGIN, WATER);
            self.rect(start, surface - 0.5, width, 0.5, FOAM);
            column += 1.0;
        }
    }

    fn particle(&mut self, body: &Body, particle: &Particle) {
        let (mut x, mut y) = particle.drawn_position();
        if particle.anchor == Anchor::Head {
            let head = body.head();
            x += head.0;
            y += head.1;
        }
        let color = particle.color.faded(particle.opacity());
        let scale = particle.scale();
        let (sprite, pixel) = match particle.glyph {
            Glyph::Exclaim => (sprites::EXCLAIM, 1.0),
            Glyph::Question => (sprites::QUESTION, 1.0),
            Glyph::SmallZ => (sprites::SMALL_Z, 0.75),
            Glyph::BigZ => (sprites::BIG_Z, 0.75),
            Glyph::Note => (sprites::NOTE, 0.75),
            Glyph::Sparkle => (sprites::SPARKLE, 0.75),
            Glyph::Twinkle => (sprites::TWINKLE, 0.75),
            Glyph::Dot => (sprites::DOT, 0.75),
            Glyph::Dash => (sprites::DASH, 0.5),
            Glyph::Sweat => (sprites::SWEAT, 0.6),
            Glyph::Heart => (sprites::HEART, 0.6),
            Glyph::Rune => (sprites::RUNE, 0.6),
            Glyph::Hourglass { sand_step } => (
                sprites::HOURGLASS[usize::from(sand_step).min(sprites::HOURGLASS.len() - 1)],
                0.75,
            ),
            Glyph::Ellipsis { step } => (
                sprites::ELLIPSIS[usize::from(step).min(sprites::ELLIPSIS.len() - 1)],
                0.75,
            ),
        };
        let highlight = WHITE.faded(particle.opacity());
        let sand = SAND.faded(particle.opacity());
        let hollow = color.faded(HOLLOW_OPACITY);
        let palette = |character| match character {
            '#' => Some(color),
            '+' => Some(highlight),
            '*' => Some(sand),
            'o' => Some(hollow),
            _ => None,
        };
        self.sprite_centered(sprite, (x, y), pixel * scale, &palette);
    }

    /// The cord leaves his back, drops to the floor, and trails to its plug, prongs outward.
    fn loose_cord(&mut self, pose: &Pose, body: &Body) {
        let back = if pose.turn > CORD_TURN_MIN { -1.0 } else { 1.0 };
        let start = (
            body.center_x + back * (body.width / 2.0 - CORD_START_INSET.0),
            body.bottom + CORD_START_INSET.1,
        );
        let elbow = (start.0 + back * CORD_ELBOW_OFFSET, CORD_HEIGHT);
        let end = (start.0 + back * CORD_END_OFFSET, CORD_HEIGHT);
        self.bar(start, elbow, CORD_THICKNESS, LAPTOP_BASE);
        self.bar(elbow, end, CORD_THICKNESS, LAPTOP_BASE);
        let (plug_left, prong_left) = if back > 0.0 {
            (end.0, end.0 + PLUG_SIZE.0)
        } else {
            (end.0 - PLUG_SIZE.0, end.0 - PLUG_SIZE.0 - PRONG_SIZE.0)
        };
        self.rect(plug_left, 0.0, PLUG_SIZE.0, PLUG_SIZE.1, LID);
        for prong_bottom in PRONG_BOTTOMS {
            self.rect(prong_left, prong_bottom, PRONG_SIZE.0, PRONG_SIZE.1, LID);
        }
    }

    /// The badge sits on whole screen pixels with whole-pixel digit cells, so its digit keeps
    /// its shape as Clawd bobs, even at sizes where a cell would span a pixel and a half.
    fn done_badge(&mut self, body: &Body, done_badge: DoneBadge) {
        let scale = self.layout.scale_px;
        let top = body.top();
        let exact_px = self.to_screen((
            body.center_at(top) + body.width / 2.0 + DONE_BADGE_OFFSET.0,
            top + DONE_BADGE_OFFSET.1,
        ));
        let center_px = (exact_px.0.round(), exact_px.1.round());
        let center = (
            center_px.0 / scale,
            (self.layout.ground_px - center_px.1) / scale,
        );
        let rim_radius = DONE_BADGE_RADIUS + DONE_BADGE_RIM;
        self.ellipse(center, rim_radius, rim_radius, DONE_BADGE_INK);
        self.ellipse(center, DONE_BADGE_RADIUS, DONE_BADGE_RADIUS, DONE_BADGE);
        let sprite = done_badge.count_sprite();
        let cell_px = (DONE_BADGE_DIGIT_PIXEL * scale).round().max(1.0);
        let left_px = (center_px.0 - to_f32(sprites::width(sprite)) * cell_px / 2.0).round();
        let bottom_px = (center_px.1 + to_f32(sprites::height(sprite)) * cell_px / 2.0).round();
        self.sprite(
            sprite,
            (left_px / scale, (self.layout.ground_px - bottom_px) / scale),
            cell_px / scale,
            &|character| (character == '#').then_some(DONE_BADGE_INK),
        );
    }
}

fn nail_x(anchor_x: f32, side: Side) -> f32 {
    anchor_x + side.sign() * NAIL_OFFSET
}

pub fn arm_index(side: Side) -> usize {
    match side {
        Side::Left => 0,
        Side::Right => 1,
    }
}

fn small_to_f32(value: u32) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "line counts are small and clamped at zero"
)]
fn float_to_u32(value: f32) -> u32 {
    value.max(0.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::{BODY_HEIGHT, LEG_HEIGHT};

    fn paint(layout: Layout, scene: &Scene) -> Canvas {
        let mut canvas = Canvas::new(layout.width_px, layout.height_px);
        paint_into(layout, scene, &mut canvas);
        canvas
    }

    fn standing() -> Pose {
        Pose {
            x: 20.0,
            lift: 0.0,
            squash: 0.0,
            lean: 0.0,
            gaze: (0.0, 0.0),
            turn: 0.0,
            eyes: Eyes::Open,
            eye_openness: 1.0,
            blush: 0.0,
            arms: [Arm::REST; 2],
            leg_lifts: [0.0; 4],
            tuck: 0.0,
        }
    }

    fn body_pixels(canvas: &Canvas) -> usize {
        (0..canvas.height_px())
            .flat_map(|y| (0..canvas.width_px()).map(move |x| (x, y)))
            .filter(|&(x, y)| canvas.pixel(x, y) == BODY)
            .count()
    }

    #[test]
    fn a_frame_maps_twenty_art_pixels_to_its_height() {
        let layout = Layout::new(288, 80);

        assert!((layout.scale_px - 4.0).abs() < f32::EPSILON);
        assert!((layout.width_art() - 72.0).abs() < f32::EPSILON);
    }

    #[test]
    fn surf_water_follows_clawd_with_a_screen_pixel_margin_and_clips_at_edges() {
        for (height_px, screen_scale, center_x, span) in [
            (120, 1.0, 40.0, 146..334),
            (120, 1.0, 60.25, 268..456),
            (120, 1.0, 10.0, 0..154),
            (120, 1.0, 70.0, 326..480),
            (120, 2.0, 40.0, 166..314),
            (120, 3.0, 40.0, 173..307),
            (120, 4.0, 40.0, 176..304),
            (120, 4.0, 10.0, 0..124),
            (120, 4.0, 70.0, 356..480),
            (80, 1.0, 60.0, 164..316),
        ] {
            let layout = Layout {
                screen_scale,
                ..Layout::new(480, height_px)
            };
            for (look, wave_phase) in [Look::Classic, Look::Radio]
                .into_iter()
                .flat_map(|look| [0.0, 1.5, 3.0].map(|phase| (look, phase)))
            {
                let canvas = paint(
                    layout,
                    &Scene {
                        look,
                        pose: Pose {
                            x: center_x,
                            lift: 2.0,
                            ..standing()
                        },
                        prop: Some(Prop::Surf { wave_phase }),
                        particles: &[],
                        done_badge: None,
                        is_unplugged: false,
                    },
                );
                let water: Vec<_> = (0..canvas.width_px())
                    .filter(|&x| canvas.pixel(x, height_px - 1) == WATER)
                    .collect();
                assert_eq!(water, span.clone().collect::<Vec<_>>());
                assert!(
                    (0..canvas.width_px())
                        .filter(|x| !span.contains(x))
                        .all(|x| (0..canvas.height_px())
                            .all(|y| ![WATER, FOAM].contains(&canvas.pixel(x, y))))
                );
            }
        }
    }

    #[test]
    fn clawd_stands_with_the_logos_proportions() {
        let layout = Layout::new(288, 80);
        let canvas = paint(
            layout,
            &Scene {
                look: Look::Classic,
                pose: standing(),
                prop: None,
                particles: &[],
                done_badge: None,
                is_unplugged: false,
            },
        );

        let body_area_art = BODY_WIDTH * BODY_HEIGHT - 2.0 * 2.0;
        let limbs_area_art = 2.0 * ARM_SIZE * ARM_SIZE + 4.0 * 2.0;
        let expected_px = (body_area_art + limbs_area_art) * layout.scale_px * layout.scale_px;
        assert!((to_f32(body_pixels(&canvas)) - expected_px).abs() < 1.0);
        let eye_row = 80 - 4 - 4 * 7 + 2;
        assert_eq!(canvas.pixel(4 * 16 + 2, eye_row), EYE);
    }

    #[test]
    fn a_lost_server_trails_a_cord_from_clawds_back_to_a_plug_on_the_floor() {
        let layout = Layout::new(288, 80);
        let plug_pixels = |turn: f32, is_unplugged: bool| -> Vec<(usize, usize)> {
            let canvas = paint(
                layout,
                &Scene {
                    look: Look::Radio,
                    pose: Pose { turn, ..standing() },
                    prop: None,
                    particles: &[],
                    done_badge: None,
                    is_unplugged,
                },
            );
            (0..canvas.height_px())
                .flat_map(|y| (0..canvas.width_px()).map(move |x| (x, y)))
                .filter(|&(x, y)| canvas.pixel(x, y) == LID)
                .collect()
        };
        let body_left_px = (standing().x - BODY_WIDTH / 2.0) * layout.scale_px;
        let body_right_px = (standing().x + BODY_WIDTH / 2.0) * layout.scale_px;
        let floor_top_px = layout.ground_px - PLUG_SIZE.1 * layout.scale_px;

        assert_eq!(plug_pixels(0.0, false), Vec::new());
        for (turn, is_behind) in [
            (
                0.0,
                Box::new(|x: f32| x > body_right_px) as Box<dyn Fn(f32) -> bool>,
            ),
            (0.8, Box::new(|x: f32| x < body_left_px)),
        ] {
            let pixels = plug_pixels(turn, true);
            assert_ne!(pixels, Vec::new(), "{turn}");
            assert!(
                pixels
                    .iter()
                    .all(|&(x, y)| is_behind(to_f32(x)) && to_f32(y) >= floor_top_px),
                "{turn}"
            );
        }
    }

    #[test]
    fn a_done_badge_sits_off_clawds_top_right_corner_clear_of_his_eyes() {
        let layout = Layout::new(288, 80);
        let painted = |done_badge| {
            paint(
                layout,
                &Scene {
                    look: Look::Classic,
                    pose: standing(),
                    prop: None,
                    particles: &[],
                    done_badge,
                    is_unplugged: false,
                },
            )
        };
        let badge_pixels = |canvas: &Canvas| -> Vec<(usize, usize)> {
            (0..canvas.height_px())
                .flat_map(|y| (0..canvas.width_px()).map(move |x| (x, y)))
                .filter(|&(x, y)| canvas.pixel(x, y) == DONE_BADGE)
                .collect()
        };

        let badged = painted(DoneBadge::new(2));

        assert_eq!(badge_pixels(&painted(None)), Vec::new());
        assert_eq!(DoneBadge::new(0), None);
        let body_right_px = (standing().x + BODY_WIDTH / 2.0) * layout.scale_px;
        let body_top_px = layout.ground_px - (LEG_HEIGHT + BODY_HEIGHT) * layout.scale_px;
        let pixels = badge_pixels(&badged);
        assert_ne!(pixels, Vec::new());
        assert!(pixels.iter().any(|&(x, _)| to_f32(x) > body_right_px));
        assert!(pixels.iter().any(|&(_, y)| to_f32(y) < body_top_px));
        let eye_pixels = |canvas: &Canvas| {
            (0..canvas.height_px())
                .flat_map(|y| (0..canvas.width_px()).map(move |x| (x, y)))
                .filter(|&(x, y)| canvas.pixel(x, y) == EYE)
                .count()
        };
        assert_eq!(eye_pixels(&badged), eye_pixels(&painted(None)));
        assert_eq!(
            DoneBadge::new(12).map(DoneBadge::count_sprite),
            DoneBadge::new(10).map(DoneBadge::count_sprite)
        );
        assert_ne!(
            DoneBadge::new(9).map(DoneBadge::count_sprite),
            DoneBadge::new(10).map(DoneBadge::count_sprite)
        );
    }

    #[test]
    fn a_done_badge_keeps_its_shape_as_clawd_bobs_at_every_size_and_look() {
        let badge_shape = |canvas: &Canvas| -> Vec<(usize, usize, bool)> {
            let pixels: Vec<(usize, usize, bool)> = (0..canvas.height_px())
                .flat_map(|y| (0..canvas.width_px()).map(move |x| (x, y)))
                .filter_map(|(x, y)| match canvas.pixel(x, y) {
                    DONE_BADGE => Some((x, y, false)),
                    DONE_BADGE_INK => Some((x, y, true)),
                    _ => None,
                })
                .collect();
            let (left, top) = pixels
                .iter()
                .fold((usize::MAX, usize::MAX), |(left, top), &(x, y, _)| {
                    (left.min(x), top.min(y))
                });
            pixels
                .into_iter()
                .map(|(x, y, is_ink)| (x - left, y - top, is_ink))
                .collect()
        };
        let badged = |layout, look, lift| {
            paint(
                layout,
                &Scene {
                    look,
                    pose: Pose { lift, ..standing() },
                    prop: None,
                    particles: &[],
                    done_badge: DoneBadge::new(3),
                    is_unplugged: false,
                },
            )
        };
        let cases = [60, 80, 120]
            .into_iter()
            .flat_map(|height_px| [Look::Classic, Look::Radio].map(|look| (height_px, look)));
        for (height_px, look) in cases {
            let layout = Layout::new(480, height_px);
            let resting = badge_shape(&badged(layout, look, 0.0));

            assert_ne!(resting, Vec::new());
            for lift in [0.1, 0.25, 0.5] {
                assert_eq!(
                    badge_shape(&badged(layout, look, lift)),
                    resting,
                    "{look:?} at {height_px} px lifted {lift}"
                );
            }
        }
    }

    #[test]
    fn a_squash_keeps_clawds_body_area() {
        let layout = Layout::new(288, 80);
        let squashed = Pose {
            squash: 0.25,
            arms: [Arm::REST; 2],
            ..standing()
        };
        let upright = body_pixels(&paint(
            layout,
            &Scene {
                look: Look::Classic,
                pose: standing(),
                prop: None,
                particles: &[],
                done_badge: None,
                is_unplugged: false,
            },
        ));
        let flattened = body_pixels(&paint(
            layout,
            &Scene {
                look: Look::Classic,
                pose: squashed,
                prop: None,
                particles: &[],
                done_badge: None,
                is_unplugged: false,
            },
        ));

        let ratio = to_f32(flattened) / to_f32(upright);
        assert!((0.9..1.1).contains(&ratio), "area ratio {ratio}");
    }
}
