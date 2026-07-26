set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# build + install sapp-serve into ~/.cargo/bin
install:
    @cargo install --path crates/backend/server --locked

# build the sapp-serve release binary (crates/backend/server/)
build:
    @cargo build --release --manifest-path crates/backend/server/Cargo.toml

# build the Leptos client (Trunk -> crates/frontend/client/dist/, embedded by sapp-serve)
build-client:
    @NO_COLOR=true trunk --config crates/frontend/client/Trunk.toml build --release
    @touch crates/frontend/client/dist/.gitkeep

# start sapp-serve detached on 127.0.0.1 (mirror mode if SAPP_SESSION is set)
up: build
    @target/release/sapp-serve up

# stop sapp-serve
down:
    @target/release/sapp-serve down

# loopback assertion + multiplexer session list (`just status --json` for machine output)
status *flags:
    @target/release/sapp-serve status {{ flags }}

# interactive multiplexer session picker (what each multiplex connection runs)
pick: build
    @target/release/sapp-serve pick

# rebuild client + sapp-serve (re-embeds crates/frontend/client/dist) and restart
rebuild:
    @-target/release/sapp-serve down
    @NO_COLOR=true trunk --config crates/frontend/client/Trunk.toml build --release
    @touch crates/frontend/client/dist/.gitkeep
    @cargo build --release --manifest-path crates/backend/server/Cargo.toml
    @target/release/sapp-serve up
