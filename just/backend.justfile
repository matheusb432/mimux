set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# Build the backend server and its migration process.
build *args:
    @cargo run --quiet -p xtask -- database-setup
    @cargo build -p mimux-server -p mimux-migrator {{ args }}

# Install the complete Mimux runtime into Cargo's binary directory.
install *args:
    @just install {{ args }}

# Apply migrations to the platform application database.
migrate:
    @cargo run --quiet -p xtask -- database-setup
    @cargo run --quiet -p mimux-migrator

# Apply migrations to the disposable database used by local SQL compilation and `just up`.
migrate-dev:
    @cargo run --quiet -p xtask -- database-setup

# Refresh or check the deterministic SQLite schema snapshot.
schema *args:
    @cargo run --quiet -p xtask -- schema {{ args }}

# Stop the detached server.
down *args:
    @target/release/mimux-server down {{ args }}

# Report server and multiplexer status.
status *args:
    @target/release/mimux-server status {{ args }}

# Select a multiplexer session interactively.
pick *args:
    @target/release/mimux-server pick {{ args }}
