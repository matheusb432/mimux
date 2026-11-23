use gtl_wire::{
    v1::{
        diff_service_server::DiffServiceServer, project_service_server::ProjectServiceServer,
        repository_service_server::RepositoryServiceServer,
        settings_service_server::SettingsServiceServer, tag_service_server::TagServiceServer,
        terminal_diff_service_server::TerminalDiffServiceServer,
        viewer_service_server::ViewerServiceServer,
    },
    viewer::VIEWER_ROW_MAX_ENCODED_BYTES,
};
use tonic::server::NamedService;

use crate::{
    services::{
        DiffGrpcService, ProjectGrpcService, RepositoryGrpcService, SettingsGrpcService,
        TagGrpcService, TerminalDiffGrpcService, ViewerGrpcService, ViewerServerInfo,
    },
    state::AppState,
};

const MAX_REQUEST_MESSAGE_SIZE: usize = 64 * 1024;
const MAX_RESPONSE_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const VIEWER_MAX_RESPONSE_MESSAGE_SIZE: usize = VIEWER_ROW_MAX_ENCODED_BYTES + 64 * 1024;

pub(crate) const NATIVE_APPLICATION_SERVICE_NAMES: [&str; 7] = [
    DiffServiceServer::<DiffGrpcService>::NAME,
    TerminalDiffServiceServer::<TerminalDiffGrpcService>::NAME,
    ProjectServiceServer::<ProjectGrpcService>::NAME,
    RepositoryServiceServer::<RepositoryGrpcService>::NAME,
    SettingsServiceServer::<SettingsGrpcService>::NAME,
    TagServiceServer::<TagGrpcService>::NAME,
    ViewerServiceServer::<ViewerGrpcService>::NAME,
];

/// The module's services with their message limits.
pub(crate) fn application_routes(state: &AppState) -> tonic::service::Routes {
    let diff_server = DiffServiceServer::new(DiffGrpcService::new(state.clone()))
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
    let terminal_diff_server =
        TerminalDiffServiceServer::new(TerminalDiffGrpcService::new(state.clone()))
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(
                gtl_wire::terminal_diff::MESSAGE_BYTES_MAX
                    .max(gtl_wire::terminal_diff::overview::OVERVIEW_BYTES_MAX),
            );
    let project_server = ProjectServiceServer::new(ProjectGrpcService::new(state.clone()))
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
    let repository_server = RepositoryServiceServer::new(RepositoryGrpcService::new(state.clone()))
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
    let settings_server = SettingsServiceServer::new(SettingsGrpcService::new(state.clone()))
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
    let tag_server = TagServiceServer::new(TagGrpcService::new(state.clone()))
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
    let viewer_server = ViewerServiceServer::new(ViewerGrpcService::new(
        state.clone(),
        ViewerServerInfo::generate(),
    ))
    .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
    .max_encoding_message_size(VIEWER_MAX_RESPONSE_MESSAGE_SIZE);
    tonic::service::Routes::new(diff_server)
        .add_service(terminal_diff_server)
        .add_service(project_server)
        .add_service(repository_server)
        .add_service(settings_server)
        .add_service(tag_server)
        .add_service(viewer_server)
}

#[cfg(any(test, feature = "testing"))]
mod alone;
#[cfg(any(test, feature = "testing"))]
pub(crate) use alone::serve;

#[cfg(test)]
mod tests;
