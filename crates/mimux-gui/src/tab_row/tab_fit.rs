//! Which of a tab's parts fit its width, after the MUX-0303 Hidden pill, fade pick: the program
//! title shrinks and then hides, then the host monogram hides, and only then does the name lose
//! its end. The session mark, the project icon, the scratch marker, and the close button always
//! keep their room.

/// Space between neighboring parts of a tab.
pub(super) const PART_SPACING_PX: i32 = 7;
/// Narrower than this, a long program title hides rather than ellipsize, since a few letters say
/// little.
const PROGRAM_WIDTH_MIN_PX: i32 = 48;

/// The natural widths of the parts a tab shows, in pixels.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct TabParts {
    pub(super) mark: Option<i32>,
    pub(super) icon: Option<i32>,
    pub(super) name: i32,
    /// Says the tab shows its session's scratch companion.
    pub(super) scratch: Option<i32>,
    pub(super) program: Option<i32>,
    pub(super) host: Option<i32>,
    pub(super) close: Option<i32>,
}

/// What a tab shows at one width.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct TabFit {
    /// Below the name's natural width, its end fades out.
    pub(super) name_width: i32,
    /// Below the program title's natural width, it ends in an ellipsis; absent, it hides.
    pub(super) program_width: Option<i32>,
    pub(super) host_shown: bool,
}

impl TabParts {
    /// The session mark, the project icon, the scratch marker, and the close button with their
    /// spacing; the name may shrink away.
    pub(super) fn width_min(self) -> i32 {
        self.mark.map_or(0, |width| width + PART_SPACING_PX)
            + self.icon.map_or(0, |width| width + PART_SPACING_PX)
            + self.scratch.map_or(0, |width| width + PART_SPACING_PX)
            + self.close.map_or(0, |width| width + PART_SPACING_PX)
    }

    pub(super) fn width_natural(self) -> i32 {
        self.width_min() + self.name + spaced(self.program) + spaced(self.host)
    }

    pub(super) fn fit(self, width: i32) -> TabFit {
        let room = width - self.width_min();
        let host_room = spaced(self.host);
        if self.name + host_room > room {
            return TabFit {
                name_width: room.clamp(0, self.name),
                program_width: None,
                host_shown: false,
            };
        }
        let program_room = room - self.name - host_room - PART_SPACING_PX;
        let program_width = self
            .program
            .filter(|&natural| program_room >= natural.min(PROGRAM_WIDTH_MIN_PX))
            .map(|natural| natural.min(program_room));
        TabFit {
            name_width: self.name,
            program_width,
            host_shown: self.host.is_some(),
        }
    }
}

fn spaced(width: Option<i32>) -> i32 {
    width.map_or(0, |width| PART_SPACING_PX + width)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: i32 = PART_SPACING_PX;

    /// A shown remote tab: a 60 px name, a 30 px program, a 19 px monogram, and a 24 px close
    /// button.
    const SHOWN_REMOTE: TabParts = TabParts {
        mark: None,
        icon: None,
        name: 60,
        scratch: None,
        program: Some(30),
        host: Some(19),
        close: Some(24),
    };

    fn shows(parts: TabParts, width: i32) -> (i32, Option<i32>, bool) {
        let fit = parts.fit(width);
        (fit.name_width, fit.program_width, fit.host_shown)
    }

    #[test]
    fn a_wide_tab_shows_every_part_whole() {
        let width = SHOWN_REMOTE.width_natural();
        assert_eq!(width, 24 + SPACE + 60 + SPACE + 30 + SPACE + 19);
        assert_eq!(shows(SHOWN_REMOTE, width + 100), (60, Some(30), true));
    }

    #[test]
    fn the_program_title_goes_first_then_the_monogram_then_the_name_fades() {
        let natural = SHOWN_REMOTE.width_natural();
        assert_eq!(shows(SHOWN_REMOTE, natural - 1), (60, None, true));
        let without_program = natural - SPACE - 30;
        assert_eq!(shows(SHOWN_REMOTE, without_program), (60, None, true));
        assert_eq!(shows(SHOWN_REMOTE, without_program - 1), (60, None, false));
        let without_host = without_program - SPACE - 19;
        assert_eq!(shows(SHOWN_REMOTE, without_host), (60, None, false));
        assert_eq!(shows(SHOWN_REMOTE, without_host - 1), (59, None, false));
        assert_eq!(
            shows(SHOWN_REMOTE, SHOWN_REMOTE.width_min()),
            (0, None, false)
        );
        assert_eq!(shows(SHOWN_REMOTE, 0), (0, None, false));
    }

    #[test]
    fn a_long_program_title_ellipsizes_until_too_few_letters_remain() {
        let parts = TabParts {
            program: Some(200),
            host: None,
            close: None,
            ..SHOWN_REMOTE
        };
        let before_program = 60 + SPACE;
        assert_eq!(shows(parts, before_program + 120), (60, Some(120), false));
        assert_eq!(
            shows(parts, before_program + PROGRAM_WIDTH_MIN_PX),
            (60, Some(PROGRAM_WIDTH_MIN_PX), false)
        );
        assert_eq!(
            shows(parts, before_program + PROGRAM_WIDTH_MIN_PX - 1),
            (60, None, false)
        );
    }

    #[test]
    fn the_scratch_marker_keeps_its_room_while_the_others_give_way() {
        let parts = TabParts {
            scratch: Some(52),
            ..SHOWN_REMOTE
        };
        assert_eq!(parts.width_min(), 52 + SPACE + 24 + SPACE);
        assert_eq!(
            parts.width_natural(),
            SHOWN_REMOTE.width_natural() + 52 + SPACE
        );
        let without_program = parts.width_natural() - SPACE - 30;
        assert_eq!(shows(parts, without_program), (60, None, true));
        assert_eq!(
            shows(parts, without_program - SPACE - 19 - 1),
            (59, None, false)
        );
        assert_eq!(shows(parts, parts.width_min()), (0, None, false));
    }

    #[test]
    fn the_mark_icon_and_close_button_keep_their_room() {
        let parts = TabParts {
            mark: Some(8),
            icon: Some(15),
            program: None,
            host: None,
            ..SHOWN_REMOTE
        };
        assert_eq!(parts.width_min(), 8 + SPACE + 15 + SPACE + SPACE + 24);
        assert_eq!(shows(parts, parts.width_min() + 10), (10, None, false));
    }
}
