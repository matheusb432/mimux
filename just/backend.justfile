set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set dotenv-load

# Build the backend server.
build *args:
    @cargo build --manifest-path crates/backend/server/Cargo.toml {{ args }}

# Install mimux-serve into Cargo's binary directory.
install *args:
    @cargo install --path crates/backend/server --locked {{ args }}

# Refresh or check the backend SQLx query cache.
prepare-sqlx *args:
    @cargo run --quiet -p xtask -- prepare {{ args }}

# Stop the detached server.
down *args:
    @target/release/mimux-serve down {{ args }}

# Report server and multiplexer status.
status *args:
    @target/release/mimux-serve status {{ args }}

# Select a multiplexer session interactively.
pick *args:
    @target/release/mimux-serve pick {{ args }}
