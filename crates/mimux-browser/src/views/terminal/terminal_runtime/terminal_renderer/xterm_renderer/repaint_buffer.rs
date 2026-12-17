// A PTY write can end inside a control sequence. Batch bytes for xterm without
// inserting repaint controls that would terminate a split image or title.
const REPAINT_BYTES_MAX: usize = 1024 * 1024;
const FULL_RESET: &[u8] = b"\x1bc";

#[derive(Default)]
pub(super) struct RepaintBuffer(Vec<u8>);

impl RepaintBuffer {
    pub(super) fn start_fresh_stream(&mut self) {
        self.0.clear();
        self.0.extend_from_slice(FULL_RESET);
    }

    pub(super) fn try_append(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() > REPAINT_BYTES_MAX - self.0.len() {
            return false;
        }
        self.0.extend_from_slice(bytes);
        true
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::{REPAINT_BYTES_MAX, RepaintBuffer};

    #[test]
    fn preserves_image_data_across_split_writes() {
        let mut buffer = RepaintBuffer::default();
        let image = b"before\x1b_Ga=T,f=100;QUJDREVGR0g=\x1b\\after";
        for chunk in image.chunks(3) {
            assert!(buffer.try_append(chunk));
        }
        assert_eq!(buffer.as_bytes(), image);
    }

    #[test]
    fn an_overflow_leaves_the_whole_next_write_for_the_renderer() {
        let mut buffer = RepaintBuffer::default();
        assert!(buffer.try_append(b"before"));
        assert!(!buffer.try_append(&vec![0; REPAINT_BYTES_MAX]));
        assert_eq!(buffer.as_bytes(), b"before");
    }

    #[test]
    fn a_fresh_stream_replaces_held_history_with_a_queued_reset() {
        let mut buffer = RepaintBuffer::default();
        assert!(buffer.try_append(b"old"));
        buffer.start_fresh_stream();
        assert!(buffer.try_append(b"new"));
        assert_eq!(buffer.as_bytes(), b"\x1bcnew");
    }
}
