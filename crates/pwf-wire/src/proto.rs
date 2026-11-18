//! Explicit mappings between process-neutral contracts and protobuf messages.

use std::{fmt::Display, str::FromStr};

use tonic::Status;

use crate::{collection_edit::CollectionEdit, patch_field::PatchField, pb};

pub mod note;
pub mod project;
pub mod replication;
pub mod session;
pub mod settings;
pub mod task;

fn invalid(field: &str, reason: impl Display) -> Status {
    Status::invalid_argument(format!("invalid {field}: {reason}"))
}

fn parse<T>(field: &str, value: &str) -> Result<T, Status>
where
    T: FromStr,
    T::Err: Display,
{
    value.parse().map_err(|error| invalid(field, error))
}

fn required<T>(field: &str, value: Option<T>) -> Result<T, Status> {
    value.ok_or_else(|| Status::invalid_argument(format!("{field} is required")))
}

fn collection_edit<T>(
    value: Option<pb::StringCollectionEdit>,
    parse_values: fn(Vec<String>) -> Result<Option<T>, Status>,
) -> Result<CollectionEdit<T>, Status> {
    let Some(value) = value else {
        return Ok(CollectionEdit::Unchanged);
    };
    match required("collection_edit.operation", value.operation)? {
        pb::string_collection_edit::Operation::Append(values) => parse_values(values.values)?
            .map(CollectionEdit::Append)
            .ok_or_else(|| invalid("collection_edit.values", "cannot be empty")),
        pb::string_collection_edit::Operation::Replace(values) => parse_values(values.values)?
            .map(CollectionEdit::Replace)
            .ok_or_else(|| invalid("collection_edit.values", "cannot be empty")),
        pb::string_collection_edit::Operation::Clear(_) => Ok(CollectionEdit::Clear),
    }
}

fn string_patch<T>(
    field: &str,
    value: Option<pb::StringPatchField>,
) -> Result<PatchField<T>, Status>
where
    T: FromStr,
    T::Err: Display,
{
    let Some(value) = value else {
        return Ok(PatchField::NoAction);
    };
    match required(field, value.operation)? {
        pb::string_patch_field::Operation::Set(value) => parse(field, &value).map(PatchField::Set),
        pb::string_patch_field::Operation::Clear(_) => Ok(PatchField::Clear),
    }
}

fn fold_choice(field: &str, value: i32) -> Result<pwf_models::task::FoldChoice, Status> {
    match pb::TaskFoldChoice::try_from(value) {
        Ok(pb::TaskFoldChoice::Followup) => Ok(pwf_models::task::FoldChoice::Followup),
        Ok(pb::TaskFoldChoice::Independent) => Ok(pwf_models::task::FoldChoice::Independent),
        Ok(pb::TaskFoldChoice::Unspecified) | Err(_) => Err(invalid(field, "must be specified")),
    }
}

fn fold_choice_value(choice: pwf_models::task::FoldChoice) -> i32 {
    match choice {
        pwf_models::task::FoldChoice::Followup => pb::TaskFoldChoice::Followup as i32,
        pwf_models::task::FoldChoice::Independent => pb::TaskFoldChoice::Independent as i32,
    }
}
