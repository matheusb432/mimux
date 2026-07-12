set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# expose sapp-serve on the tailnet via `tailscale serve` (HTTPS 443 -> 127.0.0.1:SAPP_PORT)
up:
    @cargo run --quiet -p xtask -- tls up

# stop the HTTPS proxy (`tailscale serve reset`)
down:
    @cargo run --quiet -p xtask -- tls down

# report whether tailscale serve exposes HTTPS on the tailnet; exits 3 when not
status:
    @cargo run --quiet -p xtask -- tls status

# run Rust unit tests for the tls verbs and the tailscale/env helpers
test:
    @cargo test --quiet -p xtask commands::tls::
    @cargo test --quiet -p xtask tailscale::
    @cargo test --quiet -p xtask env::
