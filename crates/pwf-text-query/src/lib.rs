//! Word queries over text: every word must match a contiguous substring, or a single word within
//! one insertion, deletion, substitution, or adjacent transposition.
//!
//! Typo tolerance applies only to lowercase, unaccented alphabetic words of 5 to 64 characters.
//! Lowercase words ignore case and accents; uppercase letters and accented characters retain their
//! specificity.

use std::{collections::HashSet, ops::Range};

use nucleo_matcher::{
    Config, Matcher, Utf32Str, Utf32String,
    pattern::{Atom, AtomKind, CaseMatching, Normalization},
};

const APPROXIMATE_WORD_CHARACTERS_MAX: usize = 64;
const APPROXIMATE_WORD_CHARACTERS: std::ops::RangeInclusive<usize> =
    5..=APPROXIMATE_WORD_CHARACTERS_MAX;

#[derive(Debug, thiserror::Error)]
#[error("query text cannot be empty")]
pub struct EmptyTextQueryError;

/// A parsed query with its reusable matcher state.
pub struct TextQuery {
    terms: Vec<Term>,
    matcher: Matcher,
    buffer: Vec<char>,
}

/// Immutable text prepared for repeated queries without decoding or normalizing its words again.
///
/// Text prepared from sections is their newline-joined text, and queries may also target one
/// section or a contiguous section range without preparing that text again.
#[derive(Debug)]
pub struct PreparedText {
    text: Utf32String,
    folded: Box<str>,
    words: Vec<PreparedWord>,
    sections: Box<[PreparedSection]>,
}

#[derive(Debug)]
struct PreparedWord {
    normalized: Box<[char]>,
    letters: u64,
    indices: Range<u32>,
}

impl PreparedWord {
    fn is_similar(&self, needle: &[char], letters: u64) -> bool {
        possible_typo(letters, self.letters) && within_one_typo(needle, &self.normalized)
    }
}

/// One section's offsets within each representation of the joined text.
#[derive(Debug, Clone)]
struct TextSpan {
    /// Bytes when the joined text is ASCII, otherwise graphemes.
    text: Range<usize>,
    folded: Range<usize>,
    characters: Range<usize>,
}

#[derive(Debug)]
struct PreparedSection {
    span: TextSpan,
    /// Non-ASCII text merges each CRLF into one grapheme, so an ASCII section with CRLF, or a
    /// section whose final carriage return merges with the separator, is also prepared alone to
    /// keep its offsets.
    standalone: Option<Box<PreparedText>>,
}

impl PreparedText {
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self::from_sections(&[text])
    }

    /// Prepares the sections joined by newlines.
    #[must_use]
    pub fn from_sections(sections: &[&str]) -> Self {
        let joined = sections.join("\n");
        let ascii = joined.is_ascii();
        let mut unicode = Vec::new();
        let mut folded = String::with_capacity(joined.len());
        let mut words = Vec::new();
        let mut prepared_sections = Vec::with_capacity(sections.len());
        let mut byte_start = 0;
        let mut character_start = 0;
        for (index, section) in sections.iter().enumerate() {
            let separated = index + 1 < sections.len();
            let byte_end = byte_start + section.len() + usize::from(separated);
            // Every segment starts after a line feed, where grapheme boundaries always fall, so
            // segmenting it alone matches segmenting the joined text.
            let segment = &joined[byte_start..byte_end];
            let text_start = if ascii { byte_start } else { unicode.len() };
            let folded_start = folded.len();
            if ascii {
                folded.extend(
                    segment
                        .chars()
                        .map(|character| character.to_ascii_lowercase()),
                );
            } else {
                push_graphemes(segment, &mut unicode, &mut folded);
            }
            let separator = usize::from(separated);
            let text_end = if ascii { byte_end } else { unicode.len() } - separator;
            let section_characters = section.chars().count();
            collect_words(section, character_start, &mut words);
            let collapses_line_breaks = !ascii
                && ((section.is_ascii() && section.contains("\r\n"))
                    || (separated && section.ends_with('\r')));
            prepared_sections.push(PreparedSection {
                span: TextSpan {
                    text: text_start..text_end,
                    folded: folded_start..folded.len() - separator,
                    characters: character_start..character_start + section_characters,
                },
                standalone: collapses_line_breaks.then(|| Box::new(Self::new(section))),
            });
            byte_start = byte_end;
            character_start += section_characters + separator;
        }
        words.sort_by_key(|word| (word.normalized.len(), word.indices.start));
        Self {
            text: if ascii {
                Utf32String::Ascii(joined.into_boxed_str())
            } else {
                Utf32String::Unicode(unicode.into_boxed_slice())
            },
            folded: folded.into_boxed_str(),
            words,
            sections: prepared_sections.into_boxed_slice(),
        }
    }

    /// Accounted allocation capacity, excluding allocator bookkeeping.
    #[must_use]
    pub fn allocated_bytes(&self) -> usize {
        let text = match &self.text {
            Utf32String::Ascii(text) => text.len(),
            Utf32String::Unicode(text) => size_of_val(text.as_ref()),
        };
        text + self.folded.len()
            + self.words.capacity() * size_of::<PreparedWord>()
            + self
                .words
                .iter()
                .map(|word| size_of_val(word.normalized.as_ref()))
                .sum::<usize>()
            + size_of_val(self.sections.as_ref())
            + self
                .sections
                .iter()
                .filter_map(|section| section.standalone.as_deref())
                .map(|standalone| size_of::<Self>() + standalone.allocated_bytes())
                .sum::<usize>()
    }

    fn span(&self) -> TextSpan {
        TextSpan {
            text: 0..self.text.len(),
            folded: 0..self.folded.len(),
            characters: 0..self
                .sections
                .last()
                .map_or(0, |last| last.span.characters.end),
        }
    }

    fn section_span(&self, sections: Range<usize>) -> Option<TextSpan> {
        let first = self.sections.get(sections.start)?;
        let last = self.sections.get(sections.end.checked_sub(1)?)?;
        (sections.start < sections.end).then_some(TextSpan {
            text: first.span.text.start..last.span.text.end,
            folded: first.span.folded.start..last.span.folded.end,
            characters: first.span.characters.start..last.span.characters.end,
        })
    }
}

fn push_graphemes(text: &str, unicode: &mut Vec<char>, folded: &mut String) {
    for character in nucleo_matcher::chars::graphemes(text) {
        unicode.push(character);
        folded.push(normalize(character));
    }
}

/// Collects distinct words whose length allows a typo match, at character offsets from `start`.
fn collect_words(text: &str, start: usize, words: &mut Vec<PreparedWord>) {
    let mut seen = HashSet::new();
    let mut offset = start;
    for part in text.split_inclusive(|character: char| !character.is_alphanumeric()) {
        let word = part.trim_end_matches(|character: char| !character.is_alphanumeric());
        let length = word.chars().count();
        let start = offset;
        offset += part.chars().count();
        if !(4..=APPROXIMATE_WORD_CHARACTERS_MAX + 1).contains(&length) {
            continue;
        }
        let normalized: Box<[char]> = word.chars().map(normalize).collect();
        if seen.insert(normalized.clone())
            && let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(start + length))
        {
            words.push(PreparedWord {
                letters: letter_mask(normalized.iter().copied()),
                normalized,
                indices: start..end,
            });
        }
    }
}

struct Term {
    literal: Atom,
    approximate: Option<Vec<char>>,
    letters: u64,
    ascii_filter: Option<memchr::memmem::Finder<'static>>,
}

impl Term {
    fn new(text: &str) -> Self {
        let approximate = (APPROXIMATE_WORD_CHARACTERS.contains(&text.chars().count())
            && text.chars().all(|character| {
                character.is_alphabetic()
                    && !nucleo_matcher::chars::is_upper_case(character)
                    && nucleo_matcher::chars::normalize(character) == character
            }))
        .then(|| text.chars().collect());
        Self {
            literal: Atom::new(
                text,
                CaseMatching::Smart,
                Normalization::Smart,
                AtomKind::Substring,
                false,
            ),
            approximate,
            letters: letter_mask(text.chars()),
            ascii_filter: text.is_ascii().then(|| {
                memchr::memmem::Finder::new(text.to_ascii_lowercase().as_bytes()).into_owned()
            }),
        }
    }
}

/// Where and how well a query matched one text.
#[derive(Debug, Default, Clone)]
pub struct TextMatch {
    indices: Vec<u32>,
    typos: usize,
    score: u32,
}

impl TextMatch {
    #[must_use]
    pub fn allocated_bytes(&self) -> usize {
        self.indices.capacity() * size_of::<u32>()
    }

    /// Sorted, unique character offsets of every matched character.
    #[must_use]
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// Counts query words that matched only within one typo.
    #[must_use]
    pub const fn typos(&self) -> usize {
        self.typos
    }

    /// Relevance of the contiguous matches; higher is better.
    #[must_use]
    pub const fn score(&self) -> u32 {
        self.score
    }
}

impl TextQuery {
    /// Splits the text into whitespace-separated words.
    ///
    /// # Errors
    ///
    /// Returns [`EmptyTextQueryError`] when the text contains no word.
    pub fn parse(text: &str) -> Result<Self, EmptyTextQueryError> {
        let terms: Vec<_> = text.split_whitespace().map(Term::new).collect();
        if terms.is_empty() {
            return Err(EmptyTextQueryError);
        }
        Ok(Self {
            terms,
            matcher: Matcher::new(Config::DEFAULT),
            buffer: Vec::new(),
        })
    }

    /// Matches every query word against the text.
    pub fn find(&mut self, text: &str) -> Option<TextMatch> {
        let haystack = Utf32Str::new(text, &mut self.buffer);
        let mut found = TextMatch::default();
        for term in &self.terms {
            let start = found.indices.len();
            if let Some(score) =
                term.literal
                    .indices(haystack, &mut self.matcher, &mut found.indices)
            {
                found.score += u32::from(score);
            } else {
                found.indices.truncate(start);
                let indices = similar_word(text, term.approximate.as_deref()?)?;
                found.indices.extend(indices);
                found.typos += 1;
            }
        }
        found.indices.sort_unstable();
        found.indices.dedup();
        Some(found)
    }

    pub fn find_prepared(&mut self, text: &PreparedText) -> Option<TextMatch> {
        self.find_span(text, text.span())
    }

    /// Matches every query word against one section, with offsets from the section start.
    ///
    /// Returns `None` when the section does not exist.
    pub fn find_prepared_section(
        &mut self,
        text: &PreparedText,
        section: usize,
    ) -> Option<TextMatch> {
        let prepared = text.sections.get(section)?;
        match &prepared.standalone {
            Some(standalone) => self.find_prepared(standalone),
            None => self.find_span(text, prepared.span.clone()),
        }
    }

    /// Reports whether every query word matches the newline-joined text of the sections.
    ///
    /// Returns `false` when the range is empty or exceeds the prepared sections.
    pub fn matches_prepared_sections(
        &mut self,
        text: &PreparedText,
        sections: Range<usize>,
    ) -> bool {
        // A collapsed CRLF only shifts offsets; terms never contain whitespace, so whether they
        // match is unchanged.
        text.section_span(sections)
            .is_some_and(|span| self.find_span(text, span).is_some())
    }

    fn find_span(&mut self, text: &PreparedText, span: TextSpan) -> Option<TextMatch> {
        let haystack = text.text.slice(span.text);
        let folded = &text.folded.as_bytes()[span.folded];
        // Words beyond `u32` offsets are never prepared, so saturation keeps every prepared word.
        let characters = u32::try_from(span.characters.start).unwrap_or(u32::MAX)
            ..u32::try_from(span.characters.end).unwrap_or(u32::MAX);
        let mut found = TextMatch::default();
        for term in &self.terms {
            let start = found.indices.len();
            let possible = term
                .ascii_filter
                .as_ref()
                .is_none_or(|filter| filter.find(folded).is_some());
            if let Some(score) = possible
                .then(|| {
                    term.literal
                        .indices(haystack, &mut self.matcher, &mut found.indices)
                })
                .flatten()
            {
                found.score += u32::from(score);
            } else {
                found.indices.truncate(start);
                let needle = term.approximate.as_deref()?;
                let first = text
                    .words
                    .partition_point(|word| word.normalized.len() + 1 < needle.len());
                let last = text
                    .words
                    .partition_point(|word| word.normalized.len() <= needle.len() + 1);
                let word = text.words[first..last]
                    .iter()
                    .filter(|word| characters.contains(&word.indices.start))
                    .filter(|word| word.is_similar(needle, term.letters))
                    .min_by_key(|word| word.indices.start)?;
                found.indices.extend(
                    word.indices.start - characters.start..word.indices.end - characters.start,
                );
                found.typos += 1;
            }
        }
        found.indices.sort_unstable();
        found.indices.dedup();
        Some(found)
    }
}

fn letter_mask(characters: impl Iterator<Item = char>) -> u64 {
    characters.fold(0, |mask, character| {
        mask | (1 << (u32::from(character) % 64))
    })
}

fn possible_typo(needle: u64, word: u64) -> bool {
    (needle & !word).count_ones() <= 1 && (word & !needle).count_ones() <= 1
}

fn normalize(character: char) -> char {
    if character.is_ascii() {
        character.to_ascii_lowercase()
    } else {
        nucleo_matcher::chars::to_lower_case(nucleo_matcher::chars::normalize(character))
    }
}

fn similar_word(text: &str, needle: &[char]) -> Option<Range<u32>> {
    let mut normalized = ['\0'; APPROXIMATE_WORD_CHARACTERS_MAX + 1];
    let mut offset = 0;
    for part in text.split_inclusive(|character: char| !character.is_alphanumeric()) {
        let word = part.trim_end_matches(|character: char| !character.is_alphanumeric());
        let word_length = word.chars().count();
        let start = offset;
        offset += part.chars().count();
        if needle.len().abs_diff(word_length) > 1 {
            continue;
        }
        for (slot, character) in normalized.iter_mut().zip(word.chars()) {
            *slot = normalize(character);
        }
        if within_one_typo(needle, &normalized[..word_length]) {
            return Some(u32::try_from(start).ok()?..u32::try_from(start + word_length).ok()?);
        }
    }
    None
}

fn within_one_typo(needle: &[char], word: &[char]) -> bool {
    if needle.len().abs_diff(word.len()) > 1 {
        return false;
    }
    let Some(mismatch) = needle
        .iter()
        .zip(word)
        .position(|(left, right)| left != right)
    else {
        return true;
    };
    let needle = &needle[mismatch..];
    let word = &word[mismatch..];
    match needle.len().cmp(&word.len()) {
        std::cmp::Ordering::Less => needle == &word[1..],
        std::cmp::Ordering::Greater => &needle[1..] == word,
        std::cmp::Ordering::Equal => {
            needle[1..] == word[1..]
                || (needle.len() >= 2
                    && needle[0] == word[1]
                    && needle[1] == word[0]
                    && needle[2..] == word[2..])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_filter_preserves_unicode_case_and_normalization_matches() {
        for character in (0..=0x0010_ffff)
            .filter_map(char::from_u32)
            .filter(|character| normalize(*character) != *character)
        {
            let text = format!("x{character}x");
            let prepared = PreparedText::new(&text);
            for needle in [
                character,
                nucleo_matcher::chars::normalize(character),
                nucleo_matcher::chars::to_lower_case(character),
                normalize(character),
            ] {
                let mut query = TextQuery::parse(&needle.to_string()).unwrap();
                let expected = query
                    .find(&text)
                    .map(|found| (found.indices, found.typos, found.score));
                let actual = query
                    .find_prepared(&prepared)
                    .map(|found| (found.indices, found.typos, found.score));
                assert_eq!(actual, expected, "text {text:?}, needle {needle:?}");
            }
        }
    }

    #[test]
    fn prepared_text_preserves_scores_typos_and_offsets() {
        for text in [
            "",
            "session",
            "🙂 café SÉSSOIN recovery",
            "sesion sessoin sesion",
            "s e s s i o n\nsess\nion",
            "Cafe\u{301} résumé",
            "配置 session café\nSession",
            "SSSSS sssss abxde abcde",
            "xxsessionxx session",
            "session1 sesion",
            "İstanbul Σίσυφος \u{212a}elvin \u{212b}ngström Straße",
            "\r\n👩‍💻 Cafe\u{301}s alpha\u{0308}bet",
        ] {
            let prepared = PreparedText::new(text);
            for query in [
                "session",
                "sesion",
                "Session",
                "cafe",
                "café",
                "recovery",
                "session recovery",
                "配置",
                "abcde",
                "zzzzzzz",
                "sssss",
                "ion",
                "🙂",
                "istanbul",
                "Σίσυφος",
                "kelvin",
                "angstrom",
                "Straße",
                "👩‍💻",
                "cafes",
                "alphabet",
            ] {
                let mut query = TextQuery::parse(query).unwrap();
                let expected = query
                    .find(text)
                    .map(|found| (found.indices, found.typos, found.score));
                let actual = query
                    .find_prepared(&prepared)
                    .map(|found| (found.indices, found.typos, found.score));
                assert_eq!(actual, expected, "{text:?}");
            }
        }
    }

    fn assert_sections_match_separately_prepared_texts(sections: &[&str], query: &str) {
        fn outcome(found: Option<TextMatch>) -> Option<(Vec<u32>, usize, u32)> {
            found.map(|found| (found.indices, found.typos, found.score))
        }
        let prepared = PreparedText::from_sections(sections);
        let mut query = TextQuery::parse(query).unwrap();
        assert_eq!(
            outcome(query.find_prepared(&prepared)),
            outcome(query.find_prepared(&PreparedText::new(&sections.join("\n")))),
            "{sections:?}"
        );
        for (index, section) in sections.iter().enumerate() {
            assert_eq!(
                outcome(query.find_prepared_section(&prepared, index)),
                outcome(query.find_prepared(&PreparedText::new(section))),
                "section {index} of {sections:?}"
            );
        }
        for range in [0..2, 1..3, 0..3] {
            let expected = query
                .find_prepared(&PreparedText::new(&sections[range.clone()].join("\n")))
                .is_some();
            assert_eq!(
                query.matches_prepared_sections(&prepared, range.clone()),
                expected,
                "sections {range:?} of {sections:?}"
            );
        }
        assert!(query.find_prepared_section(&prepared, 3).is_none());
        assert!(!query.matches_prepared_sections(&prepared, 2..4));
        assert!(!query.matches_prepared_sections(&prepared, 1..1));
    }

    #[test]
    fn sections_match_like_their_separately_prepared_texts() {
        let section_sets: [&[&str]; 10] = [
            &[
                "PWF-0001",
                "Session launcher",
                "Restart the sessoin worker.",
            ],
            &["PWF-0002", "launcher session", "the session worker"],
            &[
                "PWF-0003",
                "Configuração da sessão",
                "session body\r\nwith CRLF sessoin",
            ],
            &["PWF-0004", "plain title", "plain body\r\nsessoin recovery"],
            &["PWF-0005", "trailing carriage\r", "café session"],
            &["PWF-0006", "Título", "\u{301}combining start session"],
            &[
                "PWF-0007",
                "👩‍💻 dev",
                "\r\n👩‍💻 Cafe\u{301}s alpha\u{0308}bet\r\nsession",
            ],
            &[
                "İstanbul",
                "Σίσυφος",
                "\u{212a}elvin \u{212b}ngström Straße\rsession",
            ],
            &["", "", ""],
            &[
                "配置",
                "SSSSS sssss",
                "abxde abcde 🙂 café SÉSSOIN recovery",
            ],
        ];
        for sections in section_sets {
            for query in [
                "session",
                "sesion",
                "Session",
                "cafe",
                "café",
                "recovery",
                "session recovery",
                "配置",
                "abcde",
                "sssss",
                "ion",
                "🙂",
                "istanbul",
                "Σίσυφος",
                "kelvin",
                "angstrom",
                "Straße",
                "👩‍💻",
                "cafes",
                "alphabet",
                "plain",
                "worker",
                "launcher",
                "sessao",
                "configuracao",
                "PWF-0003",
                "carriage",
                "zzzzzzz",
            ] {
                assert_sections_match_separately_prepared_texts(sections, query);
            }
        }
    }

    #[test]
    fn matches_stay_contiguous_or_within_one_typo_of_a_word() {
        for (query, text, expected) in [
            ("session", "Session launcher", true),
            ("session", "Manage sessions", true),
            ("session", "sesion", true),
            ("session", "sesssion", true),
            ("session", "sessoin", true),
            ("session", "sessxon", true),
            ("session", "s e s s i o n", false),
            ("session", "se\nss\nion", false),
            ("session", "section", false),
            ("session", "mission", false),
            ("cat", "cut", false),
            ("config.yml", "config.xml", false),
            ("Session", "session", false),
            ("cafe", "café", true),
            ("café", "cafe", false),
            ("session launcher", "session worker", false),
            ("session launcher", "Launcher for sessions", true),
        ] {
            let mut parsed = TextQuery::parse(query).unwrap();
            assert_eq!(
                parsed.find(text).is_some(),
                expected,
                "query {query:?} matched {text:?}"
            );
        }
    }

    #[test]
    fn typo_indices_use_character_offsets_after_unicode_text() {
        let found = TextQuery::parse("session")
            .unwrap()
            .find("🙂 café sessoin recovery")
            .unwrap();
        assert_eq!(found.indices(), (7..14).collect::<Vec<_>>());
    }

    #[test]
    fn typo_matches_count_their_corrections() {
        let mut parsed = TextQuery::parse("session").unwrap();
        assert_eq!(parsed.find("session").unwrap().typos(), 0);
        assert_eq!(parsed.find("sessoin").unwrap().typos(), 1);
    }

    #[test]
    fn typo_matching_preserves_word_boundaries_normalization_and_length_limits() {
        for (query, text, expected) in [
            ("session", "🙂 SÉSSOIN recovery", Some(2..9)),
            ("session", "xsessionx sessoin", Some(1..8)),
            ("session", "se ssion", None),
            ("session", "sessoin1", None),
            ("session", "sesion sessoin", Some(0..6)),
            ("abcde", "abcd", Some(0..4)),
            ("abcde", "abcdef", Some(0..5)),
            ("abcde", "abxde", Some(0..5)),
            ("abcde", "abdce", Some(0..5)),
            ("abcde", "abxxe", None),
            ("Session", "Sessoin", None),
            ("sëssion", "sëssoin", None),
            ("κόσμος", "κόσμσο", None),
            ("абвгд", "абвдг", Some(0..5)),
        ] {
            let found = TextQuery::parse(query).unwrap().find(text);
            assert_eq!(
                found.map(|found| found.indices),
                expected.map(Iterator::collect::<Vec<_>>),
                "query {query:?} in {text:?}"
            );
        }
        for length in [64, 65] {
            let query = "a".repeat(length);
            let text = format!("{}b", "a".repeat(length - 1));
            let found = TextQuery::parse(&query).unwrap().find(&text);
            assert_eq!(found.is_some(), length == 64);
        }
    }

    #[test]
    fn bounded_typo_check_agrees_with_edit_distance() {
        let mut words = vec![String::new()];
        let mut level = words.clone();
        for _ in 0..5 {
            level = level
                .into_iter()
                .flat_map(|prefix| ['a', 'b', 'é'].map(|character| format!("{prefix}{character}")))
                .collect();
            words.extend(level.iter().cloned());
        }
        for needle in &words {
            let characters: Vec<_> = needle.chars().collect();
            for word in &words {
                assert_eq!(
                    possible_typo(letter_mask(needle.chars()), letter_mask(word.chars()))
                        && within_one_typo(&characters, &word.chars().collect::<Vec<_>>()),
                    strsim::damerau_levenshtein(needle, word) <= 1,
                    "{needle:?} and {word:?}"
                );
            }
        }
    }

    #[test]
    fn blank_text_is_not_a_query() {
        assert!(TextQuery::parse(" \n\t").is_err());
    }
}
