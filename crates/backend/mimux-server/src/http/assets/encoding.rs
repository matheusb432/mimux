use axum::http::HeaderValue;
use http_encoding_headers::{Encoding, decode_header_value};

pub(super) fn accepts(header: &HeaderValue, encoding: &str) -> bool {
    let Ok(raw) = header.to_str() else {
        return false;
    };
    let Ok(values) = decode_header_value(raw) else {
        return false;
    };
    let mut exact: Option<f32> = None;
    let mut wildcard: Option<f32> = None;
    for (candidate, quality) in values {
        if !quality.is_finite() || !(0.0..=1.0).contains(&quality) {
            return false;
        }
        if candidate.to_string() == encoding {
            exact = Some(exact.map_or(quality, |current| current.max(quality)));
        } else if candidate == Encoding::Wildcard {
            wildcard = Some(wildcard.map_or(quality, |current| current.max(quality)));
        }
    }
    exact.or(wildcard).is_some_and(|quality| quality > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_zstd_and_wildcard_with_positive_quality() {
        assert!(accepts(&HeaderValue::from_static("br, zstd;q=0.7"), "zstd"));
        assert!(accepts(&HeaderValue::from_static("*;q=0.5"), "zstd"));
    }

    #[test]
    fn rejects_zero_quality_identity_malformed_and_other_encodings() {
        assert!(!accepts(&HeaderValue::from_static("zstd;q=0"), "zstd"));
        assert!(!accepts(&HeaderValue::from_static("identity"), "zstd"));
        assert!(!accepts(&HeaderValue::from_static("gzip"), "zstd"));
        assert!(!accepts(&HeaderValue::from_static("zstd;q=nope"), "zstd"));
    }

    #[test]
    fn explicit_zero_quality_overrides_positive_wildcard() {
        assert!(!accepts(
            &HeaderValue::from_static("*;q=1, zstd;q=0"),
            "zstd"
        ));
    }

    #[test]
    fn rejects_out_of_range_quality() {
        assert!(!accepts(&HeaderValue::from_static("zstd;q=2"), "zstd"));
    }

    #[test]
    fn rejects_non_finite_quality() {
        assert!(!accepts(&HeaderValue::from_static("zstd;q=NaN"), "zstd"));
        assert!(!accepts(&HeaderValue::from_static("zstd;q=inf"), "zstd"));
        assert!(!accepts(
            &HeaderValue::from_static("gzip;q=NaN, zstd;q=1"),
            "zstd"
        ));
    }
}
