set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# Build the Leptos frontend.
[group('frontend')]
build *args:
    @NO_COLOR=true trunk --config crates/mimux-browser/Trunk.toml build {{ args }}
    @touch crates/mimux-server/browser-dist/.gitkeep

# Regenerate the embedded Maple Mono font assets.
[group('frontend')]
update-fonts *args:
    @cargo run --quiet -p xtask -- update-fonts {{ args }}
