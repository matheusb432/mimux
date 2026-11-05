use axum::http::HeaderValue;
use http_encoding_headers::{Encoding, decode_header_value};

/// A representation of an embedded asset, in the server's order of preference.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ContentCoding {
    Brotli,
    Zstd,
    Identity,
}

impl ContentCoding {
    const PREFERENCE_ORDER: [Self; 3] = [Self::Brotli, Self::Zstd, Self::Identity];

    pub(super) const fn header_value(self) -> Option<&'static str> {
        match self {
            Self::Brotli => Some("br"),
            Self::Zstd => Some("zstd"),
            Self::Identity => None,
        }
    }

    const fn encoding(self) -> Encoding {
        match self {
            Self::Brotli => Encoding::Br,
            Self::Zstd => Encoding::Zstd,
            Self::Identity => Encoding::Identity,
        }
    }
}

/// Picks the available coding the client weights highest, breaking ties by server preference.
///
/// Identity stays acceptable unless the client excludes it, and remains the answer when nothing
/// else is acceptable, as it is for a missing or malformed header.
pub(super) fn negotiate(
    accept_encoding: Option<&HeaderValue>,
    available: impl Fn(ContentCoding) -> bool,
) -> ContentCoding {
    let Some(weights) = accept_encoding.and_then(parse_weights) else {
        return ContentCoding::Identity;
    };
    let mut chosen = ContentCoding::Identity;
    let mut chosen_quality = 0.0_f32;
    for coding in ContentCoding::PREFERENCE_ORDER {
        if !available(coding) {
            continue;
        }
        let quality = weights.quality(coding);
        if quality > chosen_quality {
            chosen = coding;
            chosen_quality = quality;
        }
    }
    chosen
}

struct EncodingWeights {
    listed: Vec<(Encoding, f32)>,
}

impl EncodingWeights {
    fn quality(&self, coding: ContentCoding) -> f32 {
        let highest = |wanted: &Encoding| {
            self.listed
                .iter()
                .filter(|(encoding, _)| encoding == wanted)
                .map(|&(_, quality)| quality)
                .reduce(f32::max)
        };
        highest(&coding.encoding())
            .or_else(|| highest(&Encoding::Wildcard))
            .unwrap_or(if coding == ContentCoding::Identity {
                1.0
            } else {
                0.0
            })
    }
}

fn parse_weights(header: &HeaderValue) -> Option<EncodingWeights> {
    let listed = decode_header_value(header.to_str().ok()?).ok()?;
    listed
        .iter()
        .all(|(_, quality)| quality.is_finite() && (0.0..=1.0).contains(quality))
        .then_some(EncodingWeights { listed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn negotiate_all(header: &'static str) -> ContentCoding {
        negotiate(Some(&HeaderValue::from_static(header)), |_| true)
    }

    #[test]
    fn prefers_brotli_then_zstd_when_equally_weighted() {
        assert_eq!(
            negotiate_all("gzip, deflate, br, zstd"),
            ContentCoding::Brotli
        );
        assert_eq!(
            negotiate(Some(&HeaderValue::from_static("br, zstd")), |coding| {
                coding != ContentCoding::Brotli
            }),
            ContentCoding::Zstd
        );
    }

    #[test]
    fn follows_client_weights_and_wildcards() {
        assert_eq!(negotiate_all("br;q=0.5, zstd"), ContentCoding::Zstd);
        assert_eq!(negotiate_all("*;q=0.5"), ContentCoding::Brotli);
        assert_eq!(negotiate_all("*;q=1, br;q=0"), ContentCoding::Zstd);
        assert_eq!(
            negotiate_all("zstd;q=0.4, identity"),
            ContentCoding::Identity
        );
    }

    #[test]
    fn falls_back_to_identity_without_an_acceptable_coding() {
        assert_eq!(negotiate(None, |_| true), ContentCoding::Identity);
        for header in [
            "gzip",
            "identity",
            "br;q=0, zstd;q=0",
            "br;q=nope",
            "br;q=2",
            "gzip;q=NaN, br",
        ] {
            assert_eq!(negotiate_all(header), ContentCoding::Identity, "{header}");
        }
        assert_eq!(
            negotiate(Some(&HeaderValue::from_static("br, zstd")), |coding| {
                coding == ContentCoding::Identity
            }),
            ContentCoding::Identity
        );
    }
}
