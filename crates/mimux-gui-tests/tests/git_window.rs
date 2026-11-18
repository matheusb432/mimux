//! The git window's client against a real server: it reaches the git module's viewer services on
//! the server's authenticated listener with the host credential, and nothing else does.

use gtl_client::{ChannelAuthorization, ViewerClient, ViewerClientError};

use crate::support::{self, Server};

#[tokio::test]
async fn the_git_window_reaches_the_git_module_with_the_host_credential() {
    let executables = tempfile::tempdir().unwrap();
    support::write_executable(executables.path(), "tmux", "#!/bin/sh\nexit 0\n");
    let server = Server::start(executables.path(), "");

    let mut viewer = support::within("the git module", server.access().connect_git_viewer())
        .await
        .unwrap();
    let shell = viewer.get_shell().await.unwrap();
    assert!(shell.tabs.is_empty(), "{:?}", shell.tabs);

    let refused = ViewerClient::connect_authenticated(
        format!("http://127.0.0.1:{}", server.port()),
        ChannelAuthorization::default(),
    )
    .await
    .err();
    assert_eq!(refused, Some(ViewerClientError::Disconnected));
}
