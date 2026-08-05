//! Domain-free URL encoding rules shared by browser adapters.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};

/// RFC 3986 component encoding set that preserves only unreserved characters.
pub(crate) const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');
