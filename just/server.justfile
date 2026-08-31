set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# Stop the detached server.
[group('server')]
down *args:
    @target/release/mimux-server down {{ args }}

# Report server and multiplexer status.
[group('server')]
status *args:
    @target/release/mimux-server status {{ args }}

# Select a multiplexer session interactively.
[group('server')]
pick *args:
    @target/release/mimux-server pick {{ args }}
