//! Pixel bitmaps, top row first, one character per art pixel: `.` is transparent and every other
//! character names a palette entry of whoever draws the sprite.

pub type Sprite = &'static [&'static str];

pub const EXCLAIM: Sprite = &["##", "##", "##", "##", "..", "##"];
pub const EXCLAIM_BIG: Sprite = &["###", "###", "###", "###", "...", "###"];
pub const QUESTION: Sprite = &[".##.", "#..#", "...#", "..#.", "....", "..#."];
pub const SMALL_Z: Sprite = &["###", "..#", ".#.", "###"];
pub const BIG_Z: Sprite = &["####", "...#", "..#.", ".#..", "####"];
pub const NOTE: Sprite = &[".##", ".#.", "##.", "##."];
pub const HEART: Sprite = &["##.##", "#####", ".###.", "..#.."];
pub const HEART_SMALL: Sprite = &["#.#", "###", ".#."];
pub const SPARKLE: Sprite = &["..#..", "..#..", "##.##", "..#..", "..#.."];
pub const TWINKLE: Sprite = &[".#.", "###", ".#."];
pub const DOT: Sprite = &["#"];
pub const DASH: Sprite = &["##"];
pub const SWEAT: Sprite = &[".#", "##"];
pub const RUNE: Sprite = &["#.#", ".#.", "#.."];
/// The plank's nail head and the shaft under it are drawn apart; this is the head.
pub const NAIL_HEAD: Sprite = &["###"];
/// A plug lying on the floor, prongs outward to the right: `#` its body, `+` the prongs.
pub const PLUG: Sprite = &["##+", "##.", "##+"];
pub const PROMPT: Sprite = &["#....", ".#...", "#..##"];
pub const ANTENNA: Sprite = &[".o.", "###", ".|.", ".|."];
pub const LEAVES: Sprite = &[".....++", "#++.+##", ".#####.", "...#..."];

/// A count on the done badge: the digits one to nine, then a plus for ten or more.
pub const BADGE_COUNTS: [Sprite; 10] = [
    &[".#.", "##.", ".#.", ".#.", "###"],
    &["##.", "..#", ".#.", "#..", "###"],
    &["##.", "..#", ".#.", "..#", "##."],
    &["#.#", "#.#", "###", "..#", "..#"],
    &["###", "#..", "##.", "..#", "##."],
    &[".##", "#..", "###", "#.#", "###"],
    &["###", "..#", ".#.", ".#.", ".#."],
    &["###", "#.#", "###", "#.#", "###"],
    &["###", "#.#", "###", "..#", "##."],
    &["...", ".#.", "###", ".#.", "..."],
];

/// The thinking ellipsis as its dots fill from the left, then empty from the left: `o` an empty
/// dot.
pub const ELLIPSIS: [Sprite; 6] = [
    &["o.o.o"],
    &["#.o.o"],
    &["#.#.o"],
    &["#.#.#"],
    &["o.#.#"],
    &["o.o.#"],
];

/// The hourglass as its sand runs down, `*` the sand: full on top, two steps, then all below.
pub const HOURGLASS: [Sprite; 4] = [
    &[
        "#####", "#***#", ".#*#.", "..#..", ".#.#.", "#...#", "#####",
    ],
    &[
        "#####", "#...#", ".#*#.", "..#..", ".#.#.", "#.*.#", "#####",
    ],
    &[
        "#####", "#...#", ".#.#.", "..#..", ".#*#.", "#***#", "#####",
    ],
    &[
        "#####", "#...#", ".#.#.", "..#..", ".#.#.", "#***#", "#####",
    ],
];
/// The hourglass halfway through turning over, on its side.
pub const HOURGLASS_TURNING: Sprite = &["#.....#", "##...##", "#*#.#*#", "##...##", "#.....#"];

/// Each column a pixel paints, as (column, row from the bottom, character).
pub fn cells(sprite: Sprite) -> impl Iterator<Item = (i32, i32, char)> {
    let height = i32::try_from(sprite.len()).unwrap_or(0);
    (0_i32..).zip(sprite.iter()).flat_map(move |(row, line)| {
        (0_i32..)
            .zip(line.chars())
            .filter(|(_, character)| *character != '.')
            .map(move |(column, character)| (column, height - 1 - row, character))
    })
}

pub fn width(sprite: Sprite) -> i32 {
    sprite
        .iter()
        .map(|row| i32::try_from(row.len()).unwrap_or(0))
        .max()
        .unwrap_or(0)
}

pub fn height(sprite: Sprite) -> i32 {
    i32::try_from(sprite.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_count_rows_up_from_the_bottom() {
        let painted: Vec<(i32, i32, char)> = cells(&["#.", ".+"]).collect();

        assert_eq!(painted, [(0, 1, '#'), (1, 0, '+')]);
    }

    #[test]
    fn every_hourglass_step_and_badge_count_keeps_one_size() {
        for sprite in HOURGLASS {
            assert_eq!((width(sprite), height(sprite)), (5, 7));
        }
        for sprite in BADGE_COUNTS {
            assert_eq!((width(sprite), height(sprite)), (3, 5));
        }
    }
}
