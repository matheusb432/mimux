/// Contains a parsed title, unsectioned leading items, marker presence, and ordered items for each
/// configured section.
#[derive(Debug, PartialEq, Eq)]
pub struct ParsedMarkerSections {
    pub(crate) title: String,
    pub(crate) leading_items: Vec<String>,
    pub(crate) section_items: Vec<Vec<String>>,
    pub(crate) section_presence: Vec<bool>,
}

impl ParsedMarkerSections {
    pub(crate) fn empty(section_count: usize) -> Self {
        Self {
            title: String::new(),
            leading_items: Vec::new(),
            section_items: vec![Vec::new(); section_count],
            section_presence: vec![false; section_count],
        }
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns items that follow bare `/` before any configured section marker.
    #[must_use]
    pub fn leading_items(&self) -> &[String] {
        &self.leading_items
    }

    /// Returns items in configured section order.
    #[must_use]
    pub fn section_items(&self) -> &[Vec<String>] {
        &self.section_items
    }

    /// Treats only sections with items as present, dropping explicitly marked empty sections.
    #[must_use]
    pub fn omit_empty_sections(mut self) -> Self {
        for (presence, items) in self.section_presence.iter_mut().zip(&self.section_items) {
            *presence = !items.is_empty();
        }
        self
    }

    /// Returns the title, leading items, and section items without the original marker-presence
    /// metadata.
    #[must_use]
    pub fn into_parts(self) -> (String, Vec<String>, Vec<Vec<String>>) {
        (self.title, self.leading_items, self.section_items)
    }
}
