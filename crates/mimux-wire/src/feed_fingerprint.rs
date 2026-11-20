//! Names a feed update by its encoded bytes, so a client that reopens a feed can say which update
//! it holds and the server can answer that nothing changed instead of resending it.

/// A 64-bit FNV-1a hash of one encoded update. Both peers hash the bytes the server encoded, so
/// equal fingerprints mean the update the client holds is the one the server would send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedFingerprint(u64);

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

impl FeedFingerprint {
    #[must_use]
    pub fn from_encoded(update: &[u8]) -> Self {
        Self(update.iter().fold(FNV_OFFSET_BASIS, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
        }))
    }

    #[must_use]
    pub const fn from_wire(value: u64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn to_wire(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_follow_the_published_fnv_1a_values() {
        assert_eq!(
            FeedFingerprint::from_encoded(b"").to_wire(),
            FNV_OFFSET_BASIS
        );
        assert_eq!(
            FeedFingerprint::from_encoded(b"a").to_wire(),
            0xaf63_dc4c_8601_ec8c
        );
        assert_ne!(
            FeedFingerprint::from_encoded(b"ab"),
            FeedFingerprint::from_encoded(b"ba")
        );
    }
}
