const TEXT_INPUT_BYTES_MAX: usize = 1024;

#[derive(Default)]
pub(super) struct TextInput(String);

impl TextInput {
    /// Starts from `text`, keeping the characters that fit the input's byte limit.
    pub fn new(text: &str) -> Self {
        let mut input = Self::default();
        for character in text.chars() {
            if !input.push(character) {
                break;
            }
        }
        input
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    pub fn push(&mut self, character: char) -> bool {
        let accepted = self.0.len() + character.len_utf8() <= TEXT_INPUT_BYTES_MAX;
        if accepted {
            self.0.push(character);
        }
        accepted
    }

    pub fn pop(&mut self) {
        self.0.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_rejects_characters_beyond_the_byte_limit() {
        let mut input = TextInput::default();
        for _ in 0..TEXT_INPUT_BYTES_MAX - 1 {
            assert!(input.push('a'));
        }
        assert!(!input.push('界'));
        assert!(input.push('a'));
        assert!(!input.push('a'));
        assert_eq!(input.as_str().len(), TEXT_INPUT_BYTES_MAX);
    }
}
