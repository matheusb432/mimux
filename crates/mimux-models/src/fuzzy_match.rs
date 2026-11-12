//! Case-folded character matching that the native pickers' searches share.

/// Lowercases to one character so match positions stay aligned with the original text.
pub(crate) fn fold(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

/// The start of `needle`'s first occurrence in `haystack`; `needle` holds at least one character.
pub(crate) fn find(haystack: &[char], needle: &[char]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Matches the query's characters in order with gaps, taking each at its earliest position.
pub(crate) fn scattered(haystack: &[char], needle: &[char]) -> Option<Vec<usize>> {
    let mut positions = Vec::with_capacity(needle.len());
    let mut start = 0;
    for character in needle {
        let offset = haystack
            .get(start..)?
            .iter()
            .position(|candidate| candidate == character)?;
        positions.push(start + offset);
        start += offset + 1;
    }
    Some(positions)
}
