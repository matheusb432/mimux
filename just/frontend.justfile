set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set positional-arguments

# Build the Leptos frontend.
[group('frontend')]
build *args:
    @cargo run --quiet -p xtask -- build-client -- "$@"

# Regenerate the embedded Maple Mono font assets from the TTF files in the folder `MIMUX_FONT_SRC_DIR` names.
[group('frontend')]
update-fonts *args:
    @cargo run --quiet -p xtask -- update-fonts {{ args }}
