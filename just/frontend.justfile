set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set dotenv-load

# Build the Leptos frontend.
build *args:
    @NO_COLOR=true trunk --config crates/frontend/mimux-client/Trunk.toml build {{ args }}
    @touch crates/frontend/mimux-client/dist/.gitkeep

# Regenerate the embedded Maple Mono font assets.
update-fonts *args:
    @cargo run --quiet -p xtask -- update-fonts {{ args }}
