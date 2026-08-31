set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# Enable the Mimux Tailscale Serve mapping.
[group('tls')]
up *args:
    @cargo run --quiet -p mimux-cli -- tailscale enable {{ args }}

# Disable only the Mimux root HTTPS handler.
[group('tls')]
down *args:
    @cargo run --quiet -p mimux-cli -- tailscale disable {{ args }}

# Inspect the Mimux Tailscale Serve mapping.
[group('tls')]
status *args:
    @cargo run --quiet -p mimux-cli -- tailscale status {{ args }}
