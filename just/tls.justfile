set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set dotenv-load

# Expose mimux-server on the tailnet with Tailscale Serve.
up *args:
    @cargo run --quiet -p xtask -- tls up {{ args }}

# Stop the tailnet HTTPS proxy.
down *args:
    @cargo run --quiet -p xtask -- tls down {{ args }}

# Report whether Tailscale Serve exposes HTTPS.
status *args:
    @cargo run --quiet -p xtask -- tls status {{ args }}
