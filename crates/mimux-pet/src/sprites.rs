//! Pixel bitmaps, top row first: `.` is transparent and every other character names a palette
//! entry of whoever draws the sprite.

pub type Sprite = &'static [&'static str];

pub const EXCLAIM: Sprite = &["##", "##", "##", "##", "..", "##"];
pub const QUESTION: Sprite = &[".##.", "#..#", "...#", "..#.", "....", "..#."];
pub const SMALL_Z: Sprite = &["###", "..#", ".#.", "###"];
pub const BIG_Z: Sprite = &["####", "...#", "..#.", ".#..", "####"];
pub const NOTE: Sprite = &[".###", ".#.#", ".#..", "##..", "##.."];
pub const SPARKLE: Sprite = &["..#..", "..#..", "##+##", "..#..", "..#.."];
pub const TWINKLE: Sprite = &[".#.", "#+#", ".#."];
pub const DOT: Sprite = &["#"];
pub const DASH: Sprite = &["###"];
pub const SWEAT: Sprite = &[".#.", "###", "###"];
pub const HEART: Sprite = &["##.##", "#####", ".###.", "..#.."];
pub const STARBURST: Sprite = &["..#..", "#.#.#", ".###.", "#.#.#", "..#.."];
pub const HAPPY_EYE: Sprite = &[".#.", "#.#"];
pub const DIZZY_EYE: Sprite = &["#.#", ".#.", "#.#"];
pub const RUNE: Sprite = &["#.#", ".#.", "#.."];
/// A count on a badge: the digits one to nine, then a plus for ten or more.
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
        "#######", ".#***#.", ".#***#.", "..#*#..", "...#...", "..#.#..", ".#...#.", ".#...#.",
        "#######",
    ],
    &[
        "#######", ".#...#.", ".#***#.", "..#*#..", "...#...", "..#.#..", ".#...#.", ".#***#.",
        "#######",
    ],
    &[
        "#######", ".#...#.", ".#...#.", "..#*#..", "...#...", "..#.#..", ".#***#.", ".#***#.",
        "#######",
    ],
    &[
        "#######", ".#...#.", ".#...#.", "..#.#..", "...#...", "..#*#..", ".#***#.", ".#***#.",
        "#######",
    ],
];

/// The plug of mimux-gui's lost-server panel, in Clawd's pixels.
pub const PLUG: Sprite = &[
    "..#...#..",
    "..#...#..",
    "..#...#..",
    "#########",
    "#########",
    "#########",
    "#########",
    ".#######.",
    "...###...",
    "....#....",
    "....#....",
    "....#....",
];
pub const CHEVRON_RIGHT: Sprite = &["#..", ".#.", "..#", ".#.", "#.."];
pub const CHEVRON_DOWN: Sprite = &["#...#", ".#.#.", "..#.."];
/// An arrow leaving a box: open elsewhere.
pub const OPEN_OUTWARD: Sprite = &[
    "......####",
    "........##",
    ".......#.#",
    "####..#..#",
    "#....#....",
    "#...#....#",
    "#........#",
    "#........#",
    "#........#",
    "##########",
];

pub fn width(sprite: Sprite) -> usize {
    sprite.iter().map(|row| row.len()).max().unwrap_or(0)
}

pub fn height(sprite: Sprite) -> usize {
    sprite.len()
}
