//! Scripts typed commands and long cursor jumps so cursor shaders have movement to react to.

use std::time::Duration;

pub(super) const TICK: Duration = Duration::from_millis(90);
pub(super) const PROMPT: &str = "❯ ";
const PROMPT_WIDTH: usize = 2;
const COMMANDS: [&str; 3] = [
    "ls ~/projects",
    "git commit -m \"sparkle\"",
    "cargo test --workspace",
];
const LINE_PAUSE_STEPS: usize = 6;
const JUMP_PAUSE_STEPS: usize = 4;

/// Typed text and the cursor cell for one step, relative to the preview's inner area.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct CursorDemoFrame {
    /// Command text after the prompt, one entry per visible line.
    pub lines: Vec<String>,
    pub cursor_column: u16,
    pub cursor_row: u16,
}

/// Returns the preview at `tick`, or `None` when the area cannot hold a prompt and one character.
pub(super) fn frame(tick: usize, width: u16, height: u16) -> Option<CursorDemoFrame> {
    // The last column holds the cursor after a fully typed command.
    let text_width = usize::from(width)
        .checked_sub(PROMPT_WIDTH + 1)
        .filter(|text_width| *text_width > 0)?;
    let commands: Vec<String> = COMMANDS
        .iter()
        .take(usize::from(height))
        .map(|command| command.chars().take(text_width).collect())
        .collect();
    let steps = steps(&commands);
    let step = steps.get(tick.checked_rem(steps.len())?)?;
    let (cursor_column, cursor_row) = if step.at_far_corner {
        (usize::from(width) - 1, usize::from(height) - 1)
    } else {
        (PROMPT_WIDTH + step.typed, step.line)
    };
    let mut lines = commands[..step.line].to_vec();
    lines.push(commands[step.line].chars().take(step.typed).collect());
    Some(CursorDemoFrame {
        lines,
        cursor_column: u16::try_from(cursor_column).ok()?,
        cursor_row: u16::try_from(cursor_row).ok()?,
    })
}

/// Earlier lines are complete and `line` shows its first `typed` characters.
#[derive(Clone, Copy)]
struct Step {
    line: usize,
    typed: usize,
    at_far_corner: bool,
}

fn steps(commands: &[String]) -> Vec<Step> {
    let mut steps = Vec::new();
    for (line, command) in commands.iter().enumerate() {
        let length = command.chars().count();
        steps.extend((0..=length).map(|typed| Step {
            line,
            typed,
            at_far_corner: false,
        }));
        let finished = Step {
            line,
            typed: length,
            at_far_corner: false,
        };
        steps.extend([finished; LINE_PAUSE_STEPS]);
        steps.extend(
            [Step {
                at_far_corner: true,
                ..finished
            }; JUMP_PAUSE_STEPS],
        );
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_moves_the_cursor_one_cell_per_tick_then_jumps_to_the_far_corner() {
        assert_eq!(
            frame(3, 30, 3).unwrap(),
            CursorDemoFrame {
                lines: vec!["ls ".to_owned()],
                cursor_column: 5,
                cursor_row: 0,
            }
        );
        let jump_tick = COMMANDS[0].chars().count() + 1 + LINE_PAUSE_STEPS;
        let jump = frame(jump_tick, 40, 3).unwrap();
        assert_eq!((jump.cursor_column, jump.cursor_row), (39, 2));
        let next_line = frame(jump_tick + JUMP_PAUSE_STEPS, 40, 3).unwrap();
        assert_eq!((next_line.cursor_column, next_line.cursor_row), (2, 1));
        assert_eq!(next_line.lines, [COMMANDS[0], ""]);
    }

    #[test]
    fn narrow_areas_truncate_commands_and_tiny_ones_have_no_preview() {
        let finished = frame(8 + 1 + LINE_PAUSE_STEPS - 1, 11, 1).unwrap();
        assert_eq!(finished.lines, ["ls ~/pro"]);
        assert!(frame(0, 3, 4).is_none());
        assert!(frame(0, 20, 0).is_none());
    }
}
