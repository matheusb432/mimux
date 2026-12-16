//! Mimo's props, his cord, his done badge, and his marks, each on the art pixel grid.

use mimux_wire::pet::PetLook;

use super::{Cell, DONE_BADGE, DONE_BADGE_INK, SAND, mimo};
use crate::{
    canvas::Rgba,
    marks::{Anchor, Mark},
    pose::{Cover, Facing, Lid, Page, Pose, Prop, STAGE_HEIGHT, Side, Swing, wave_height},
    sprites::{self, Sprite},
};

const LID: Rgba = Rgba::rgb(0xb9, 0xbd, 0xc7);
const LAPTOP_BASE: Rgba = Rgba::rgb(0x5f, 0x64, 0x6e);
const KEYCAP: Rgba = Rgba::rgb(0x9a, 0x9e, 0xa8);
const KEY_LIT: Rgba = Rgba::rgb(0xff, 0xf4, 0xd6);
const SCREEN_GLOW: Rgba = Rgba::rgb(0xc4, 0xec, 0xff);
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
const FOAM: Rgba = Rgba::rgb(0xa9, 0xdc, 0xf5);
const BOARD: Rgba = Rgba::rgb(0xf2, 0xe8, 0xd5);
const CORD: Rgba = Rgba::rgb(0x6b, 0x70, 0x7a);
/// An empty dot of the thinking ellipsis.
const HOLLOW: Rgba = Rgba::rgb(0x5d, 0x5d, 0x6b);

/// Art pixels a prop's part covers, which take one color.
type Points = Vec<(i32, i32)>;

/// How far the water reaches either side of his middle while he surfs.
pub(super) const WATER_HALF_WIDTH: i32 = 19;
const BOOK_HALF_WIDTH: i32 = 6;
/// Where the done badge's digit stands from his middle line and his legs' top.
const BADGE_OFFSET: (i32, i32) = (10, 7);
/// How far the cord trails behind him to its plug.
const CORD_LENGTH: i32 = 8;

/// The layers a prop draws behind Mimo.
pub(super) fn behind(pose: &Pose, prop: Prop) -> Vec<Vec<Cell>> {
    match prop {
        Prop::Laptop {
            side,
            near_x,
            lid,
            lit_key,
        } => vec![laptop_on_floor(side, near_x, lid, lit_key)],
        Prop::Hammer {
            nail_x,
            nail_height,
            ..
        } => vec![plank_and_nail(nail_x, nail_height)],
        Prop::Surf { wave_phase } => vec![board(pose, wave_phase)],
        Prop::LaptopInHand { .. } | Prop::LaptopInFront { .. } | Prop::Book { .. } => Vec::new(),
    }
}

/// The layers a prop draws in front of Mimo.
pub(super) fn in_front(pose: &Pose, prop: Prop) -> Vec<Vec<Cell>> {
    match prop {
        Prop::LaptopInHand { side } => vec![laptop_in_hand(pose, side)],
        Prop::LaptopInFront { middle_x } => vec![laptop_in_front(middle_x)],
        Prop::Book {
            cover,
            page,
            line_seed,
        } => vec![book(pose, cover, page, line_seed)],
        Prop::Hammer {
            side,
            nail_x,
            nail_height,
            swing,
        } => vec![hammer(pose, side, (nail_x, nail_height), swing)],
        Prop::Laptop { .. } | Prop::Surf { .. } => Vec::new(),
    }
}

/// The surf's water, which follows him: crests of one and two pixels under a line of foam.
pub(super) fn water(pose: &Pose, wave_phase: u8) -> Vec<Cell> {
    let mut cells = Vec::new();
    for column in pose.x - WATER_HALF_WIDTH..pose.x + WATER_HALF_WIDTH {
        let height = wave_height(column, wave_phase);
        cells.extend((-1..height).map(|row| (column, row, WATER)));
        cells.push((column, height, FOAM));
    }
    cells
}

fn sprite_cells(
    sprite: Sprite,
    (left, bottom): (i32, i32),
    palette: impl Fn(char) -> Rgba,
) -> Vec<Cell> {
    sprites::cells(sprite)
        .map(|(column, row, character)| (left + column, bottom + row, palette(character)))
        .collect()
}

/// Mirrors a column drawn for the right side about `origin` when the prop stands on the left.
fn toward(side: Side, origin: i32, offset: i32) -> i32 {
    match side {
        Side::Right => origin + offset,
        Side::Left => origin - 1 - offset,
    }
}

/// A laptop seen side on, its screen toward Mimo: its keys run away from him from `near_x`, and
/// the lid rises from the far end, leaning away.
fn laptop_on_floor(side: Side, near_x: i32, lid: Lid, lit_key: Option<u8>) -> Vec<Cell> {
    let rows: Sprite = match lid {
        Lid::Shut => &["LLLLLL", "BBBBBB"],
        Lid::Open => &[
            ".....GL", ".....GL", "....GL.", "....GL.", "K.K.GL.", "BBBBBB.",
        ],
    };
    let lit_column = lit_key
        .filter(|_| lid == Lid::Open)
        .map(|key| i32::from(key) * 2);
    sprites::cells(rows)
        .map(|(column, row, character)| {
            let color = match character {
                'L' => LID,
                'G' => SCREEN_GLOW,
                'K' if lit_column == Some(column) => KEY_LIT,
                'K' => KEYCAP,
                _ => LAPTOP_BASE,
            };
            (toward(side, near_x, column), row, color)
        })
        .collect()
}

fn laptop_in_hand(pose: &Pose, side: Side) -> Vec<Cell> {
    let (hand_x, hand_y) = mimo::hand(pose, side);
    (0..6)
        .flat_map(|column| {
            let x = toward(side, hand_x + i32::from(side == Side::Left), column);
            [(x, hand_y + 1, LAPTOP_BASE), (x, hand_y + 2, LID)]
        })
        .collect()
}

/// A laptop seen from behind, in front of him: its lid shows its back with a terminal prompt.
fn laptop_in_front(middle_x: i32) -> Vec<Cell> {
    let mut cells: Vec<Cell> = (middle_x - 8..middle_x + 8)
        .map(|x| (x, 0, LAPTOP_BASE))
        .collect();
    for row in 1..5 {
        cells.extend((middle_x - 6..middle_x + 6).map(|x| (x, row, LID)));
    }
    cells.extend(sprite_cells(sprites::PROMPT, (middle_x - 2, 2), |_| {
        super::OUTLINE
    }));
    cells
}

/// An open book held low in front of his body, under his eyes, its pages lined with words, or a
/// grimoire's with runes, a page turning over from right to left.
fn book(pose: &Pose, cover: Cover, page: Page, line_seed: u32) -> Vec<Cell> {
    let (cover_color, page_color) = match cover {
        Cover::Book => (BOOK_COVER, PAGE),
        Cover::Grimoire => (GRIMOIRE_COVER, GRIMOIRE_PAGE),
    };
    let bottom = i32::from(pose.lift) + 1;
    let left = pose.x - BOOK_HALF_WIDTH;
    let mut cells = Vec::new();
    for row in bottom..bottom + 4 {
        cells.extend((left..left + 2 * BOOK_HALF_WIDTH).map(|x| (x, row, cover_color)));
    }
    let pages = [
        (left + 1, pose.x - 1),
        (pose.x + 1, pose.x + BOOK_HALF_WIDTH - 1),
    ];
    for (index, (page_left, page_right)) in pages.into_iter().enumerate() {
        for row in bottom + 1..bottom + 3 {
            cells.extend((page_left..page_right).map(|x| (x, row, page_color)));
        }
        for (line, row) in [bottom + 2, bottom + 1].into_iter().enumerate() {
            let seed = line_seed.wrapping_add(u32::try_from(index * 2 + line).unwrap_or(0));
            let length = 2 + i32::try_from(seed % 3).unwrap_or(0);
            if cover == Cover::Grimoire {
                cells.extend(
                    (0..length)
                        .step_by(2)
                        .map(|step| (page_left + step, row, GRIMOIRE_COVER)),
                );
            } else {
                cells.extend((0..length).map(|step| (page_left + step, row, INK)));
            }
        }
    }
    let turning: Vec<(i32, i32)> = match page {
        Page::Still => Vec::new(),
        Page::Lifting => (pose.x + 2..pose.x + BOOK_HALF_WIDTH - 1)
            .map(|x| (x, bottom + 4))
            .collect(),
        Page::Upright => (bottom + 1..bottom + 7).map(|row| (pose.x, row)).collect(),
        Page::Falling => (left + 1..pose.x - 2).map(|x| (x, bottom + 4)).collect(),
    };
    cells.extend(turning.into_iter().map(|(x, y)| (x, y, TURNING_PAGE)));
    cells
}

fn plank_and_nail(nail_x: i32, nail_height: u8) -> Vec<Cell> {
    let height = i32::from(nail_height);
    let mut cells: Vec<Cell> = (nail_x - 4..nail_x + 5).map(|x| (x, 0, PLANK)).collect();
    cells.extend((1..=height).map(|row| (nail_x, row, STEEL)));
    cells.extend(sprite_cells(
        sprites::NAIL_HEAD,
        (nail_x - 1, height + 1),
        |_| STEEL,
    ));
    cells
}

/// The hammer in his hand on `side`: raised over his shoulder, drawn back over his head, swung
/// level, or struck down on the nail's head.
fn hammer(pose: &Pose, side: Side, (nail_x, nail_height): (i32, u8), swing: Swing) -> Vec<Cell> {
    let (hand_x, hand_y) = mimo::hand(pose, side);
    let out = side.sign();
    let (handle, head): (Points, Points) = match swing {
        Swing::Raised => (
            vec![(hand_x, hand_y + 1), (hand_x, hand_y + 2)],
            block(hand_x - 1, hand_y + 3, 3, 2),
        ),
        Swing::Back => (
            vec![(hand_x - out, hand_y + 1), (hand_x - 2 * out, hand_y + 2)],
            block(hand_x - 3 * out - i32::from(out > 0), hand_y + 1, 2, 3),
        ),
        Swing::Forward => (
            vec![(hand_x + out, hand_y), (hand_x + 2 * out, hand_y)],
            block(hand_x + 3 * out - i32::from(out < 0), hand_y - 1, 2, 3),
        ),
        Swing::Struck => {
            let head_bottom = i32::from(nail_height) + 2;
            (
                line((hand_x + out, hand_y), (nail_x - 2 * out, head_bottom)),
                block(nail_x - 1, head_bottom, 3, 2),
            )
        }
    };
    let mut cells: Vec<Cell> = handle.into_iter().map(|(x, y)| (x, y, HANDLE)).collect();
    cells.extend(head.into_iter().map(|(x, y)| (x, y, STEEL)));
    cells
}

fn block(left: i32, bottom: i32, width: i32, height: i32) -> Vec<(i32, i32)> {
    (left..left + width)
        .flat_map(|x| (bottom..bottom + height).map(move |y| (x, y)))
        .collect()
}

/// The pixels of a straight line between two pixels, both ends included.
fn line(from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
    let steps = (to.0 - from.0).abs().max((to.1 - from.1).abs());
    if steps == 0 {
        return vec![from];
    }
    (0..=steps)
        .map(|step| {
            let along = |start: i32, end: i32| {
                start + ((end - start) * step * 2 + steps).div_euclid(2 * steps)
            };
            (along(from.0, to.0), along(from.1, to.1))
        })
        .collect()
}

/// His board on the water under him, in two halves that each ride their own crest, with
/// a coral stripe down its middle.
fn board(pose: &Pose, wave_phase: u8) -> Vec<Cell> {
    let mut cells = Vec::new();
    for (start, end, probe) in [(-6, 0, -3), (0, 6, 2)] {
        let row = wave_height(pose.x + probe, wave_phase) + 1;
        cells.extend((pose.x + start..pose.x + end).map(|x| {
            let is_stripe = (-1..1).contains(&(x - pose.x));
            (x, row, if is_stripe { super::BLUSH } else { BOARD })
        }));
    }
    cells
}

/// The row a surfer's board puts his feet on, at its higher half.
pub fn board_top(x: i32, wave_phase: u8) -> i32 {
    wave_height(x - 3, wave_phase).max(wave_height(x + 2, wave_phase)) + 2
}

/// The loose cord leaves his back, steps down to the floor, and trails to its plug.
pub(super) fn loose_cord(pose: &Pose) -> Vec<Cell> {
    let body = pose.body_box();
    let back = if pose.facing == Facing::Right {
        Side::Left
    } else {
        Side::Right
    };
    let start_x = match back {
        Side::Right => body.right(),
        Side::Left => body.left - 1,
    };
    let start_y = body.bottom + 1;
    let out = back.sign();
    let mut cells: Vec<Cell> = (0..=start_y)
        .map(|step| (start_x + out * step, start_y - step, CORD))
        .collect();
    let floor_start = start_x + out * (start_y + 1);
    cells.extend((0..CORD_LENGTH).map(|step| (floor_start + out * step, 0, CORD)));
    let plug_near = floor_start + out * CORD_LENGTH;
    let plug_left = match back {
        Side::Right => plug_near,
        Side::Left => plug_near - 2,
    };
    for (column, row, character) in sprites::cells(sprites::PLUG) {
        let column = match back {
            Side::Right => column,
            Side::Left => 2 - column,
        };
        cells.push((
            plug_left + column,
            row,
            if character == '+' { STEEL } else { LID },
        ));
    }
    cells
}

/// The done badge: its count in mint on a dark backing, clear of his right side and raised arms,
/// moving as he moves or sits but not as his body squashes.
pub(super) fn done_badge(pose: &Pose, count: Sprite) -> Vec<Cell> {
    let left = pose.x + BADGE_OFFSET.0;
    let bottom = i32::from(pose.lift) + pose.legs.height() + BADGE_OFFSET.1;
    let digit = sprite_cells(count, (left, bottom), |_| DONE_BADGE);
    let mut cells = Vec::new();
    for &(x, y, _) in &digit {
        for (dx, dy) in [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ] {
            cells.push((x + dx, y + dy, DONE_BADGE_INK));
        }
    }
    cells.retain(|&(x, y, _)| !digit.iter().any(|&(dx, dy, _)| (dx, dy) == (x, y)));
    cells.extend(digit);
    cells
}

/// A mark where it stands now; a mark over his head stays whole under the stage's top.
pub(super) fn mark(pose: &Pose, look: PetLook, mark: &Mark) -> Vec<Cell> {
    let sprite = mark.glyph.sprite();
    let (x, y) = mark.position();
    let (left, bottom) = match mark.anchor {
        Anchor::World => (x, y),
        Anchor::Head => {
            let ceiling = STAGE_HEIGHT - 1 - sprites::height(sprite);
            let centered = x == -sprites::width(sprite) / 2;
            let clearance = match look {
                PetLook::CoralOwl => 0,
                PetLook::MintSprout | PetLook::VioletRadioBot => 4,
            };
            let bottom = pose.head_top() + y;
            if !centered {
                (pose.x + x, bottom.min(ceiling))
            } else if pose.head_top() + clearance < ceiling {
                (pose.x + x, (bottom + clearance).min(ceiling))
            } else {
                // Tall marks ride beside the antenna or leaves, opposite the done badge.
                (pose.x - sprites::width(sprite) - 5, bottom.min(ceiling))
            }
        }
    };
    sprite_cells(sprite, (left, bottom), |character| match character {
        'o' => HOLLOW,
        '*' => SAND,
        _ => mark.color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_steps_whole_pixels_from_end_to_end() {
        assert_eq!(line((0, 0), (3, 1)), [(0, 0), (1, 0), (2, 1), (3, 1)]);
        assert_eq!(line((2, 2), (2, 2)), [(2, 2)]);
    }

    #[test]
    fn a_laptop_on_the_left_mirrors_one_on_the_right() {
        let right = laptop_on_floor(Side::Right, 10, Lid::Open, Some(1));
        let left = laptop_on_floor(Side::Left, 10, Lid::Open, Some(1));

        let mirrored: Vec<Cell> = right
            .iter()
            .map(|&(x, y, color)| (19 - x, y, color))
            .collect();
        assert_eq!(left, mirrored);
        assert!(right.iter().any(|&(_, _, color)| color == KEY_LIT));
    }

    #[test]
    fn a_badge_backs_its_digit_without_covering_it() {
        let pose = Pose::standing(30);
        let cells = done_badge(&pose, sprites::BADGE_COUNTS[0]);
        let mint = cells.iter().filter(|cell| cell.2 == DONE_BADGE).count();

        assert_eq!(mint, 8);
        for &(x, y, color) in &cells {
            if color == DONE_BADGE {
                assert!(
                    !cells
                        .iter()
                        .any(|&(ox, oy, other)| (ox, oy) == (x, y) && other == DONE_BADGE_INK)
                );
            }
        }
    }
}
