//! Mimo's three looks share the same arms, expressions and pose geometry.

use mimux_wire::pet::PetLook;

use super::{BLUSH, Cell, WHITE};
use crate::{
    canvas::Rgba,
    pose::{Arm, BodyBox, Eyes, Facing, Legs, Pose, Side},
    sprites,
};

pub(super) const RADIO_EYE: Rgba = Rgba::rgb(0x87, 0xff, 0xf4);
const CREAM: Rgba = Rgba::rgb(0xff, 0xed, 0xcd);
const GOLD: Rgba = Rgba::rgb(0xff, 0xb7, 0x42);
const VISOR: Rgba = Rgba::rgb(0x30, 0x28, 0x49);

struct Colors {
    body: Rgba,
    shade: Rgba,
    light: Rgba,
    eyes: Rgba,
}

impl From<PetLook> for Colors {
    fn from(look: PetLook) -> Self {
        match look {
            PetLook::VioletRadioBot => Self {
                body: Rgba::rgb(0x99, 0x80, 0xf5),
                shade: Rgba::rgb(0x62, 0x4d, 0xc8),
                light: Rgba::rgb(0xcb, 0xba, 0xff),
                eyes: RADIO_EYE,
            },
            PetLook::MintSprout => Self {
                body: Rgba::rgb(0x48, 0xd6, 0xbd),
                shade: Rgba::rgb(0x20, 0x8f, 0xa0),
                light: Rgba::rgb(0xa2, 0xff, 0xe0),
                eyes: Rgba::rgb(0x14, 0x25, 0x38),
            },
            PetLook::CoralOwl => Self {
                body: Rgba::rgb(0xee, 0x73, 0x61),
                shade: Rgba::rgb(0x98, 0x3d, 0x59),
                light: Rgba::rgb(0xff, 0xa7, 0x77),
                eyes: Rgba::rgb(0x32, 0x23, 0x42),
            },
        }
    }
}

fn draw_body(look: PetLook, body: &BodyBox, colors: &Colors, cells: &mut Vec<Cell>) {
    let middle = body.left + body.width / 2;
    let top = body.top() - 1;
    for row in body.bottom..=top {
        let down = top - row;
        let up = row - body.bottom;
        let trim = match (down, up) {
            (0, _) => 3,
            (1, _) | (_, 0) => 1,
            _ => 0,
        };
        for column in body.left + trim..body.right() - trim {
            let edge = (column - body.left).min(body.right() - column - 1);
            let x = column - middle;
            let face = down >= 2 && up > 0 && edge > 0;
            let color = match look {
                PetLook::MintSprout if up == 1 && edge > 2 => colors.light,
                PetLook::CoralOwl
                    if (face && (down > 2 || !(-1..=0).contains(&x)))
                        || (down == 1 && edge == 2) =>
                {
                    CREAM
                }
                PetLook::VioletRadioBot if face && (down < 5 || edge > 1) => VISOR,
                _ if up == 0 || edge == 0 => colors.shade,
                _ if down == 0 || (down == 1 && edge < 3) => colors.light,
                _ => colors.body,
            };
            cells.push((column, row, color));
        }
    }
    match look {
        PetLook::MintSprout => {
            cells.extend(sprites::cells(sprites::LEAVES).map(|(x, y, key)| {
                let leaf = if key == '+' {
                    Rgba::rgb(0xb4, 0xea, 0x63)
                } else {
                    Rgba::rgb(0x39, 0x9b, 0x62)
                };
                (middle - 4 + x, top + 1 + y, leaf)
            }));
        }
        PetLook::CoralOwl => {
            for (corner, inward) in [(body.left, 1), (body.right() - 1, -1)] {
                cells.extend([
                    (corner, top + 1, colors.light),
                    (corner, top, colors.body),
                    (corner + inward, top, colors.body),
                    (corner, top - 1, colors.body),
                    (corner + inward, top - 1, colors.shade),
                    (corner + 2 * inward, top - 1, colors.body),
                ]);
            }
        }
        PetLook::VioletRadioBot => {
            cells.extend(sprites::cells(sprites::ANTENNA).map(|(x, y, key)| {
                let color = match key {
                    'o' => CREAM,
                    '#' => GOLD,
                    _ => colors.shade,
                };
                (middle - 1 + x, top + 1 + y, color)
            }));
        }
    }
}

/// Each leg's column from his middle line.
const LEG_COLUMNS: [i32; 4] = [-4, -3, 2, 3];

/// Every pixel of Mimo in this pose, before his outline.
pub(super) fn cells(pose: &Pose, look: PetLook) -> Vec<Cell> {
    let body = pose.body_box();
    let mut cells = Vec::with_capacity(160);
    let colors = Colors::from(look);
    legs(pose, colors.shade, &mut cells);
    if let Some(stub) = far_arm_stub(pose, &body, colors.shade) {
        cells.extend(stub);
    }
    draw_body(look, &body, &colors, &mut cells);
    face(pose, &body, look, colors.eyes, &mut cells);
    for side in [Side::Left, Side::Right] {
        if is_tucked_behind(pose, side) {
            continue;
        }
        for (column, row) in arm_cells(pose, &body, side) {
            let color = if body.contains((column, row)) {
                colors.shade
            } else {
                colors.body
            };
            cells.push((column, row, color));
        }
    }
    cells
}

/// Where the hand on `side` ends, for whatever it holds.
pub(super) fn hand(pose: &Pose, side: Side) -> (i32, i32) {
    let body = pose.body_box();
    arm_cells(pose, &body, side)
        .last()
        .copied()
        .unwrap_or((body.left, body.bottom + 2))
}

fn legs(pose: &Pose, shade: Rgba, cells: &mut Vec<Cell>) {
    let lift = i32::from(pose.lift);
    for (index, column) in LEG_COLUMNS.into_iter().enumerate() {
        let is_lifted = match pose.legs {
            Legs::Stand => false,
            Legs::StepA => index < 2,
            Legs::StepB => index >= 2,
            Legs::Kick => true,
            Legs::Tucked => return,
        };
        let rows = if is_lifted { 1..2 } else { 0..2 };
        cells.extend(rows.map(|row| (pose.x + column, lift + row, shade)));
    }
}

/// Turned to a side, a resting far arm stays out of sight but for a sliver behind him.
fn is_tucked_behind(pose: &Pose, side: Side) -> bool {
    pose.facing.side().is_some_and(|facing| {
        facing != side && matches!(pose.arms[side.index()], Arm::Rest | Arm::Low)
    })
}

fn far_arm_stub(pose: &Pose, body: &BodyBox, shade: Rgba) -> Option<[Cell; 2]> {
    let facing = pose.facing.side()?;
    let far = facing.opposite();
    if !is_tucked_behind(pose, far) {
        return None;
    }
    let column = match far {
        Side::Left => body.left - 1,
        Side::Right => body.right(),
    };
    let row = body.bottom
        + if pose.arms[far.index()] == Arm::Low {
            1
        } else {
            2
        };
    Some([(column, row, shade), (column, row + 1, shade)])
}

/// The arm on `side`, its hand last.
fn arm_cells(pose: &Pose, body: &BodyBox, side: Side) -> Vec<(i32, i32)> {
    let top = body.height - 1;
    let out_from_body: &[(i32, i32)] = match pose.arms[side.index()] {
        Arm::Rest => &[(0, 2), (0, 3), (1, 3), (1, 2)],
        Arm::Low => &[(0, 2), (0, 1), (1, 2), (1, 1)],
        Arm::Raise => &[(0, 4), (0, 5), (1, 4), (1, 5)],
        Arm::Up => &[(0, top - 1), (1, top - 1), (0, top), (1, top), (1, top + 1)],
        Arm::Upright => &[(0, top), (1, top), (1, top + 1), (2, top + 1), (2, top + 2)],
        Arm::Point => &[
            (0, top - 1),
            (1, top - 1),
            (1, top),
            (1, top + 1),
            (1, top + 2),
            (1, top + 3),
        ],
        Arm::Out => &[(0, 2), (0, 3), (1, 2), (1, 3), (2, 3), (2, 2)],
        Arm::Shrug => &[(0, 2), (1, 2), (1, 3), (2, 3), (2, 4)],
        Arm::Reach => &[
            (0, 2),
            (0, 3),
            (1, 2),
            (1, 3),
            (2, 2),
            (2, 3),
            (3, 3),
            (3, 2),
        ],
        Arm::Press => &[
            (0, 2),
            (1, 2),
            (0, 3),
            (1, 3),
            (2, 2),
            (3, 2),
            (2, 1),
            (3, 1),
        ],
        Arm::Hold => &[(0, 3), (1, 3), (0, 4), (1, 4), (2, 5), (2, 4)],
    };
    out_from_body
        .iter()
        .map(|&(out, row)| {
            let column = match side {
                Side::Left => body.left - 1 - out,
                Side::Right => body.right() + out,
            };
            (column, body.bottom + row)
        })
        .collect()
}

/// His eyes' columns, counted from the body's left edge.
fn eye_columns(pose: &Pose, body: &BodyBox) -> [i32; 2] {
    match pose.facing {
        Facing::Right => [body.width - 5, body.width - 2],
        Facing::Left => [1, 4],
        Facing::Front => {
            let glance = pose.gaze.0.offset();
            let inset = if body.width < 12 { 2 } else { 3 };
            [inset + glance, body.width - 1 - inset + glance]
        }
    }
}

fn face(pose: &Pose, body: &BodyBox, look: PetLook, ink: Rgba, cells: &mut Vec<Cell>) {
    let eye_top = body.top() - 4 + pose.gaze.1.offset();
    let columns = eye_columns(pose, body);
    if look == PetLook::CoralOwl {
        let beak = body.left + i32::midpoint(columns[0], columns[1]);
        cells.extend([(beak, eye_top - 1, GOLD), (beak + 1, eye_top - 1, GOLD)]);
    }
    for (index, column) in columns.into_iter().enumerate() {
        let inward = if index == 0 { 1 } else { -1 };
        let column = body.left + column;
        eye(pose, (column, eye_top), inward, ink, cells);
        if pose.blush {
            cells.push((column - inward, eye_top - 2, BLUSH));
        }
    }
}

/// An eye whose top pixel stands at `top`; `inward` points toward the other eye.
fn eye(pose: &Pose, (column, top): (i32, i32), inward: i32, color: Rgba, cells: &mut Vec<Cell>) {
    let ink = |cells: &mut Vec<Cell>, points: &[(i32, i32)]| {
        cells.extend(points.iter().map(|&(x, y)| (x, y, color)));
    };
    match pose.eyes {
        Eyes::Open => ink(cells, &[(column, top), (column, top - 1)]),
        Eyes::Half => ink(cells, &[(column, top - 1)]),
        Eyes::Closed => ink(cells, &[(column, top - 1), (column + inward, top - 1)]),
        Eyes::Happy => ink(
            cells,
            &[(column - 1, top - 1), (column, top), (column + 1, top - 1)],
        ),
        Eyes::Wide if pose.facing != Facing::Front => {
            ink(
                cells,
                &[(column, top + 1), (column, top), (column, top - 1)],
            );
        }
        Eyes::Wide => {
            for row in [top + 1, top, top - 1] {
                ink(cells, &[(column, row), (column + inward, row)]);
            }
            cells.push((column, top + 1, WHITE));
        }
        Eyes::Dizzy => ink(
            cells,
            &[
                (column - 1, top + 1),
                (column + 1, top + 1),
                (column, top),
                (column - 1, top - 1),
                (column + 1, top - 1),
            ],
        ),
    }
}
