use std::{ffi::OsString, fs::File, io::Read, path::PathBuf};

use clap::{Args, Subcommand, builder::TypedValueParser as _};
use mimux_client::{MimuxClient, request, upload_request};
use mimux_models::{
    ProjectId, UploadDirectoryPath, UploadFileBytes, UploadFileName,
    connections::ConfiguredServerPort, host_path,
};
use mimux_wire::pb;
use serde_json::json;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

const STANDARD_INPUT_SOURCE: &str = "-";

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Get the upload size limit as JSON.
    Constraints,
    /// Upload a local file without overwriting an existing destination file.
    Upload(UploadArguments),
}

#[derive(Debug, Args)]
pub(crate) struct UploadArguments {
    #[command(flatten)]
    file: UploadFileArguments,
    /// Absolute destination directory on the server.
    #[arg(long, value_parser = parse_directory)]
    to: UploadDirectoryPath,
}

#[derive(Debug, Args)]
pub(crate) struct ProjectUploadArguments {
    #[arg(value_parser = crate::cli::parse_project_id)]
    project_id: ProjectId,
    #[command(flatten)]
    file: UploadFileArguments,
    /// The destination shown for confirmation; fails with a conflict once the project's
    /// destination differs. Defaults to the project's current destination.
    #[arg(long, value_parser = parse_directory)]
    to: Option<UploadDirectoryPath>,
}

/// The file an upload sends and how it reports where it went.
#[derive(Debug, Args)]
struct UploadFileArguments {
    /// Local file to upload, or `-` to read standard input.
    #[arg(value_parser = clap::builder::OsStringValueParser::new().map(UploadSource::from_argument))]
    source: UploadSource,
    /// Destination filename; defaults to the local file's name and is required with `-`.
    #[arg(long, value_parser = parse_name, required_if_eq("source", STANDARD_INPUT_SOURCE))]
    name: Option<UploadFileName>,
    #[arg(long)]
    json: bool,
}

#[derive(Clone, Debug)]
enum UploadSource {
    StandardInput,
    File(PathBuf),
}

impl UploadSource {
    fn from_argument(argument: OsString) -> Self {
        if argument == STANDARD_INPUT_SOURCE {
            Self::StandardInput
        } else {
            Self::File(argument.into())
        }
    }
}

fn parse_directory(value: &str) -> Result<UploadDirectoryPath, String> {
    UploadDirectoryPath::try_new(value.into()).map_err(|error| error.to_string())
}

fn parse_name(value: &str) -> Result<UploadFileName, String> {
    UploadFileName::try_new(value.to_owned()).map_err(|error| error.to_string())
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let client = crate::rpc::connect(port).await?;
    match arguments.command {
        Command::Constraints => {
            let constraints = client
                .files()
                .get_upload_file_constraints(request(pb::GetUploadFileConstraintsRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner();
            Outcome::json(
                ExitCode::Success,
                &json!({"size_bytes_max": constraints.size_bytes_max}),
            )
        }
        Command::Upload(arguments) => upload(&client, arguments).await,
    }
}

async fn upload(client: &MimuxClient, arguments: UploadArguments) -> Result<Outcome, Error> {
    let (name, data) = read_upload(&arguments.file)?;
    let size_bytes = data.size_bytes_u64();
    let path = client
        .files()
        .upload_file(upload_request(
            pb::UploadFileRequest {
                directory_path: host_path::to_text(arguments.to.as_path()),
                file_name: name.as_str().to_owned(),
                data: data.into_inner(),
            },
            size_bytes,
        ))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .path;
    uploaded(&path, size_bytes, arguments.file.json)
}

pub(crate) async fn upload_project(
    client: &MimuxClient,
    arguments: ProjectUploadArguments,
) -> Result<Outcome, Error> {
    let (name, data) = read_upload(&arguments.file)?;
    let size_bytes = data.size_bytes_u64();
    let path = client
        .files()
        .upload_project_file(upload_request(
            pb::UploadProjectFileRequest {
                project_id: arguments.project_id.to_string(),
                directory_path: arguments
                    .to
                    .map(|directory| host_path::to_text(directory.as_path())),
                file_name: name.as_str().to_owned(),
                data: data.into_inner(),
                host: None,
            },
            size_bytes,
        ))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .path;
    uploaded(&path, size_bytes, arguments.file.json)
}

fn uploaded(path: &str, size_bytes: u64, json_output: bool) -> Result<Outcome, Error> {
    if json_output {
        Outcome::json(
            ExitCode::Success,
            &json!({"path": path, "size_bytes": size_bytes}),
        )
    } else {
        Ok(Outcome::success(format!("Uploaded: {path}")))
    }
}

/// Reads the upload's name and bytes, failing beyond the upload size limit.
fn read_upload(
    arguments: &UploadFileArguments,
) -> Result<(UploadFileName, UploadFileBytes), Error> {
    let (name, data) = match &arguments.source {
        UploadSource::StandardInput => {
            let name = arguments
                .name
                .clone()
                .ok_or_else(|| Error::InvalidInvocation("standard input needs a --name".into()))?;
            let data = read_bounded(std::io::stdin().lock()).map_err(|error| {
                Error::InvalidInvocation(format!("reading standard input failed: {error}"))
            })?;
            (name, data)
        }
        UploadSource::File(source) => {
            let name = match &arguments.name {
                Some(name) => name.clone(),
                None => source
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| {
                        Error::InvalidInvocation("source file needs a UTF-8 name or --name".into())
                    })
                    .and_then(|name| parse_name(name).map_err(Error::InvalidInvocation))?,
            };
            let file = File::open(source).map_err(|error| {
                Error::InvalidInvocation(format!("opening upload source failed: {error}"))
            })?;
            let metadata = file.metadata().map_err(|error| {
                Error::InvalidInvocation(format!("reading upload source metadata failed: {error}"))
            })?;
            if !metadata.is_file() {
                return Err(Error::InvalidInvocation(
                    "upload source must be a file".into(),
                ));
            }
            let data = read_bounded(file).map_err(|error| {
                Error::InvalidInvocation(format!("reading upload source failed: {error}"))
            })?;
            (name, data)
        }
    };
    let data = UploadFileBytes::try_new(data)
        .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
    Ok((name, data))
}

/// Reads one byte past the upload size limit, so an oversized source fails without being read
/// whole.
fn read_bounded(source: impl Read) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    source
        .take(UploadFileBytes::SIZE_BYTES_MAX_U64 + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}
