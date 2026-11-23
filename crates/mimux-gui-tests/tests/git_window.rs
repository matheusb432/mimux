//! The git window's client against a real server: it reaches the git module's viewer services on
//! the local socket of the server's instance.

use crate::support::{self, Server};

#[tokio::test]
async fn the_git_window_reaches_the_git_module_on_its_servers_socket() {
    let executables = tempfile::tempdir().unwrap();
    support::write_executable(executables.path(), "tmux", "#!/bin/sh\nexit 0\n");
    let server = Server::start(executables.path(), "");

    let mut viewer = support::within("the git module", server.access().connect_git_viewer())
        .await
        .unwrap();
    let shell = viewer.get_shell().await.unwrap();
    assert!(shell.tabs.is_empty(), "{:?}", shell.tabs);
}
