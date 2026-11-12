//! Clawd's parts: the Claude Code logo's box on the art pixel grid, lit along his top row and
//! shaded along his bottom. Facing a side, his eyes slide toward it and his far arm tucks behind
//! him; nothing is projected.

use super::{BLUSH, BODY, BODY_LIGHT, BODY_SHADE, Cell, EYE, WHITE};
use crate::pose::{Arm, BodyBox, Eyes, Facing, Legs, Pose, Side};

/// Each leg's column from his middle line.
const LEG_COLUMNS: [i32; 4] = [-5, -3, 2, 4];

/// Every pixel of Clawd in this pose, before his outline.
pub(super) fn cells(pose: &Pose) -> Vec<Cell> {
    let body = pose.body_box();
    let mut cells = Vec::with_capacity(160);
    legs(pose, &mut cells);
    if let Some(stub) = far_arm_stub(pose, &body) {
        cells.extend(stub);
    }
    for row in body.bottom..body.top() {
        let color = if row == body.top() - 1 {
            BODY_LIGHT
        } else if row == body.bottom {
            BODY_SHADE
        } else {
            BODY
        };
        cells.extend((body.left..body.right()).map(|column| (column, row, color)));
    }
    face(pose, &body, &mut cells);
    for side in [Side::Left, Side::Right] {
        if is_tucked_behind(pose, side) {
            continue;
        }
        for (column, row) in arm_cells(pose, &body, side) {
            let color = if body.contains((column, row)) {
                BODY_SHADE
            } else {
                BODY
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

fn legs(pose: &Pose, cells: &mut Vec<Cell>) {
    let lift = i32::from(pose.lift);
    for (index, column) in LEG_COLUMNS.into_iter().enumerate() {
        let is_lifted = match pose.legs {
            Legs::Stand => false,
            Legs::StepA => index % 2 == 0,
            Legs::StepB => index % 2 == 1,
            Legs::Kick => index == 1 || index == 2,
            Legs::Tucked => return,
        };
        let rows = if is_lifted { 1..2 } else { 0..2 };
        cells.extend(rows.map(|row| (pose.x + column, lift + row, BODY_SHADE)));
    }
}

/// Turned to a side, a resting far arm stays out of sight but for a sliver behind him.
fn is_tucked_behind(pose: &Pose, side: Side) -> bool {
    pose.facing.side().is_some_and(|facing| {
        facing != side && matches!(pose.arms[side.index()], Arm::Rest | Arm::Low)
    })
}

fn far_arm_stub(pose: &Pose, body: &BodyBox) -> Option<[Cell; 2]> {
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
    Some([(column, row, BODY_SHADE), (column, row + 1, BODY_SHADE)])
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
            [2 + glance, body.width - 3 + glance]
        }
    }
}

fn face(pose: &Pose, body: &BodyBox, cells: &mut Vec<Cell>) {
    let eye_top = body.top() - 3 + pose.gaze.1.offset();
    for (index, column) in eye_columns(pose, body).into_iter().enumerate() {
        let inward = if index == 0 { 1 } else { -1 };
        let column = body.left + column;
        eye(pose, (column, eye_top), inward, cells);
        if pose.blush {
            cells.push((column - inward, eye_top - 2, BLUSH));
        }
    }
}

/// An eye whose top pixel stands at `top`; `inward` points toward the other eye.
fn eye(pose: &Pose, (column, top): (i32, i32), inward: i32, cells: &mut Vec<Cell>) {
    let ink = |cells: &mut Vec<Cell>, points: &[(i32, i32)]| {
        cells.extend(points.iter().map(|&(x, y)| (x, y, EYE)));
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
