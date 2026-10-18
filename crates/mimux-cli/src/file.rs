use std::{fs::File, io::Read as _, path::PathBuf};

use clap::{Args, Subcommand};
use mimux_client::{MimuxClient, request, upload_request};
use mimux_models::{
    ProjectId, UploadDirectoryPath, UploadFileBytes, UploadFileName,
    connections::ConfiguredServerPort,
};
use mimux_wire::pb;
use serde_json::json;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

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
    /// Local file to upload.
    source: PathBuf,
    /// Absolute destination directory on the server.
    #[arg(long, value_parser = parse_directory)]
    to: UploadDirectoryPath,
    /// Destination filename; defaults to the local file's name.
    #[arg(long, value_parser = parse_name)]
    name: Option<UploadFileName>,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
pub(crate) struct ProjectUploadArguments {
    #[arg(value_parser = crate::cli::parse_project_id)]
    pub(crate) project_id: ProjectId,
    #[command(flatten)]
    pub(crate) upload: UploadArguments,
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
        Command::Upload(arguments) => upload(&client, None, arguments).await,
    }
}

pub(crate) async fn upload(
    client: &MimuxClient,
    project: Option<ProjectId>,
    arguments: UploadArguments,
) -> Result<Outcome, Error> {
    let name = match arguments.name {
        Some(name) => name,
        None => arguments
            .source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                Error::InvalidInvocation("source file needs a UTF-8 name or --name".into())
            })
            .and_then(|name| parse_name(name).map_err(Error::InvalidInvocation))?,
    };
    let file = File::open(&arguments.source).map_err(|error| {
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
    let mut data = Vec::new();
    file.take(UploadFileBytes::SIZE_BYTES_MAX_U64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| {
            Error::InvalidInvocation(format!("reading upload source failed: {error}"))
        })?;
    let data = UploadFileBytes::try_new(data)
        .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
    let size_bytes = data.size_bytes_u64();
    let path = match project {
        Some(project) => {
            client
                .files()
                .upload_project_file(upload_request(pb::UploadProjectFileRequest {
                    project_id: project.to_string(),
                    directory_path: mimux_models::host_path::to_text(arguments.to.as_path()),
                    file_name: name.as_str().to_owned(),
                    data: data.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .path
        }
        None => {
            client
                .files()
                .upload_file(upload_request(pb::UploadFileRequest {
                    directory_path: mimux_models::host_path::to_text(arguments.to.as_path()),
                    file_name: name.as_str().to_owned(),
                    data: data.into_inner(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .path
        }
    };
    if arguments.json {
        Outcome::json(
            ExitCode::Success,
            &json!({"path": path, "size_bytes": size_bytes}),
        )
    } else {
        Ok(Outcome::success(format!("Uploaded: {path}")))
    }
}
