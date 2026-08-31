set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# Build the backend server.
[group('infra')]
build *args:
    @cargo run --quiet -p xtask -- database-setup
    @cargo build -p mimux-server {{ args }}

# Apply migrations to the platform application database.
[group('infra')]
migrate:
    @cargo run --quiet -p xtask -- migrate

# Apply migrations to the disposable database used by local SQL compilation and `just up`.
[group('infra')]
migrate-dev:
    @cargo run --quiet -p xtask -- database-setup

# Refresh or check the deterministic SQLite schema snapshot.
[group('infra')]
schema *args:
    @cargo run --quiet -p xtask -- schema {{ args }}
