use mimux_models::{UploadFileBytes, UploadFileName};

#[derive(Clone, Copy, Debug)]
pub struct GetUploadFileConstraints;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GetUploadFileConstraintsOk {
    pub extensions_allowed: &'static [&'static str],
    pub size_bytes_max: u64,
}

#[cqrsy::query]
#[must_use]
pub fn execute(_: GetUploadFileConstraints) -> GetUploadFileConstraintsOk {
    GetUploadFileConstraintsOk {
        extensions_allowed: UploadFileName::EXTENSIONS_ALLOWED,
        size_bytes_max: UploadFileBytes::SIZE_BYTES_MAX_U64,
    }
}
