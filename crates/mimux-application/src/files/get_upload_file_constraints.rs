use mimux_models::UploadFileBytes;

#[derive(Clone, Copy, Debug)]
pub struct GetUploadFileConstraints;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GetUploadFileConstraintsOk {
    pub size_bytes_max: u64,
}

#[cqrsy::query]
#[must_use]
pub fn execute(_: GetUploadFileConstraints) -> GetUploadFileConstraintsOk {
    GetUploadFileConstraintsOk {
        size_bytes_max: UploadFileBytes::SIZE_BYTES_MAX_U64,
    }
}
