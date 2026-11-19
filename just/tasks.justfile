set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# Run pwf's process suites, its CLI contracts, user journeys, Neovim plugin, and MCP server, as release binaries against the tasks module alone.
[group('tasks')]
test-process *args:
    cargo build --release --locked -p pwf-app --features pwf-app/nvim,pwf-app/mcp
    cargo build --release --locked -p pwf-tests --bin pwf-test-server
    cargo nextest run --profile process -p pwf-tests --test binary --test e2e --test plugin --test stdio {{ args }}
