//! herdr-core's terminal addresses, such as `t7` and `t1b`, which write a pane's terminal
//! number.

use super::TerminalPaneId;

/// After `t` and a first digit 1-9, herdr-core counts terminals in these 30 symbols.
const ADDRESS_SYMBOLS: &[u8; 30] = b"0123456789bcdfghjkmnpqrstvwxyz";
const ADDRESS_FIRST_DIGITS: u64 = 9;
const ADDRESS_SYMBOL_COUNT: u64 = 30;

impl TerminalPaneId {
    /// The terminal a herdr-core address such as `t7` or `t1b` names on its core, which
    /// `HC_TERMINAL_ID` holds inside it; `None` for text of another shape or a number past
    /// `u32`.
    ///
    /// # Examples
    ///
    /// ```
    /// use mimux_models::terminal_activity::TerminalPaneId;
    ///
    /// assert_eq!(
    ///     TerminalPaneId::from_herdr_core_address("t7"),
    ///     Some(TerminalPaneId::new(7))
    /// );
    /// assert_eq!(
    ///     TerminalPaneId::from_herdr_core_address("t10"),
    ///     Some(TerminalPaneId::new(10))
    /// );
    /// assert_eq!(TerminalPaneId::from_herdr_core_address("work"), None);
    /// ```
    #[must_use]
    pub fn from_herdr_core_address(address: &str) -> Option<Self> {
        let rest = address.strip_prefix('t')?;
        let mut symbols = rest.bytes();
        let first = symbols
            .next()
            .filter(|first| matches!(first, b'1'..=b'9'))?;
        let mut number = u64::from(first - b'1');
        let (mut before, mut size) = (0_u64, ADDRESS_FIRST_DIGITS);
        for symbol in symbols {
            let value = ADDRESS_SYMBOLS
                .iter()
                .position(|candidate| *candidate == symbol)?;
            number = number
                .checked_mul(ADDRESS_SYMBOL_COUNT)?
                .checked_add(u64::try_from(value).ok()?)?;
            before = before.checked_add(size)?;
            size = size.checked_mul(ADDRESS_SYMBOL_COUNT)?;
        }
        u32::try_from(before.checked_add(number)?.checked_add(1)?)
            .ok()
            .map(Self)
    }

    /// The herdr-core address of this terminal number; `None` for zero, which no terminal has.
    ///
    /// # Examples
    ///
    /// ```
    /// use mimux_models::terminal_activity::TerminalPaneId;
    ///
    /// assert_eq!(
    ///     TerminalPaneId::new(7).herdr_core_address().as_deref(),
    ///     Some("t7")
    /// );
    /// assert_eq!(TerminalPaneId::new(0).herdr_core_address(), None);
    /// ```
    #[must_use]
    pub fn herdr_core_address(self) -> Option<String> {
        let mut rest = u64::from(self.0).checked_sub(1)?;
        let (mut size, mut length) = (ADDRESS_FIRST_DIGITS, 0);
        while rest >= size {
            rest -= size;
            size *= ADDRESS_SYMBOL_COUNT;
            length += 1;
        }
        let mut tail = vec![0_u8; length];
        for symbol in tail.iter_mut().rev() {
            *symbol = ADDRESS_SYMBOLS[usize::try_from(rest % ADDRESS_SYMBOL_COUNT).ok()?];
            rest /= ADDRESS_SYMBOL_COUNT;
        }
        let tail = String::from_utf8(tail).ok()?;
        Some(format!("t{}{tail}", rest + 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(address: &str) -> Option<u32> {
        TerminalPaneId::from_herdr_core_address(address).map(TerminalPaneId::get)
    }

    #[test]
    fn addresses_count_from_t1_through_each_longer_width() {
        for (address, number) in [
            ("t1", 1),
            ("t9", 9),
            ("t10", 10),
            ("t1b", 20),
            ("t9z", 279),
            ("t100", 280),
        ] {
            assert_eq!(parsed(address), Some(number), "{address}");
            assert_eq!(
                TerminalPaneId::new(number).herdr_core_address().as_deref(),
                Some(address)
            );
        }
    }

    #[test]
    fn every_number_reads_back_from_its_address() {
        for number in (1..5000).chain([u32::MAX - 1, u32::MAX]) {
            let address = TerminalPaneId::new(number).herdr_core_address().unwrap();
            assert_eq!(parsed(&address), Some(number), "{address}");
        }
    }

    #[test]
    fn other_shapes_and_numbers_past_u32_are_not_addresses() {
        for other in [
            "", "t", "t0", "t01", "T7", "7", "t1a", "t1l", "work", "%7", "t7 ",
        ] {
            assert_eq!(parsed(other), None, "{other:?}");
        }
        assert_eq!(parsed("t9zzzzzzzzzzzzz"), None);
        assert_eq!(TerminalPaneId::new(0).herdr_core_address(), None);
    }
}
