//! A fast hasher for the caches that cell building looks up for every cell.

use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
};

/// A map whose keys hash with [`KeyHasher`].
pub(crate) type KeyHashMap<K, V> = HashMap<K, V, BuildHasherDefault<KeyHasher>>;

/// Multiplies each word into the state, as `rustc-hash` 2 does.
const MULTIPLIER: u64 = 0xf135_7aea_2e62_a9c5;

/// Hashes small fixed-shape keys such as glyph and codepoint keys, several times faster than the
/// default `SipHash`. It does not resist keys chosen to collide, which the default does: a
/// program can only choose codepoints, whose range bounds the entries any one bucket can gather.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KeyHasher {
    state: u64,
}

impl KeyHasher {
    fn add(&mut self, word: u64) {
        self.state = self.state.wrapping_add(word).wrapping_mul(MULTIPLIER);
    }
}

impl Hasher for KeyHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (words, remainder) = bytes.as_chunks::<8>();
        for word in words {
            self.add(u64::from_le_bytes(*word));
        }
        if !remainder.is_empty() {
            let mut word = [0; 8];
            word[..remainder.len()].copy_from_slice(remainder);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.add(u64::from(value));
    }

    fn write_u16(&mut self, value: u16) {
        self.add(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }

    fn finish(&self) -> u64 {
        // The multiplication leaves the low bits, which pick a bucket, the weakest.
        self.state.rotate_left(26)
    }
}

#[cfg(test)]
mod tests {
    use std::hash::{BuildHasher as _, BuildHasherDefault};

    use super::KeyHasher;

    #[test]
    fn keys_that_differ_in_one_field_hash_apart() {
        let build = BuildHasherDefault::<KeyHasher>::default();
        let hashes: Vec<u64> = [(0_u32, 0_u8), (1, 0), (0, 1), (0x1_0000, 0)]
            .iter()
            .map(|key| build.hash_one(key))
            .collect();
        for (index, hash) in hashes.iter().enumerate() {
            assert!(!hashes[index + 1..].contains(hash), "{hashes:x?}");
        }
        assert_ne!(build.hash_one([1_u8; 9]), build.hash_one([1_u8; 10]));
    }
}
