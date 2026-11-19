//! Process-neutral operation contracts and their versioned protobuf representation.

pub mod change;
mod codec;
pub mod collection_edit;
pub mod confirmation;
pub mod doctor;
pub mod note;
pub mod pagination;
pub mod patch_field;
pub mod project;
pub mod proto;
pub mod replica;
pub mod set_field;
pub mod task;

#[allow(
    clippy::default_trait_access,
    clippy::doc_markdown,
    clippy::excessive_nesting,
    clippy::large_enum_variant,
    clippy::match_single_binding,
    clippy::must_use_candidate,
    clippy::too_many_lines,
    clippy::trivially_copy_pass_by_ref
)]
pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/pwf.v1.rs"));
}

/// pwf's release, which the tasks module requires of each request's
/// [`CLIENT_VERSION_METADATA_KEY`] and names in its answers.
pub const RELEASE: &str = env!("CARGO_PKG_VERSION");
pub const CLIENT_VERSION_METADATA_KEY: &str = "pwf-client-version";

/// Encoded descriptors used by standard gRPC reflection.
pub const FILE_DESCRIPTOR_SET: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/pwf_descriptor.bin"));
