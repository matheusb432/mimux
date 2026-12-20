set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set positional-arguments

mod android 'just/android.justfile'
mod infra 'just/infra.justfile'
mod git 'just/git.justfile'
mod tasks 'just/tasks.justfile'
mod cli 'just/cli.justfile'
mod frontend 'just/frontend.justfile'
mod gui 'just/gui.justfile'
mod oracle 'just/oracle.justfile'
mod pet 'just/pet.justfile'
mod server 'just/server.justfile'
mod tls 'just/tls.justfile'

_default:
    @just --list --unsorted

# Build the frontend before the backend server that embeds it.
[group('build')]
build *args:
    @{{ if os() == "linux" { "just share-zig-cc" } else { "true" } }}
    @cargo run --quiet -p xtask -- build {{ args }}

# Generate release notices in target/licenses/<target> with cargo-about.
[group('build')]
licenses target=`rustc --print host-tuple`:
    @cargo run --locked --quiet -p xtask -- licenses "$1"

# Archive release binaries from target/<target>/release with their generated notices.
[group('build')]
package target *options:
    @cargo run --locked --quiet -p xtask -- package "$@"

# Build only the Leptos client.
[group('build')]
build-client *args:
    @just frontend build "$@"

# Link the wasm32 lint's build directory, `target/build`, into Cargo's own when Cargo keeps that outside the checkout, as on a
# cache volume, so those builds share its storage and cleanup. An existing `target/build` directory stays in place.
_wasm-build-directory:
    #!/usr/bin/env bash
    set -euo pipefail
    target='{{ justfile_directory() }}/target'
    build_directory=$(cargo metadata --no-deps --format-version 1 | jq -r .build_directory)
    if [[ $build_directory != "$target" && ( -L $target/build || ! -e $target/build ) ]]; then
        mkdir -p "$build_directory/wasm" "$target"
        ln -sfn "$build_directory/wasm" "$target/build"
    fi

# Format workspace code, the GNOME Shell extension, service worker tests, SQL and Markdown outside vendor.
[group('quality')]
fmt *args:
    buf format -w
    cargo fmt
    leptosfmt --quiet crates/mimux-browser/src
    bun fmt gnome-shell crates/mimux-browser/pwa/tests >/dev/null
    just _sql-fix
    rumdl fmt .

# Format SQL with Sqruff: a migration only while it is new or changed against HEAD, since a committed one may already be
# applied under its checksum, and other SQL always.
_sql-fix:
    #!/usr/bin/env bash
    set -euo pipefail
    migrations='crates/mimux-migrator/migrations*/*.sql'
    files=()
    while IFS= read -r -d '' file; do [[ -f $file ]] && files+=("$file"); done < <(
      git ls-files -z --cached --others --exclude-standard -- '*.sql' ":(exclude)$migrations" ':(exclude)vendor'
      git ls-files -z --others --exclude-standard -- "$migrations"
      git diff -z --name-only HEAD -- "$migrations"
    )
    if ((${#files[@]})); then sqruff fix "${files[@]}"; fi

# Lint every tracked or new SQL file outside vendored code with Sqruff; `.sqruffignore` names the files it leaves alone.
_sql-lint:
    #!/usr/bin/env bash
    set -euo pipefail
    files=()
    while IFS= read -r -d '' file; do [[ -f $file ]] && files+=("$file"); done < <(
      git ls-files -z --cached --others --exclude-standard -- '*.sql' ':(exclude)vendor'
    )
    if ((${#files[@]})); then sqruff lint --parsing-errors "${files[@]}"; fi

# Check code and Markdown formatting without modifying files.
[group('quality')]
fmt-check *args:
    buf format --diff --exit-code
    cargo fmt --check
    leptosfmt --quiet --check crates/mimux-browser/src
    bun fmt --check gnome-shell crates/mimux-browser/pwa/tests
    rumdl fmt --check .

# Lint protobuf and SQL, then run Clippy across the workspace and the browser's wasm32 build with warnings denied.
[group('quality')]
lint *args: _check-setup
    buf lint
    just _sql-lint
    just _clippy

# Clippy's arguments are part of Cargo's fingerprint, so `setup` warms `lint` by running this same recipe.
# The wasm32 run builds in its own directory, so it lints beside the host run instead of waiting for
# its build-directory lock; its output follows the host run's.
_clippy: _wasm-build-directory
    #!/usr/bin/env bash
    set -euo pipefail
    wasm_output=$(mktemp)
    trap 'rm -f "$wasm_output"' EXIT
    (
      export CARGO_BUILD_BUILD_DIR='{{ justfile_directory() }}/target/build'
      cargo clippy -p mimux-browser --all-targets --target wasm32-unknown-unknown -- -D warnings
    ) >"$wasm_output" 2>&1 &
    wasm=$!
    host_status=0
    PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo clippy --workspace --all-targets -- -D warnings || host_status=$?
    wasm_status=0
    wait "$wasm" || wasm_status=$?
    cat "$wasm_output" >&2
    exit $((host_status != 0 ? host_status : wasm_status))

# Check advisories across the workspace and keep Slint’s license local to the Android app.
[group('quality')]
check-dependencies:
    mise exec -- cargo deny --locked --workspace check advisories
    mise exec -- cargo deny --locked --workspace --exclude mimux-android check licenses
    mise exec -- cargo deny --locked --manifest-path crates/mimux-android/Cargo.toml --config crates/mimux-android/deny.toml check licenses

# Run the complete read-only static gate.
[group('quality')]
check *args: fmt-check lint
    just check-dependencies
    just git check-wasm
    cargo run --quiet -p xtask -- check-structure
    cargo run --quiet -p xtask -- check-shared-libraries
    cargo run --quiet -p xtask -- schema --check
    ast-grep scan --globs '!vendor/**'
    ast-grep test --test-dir rule-tests --skip-snapshot-tests
    oxlint --deny-warnings gnome-shell

# Apply machine-applicable fixes and reformat.
[group('quality')]
fix *args: _check-setup
    PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo clippy --fix --workspace --all-targets --allow-dirty {{ args }}
    just fmt

# Provision system packages with Mise, then prepare the build.
[group('setup')]
bootstrap *args:
    mise bootstrap --yes {{ args }}

# Share the C compiler wrapper, fetch dependencies, initialize the disposable development database, and build the client the server embeds.
[group('setup')]
prepare-build *args:
    {{ if os() == "linux" { "just share-zig-cc" } else { "" } }}
    cargo fetch {{ args }}
    {{ if os() == "linux" { "just fetch-ghostty-vt" } else { "" } }}
    cargo run --quiet -p xtask -- database-setup
    just build-client

# Prepare the build, then compile what `check` and `test` compile without running tests.
[group('setup')]
setup *args: (prepare-build args)
    just _clippy
    cargo run --quiet -p xtask -- check-shared-libraries
    just _test-suite --no-run

# Stop a gate before it compiles when this checkout lacks what `setup` prepares, as a fresh worktree does, or names a C compiler wrapper that `setup` would replace.
_check-setup:
    @{{ if os() == "linux" { "just share-zig-cc check" } else { "true" } }}
    @cargo run --quiet -p xtask -- check-setup

# Copy the C compiler wrapper into the per-user cache and name the copy in this checkout's Cargo configuration, so this box's checkouts compile C through one path and a compiler cache shares their native builds; `check` writes nothing and fails when that configuration names anything but the wrapper's current copy.
[group('setup')]
[linux]
share-zig-cc mode="write":
    #!/usr/bin/env bash
    set -euo pipefail
    mode={{ quote(mode) }}
    wrapper=.cargo/zig-cc
    configuration=.cargo/zig-cc.local.toml
    digest=$(sha256sum "$wrapper" | cut -d ' ' -f 1)
    # Each wrapper content keeps its own copy, so checkouts on different wrappers build side by side.
    shared="${XDG_CACHE_HOME:-$HOME/.cache}/mimux/zig-cc/${digest:0:16}/zig-cc"
    expected='[env]'
    for architecture in x86_64 aarch64; do
      expected+=$'\n'"CC_${architecture}_unknown_linux_gnu = { value = '$shared', relative = false }"
    done
    shared_is_current() { [[ -x $shared ]] && cmp --silent "$wrapper" "$shared"; }
    configuration_is_current() { [[ -f $configuration && $(<"$configuration") == "$expected" ]]; }
    case $mode in
      check)
        # A checkout that never shared its wrapper compiles C through its own.
        if [[ ! -e $configuration ]] || { shared_is_current && configuration_is_current; }; then exit 0; fi
        echo "$configuration does not name the current shared copy of $wrapper; run \`just setup\` (or \`just share-zig-cc\`)" >&2
        exit 1
        ;;
      write) ;;
      *)
        echo "share-zig-cc takes write or check, not $mode" >&2
        exit 2
        ;;
    esac
    # The configuration quotes the path as a TOML literal string, which holds no single quote or line break.
    if [[ $shared != /* || $shared == *[\'$'\n']* ]]; then
      echo "cannot name $shared in $configuration: it must be absolute, without a single quote or line break" >&2
      exit 1
    fi
    if ! shared_is_current; then
      mkdir -p "${shared%/*}"
      staging=$(mktemp "${shared%/*}/.staging.XXXXXX")
      install -m 755 "$wrapper" "$staging"
      mv "$staging" "$shared"
    fi
    if ! configuration_is_current; then
      # Renamed into place, so a concurrent Cargo never reads a partial file.
      staging=$(mktemp "$configuration.XXXXXX")
      printf '%s\n' "$expected" >"$staging"
      mv "$staging" "$configuration"
    fi

# Cache the pinned Ghostty source and Zig packages that build libghostty-vt offline.
[group('setup')]
[linux]
fetch-ghostty-vt:
    #!/usr/bin/env bash
    set -euo pipefail
    source vendor/libghostty-vt-sys/ghostty-pin.env
    patches=(vendor/libghostty-vt-sys/patches/*.patch)
    patches_sha256=$(cat "${patches[@]}" | sha256sum | cut -d ' ' -f 1)
    if [[ $patches_sha256 != "$GHOSTTY_PATCHES_SHA256" ]]; then
      echo "vendor/libghostty-vt-sys/patches changed; set GHOSTTY_PATCHES_SHA256=$patches_sha256 in ghostty-pin.env" >&2
      exit 1
    fi
    cache="${XDG_CACHE_HOME:-$HOME/.cache}/mimux/ghostty-vt/$GHOSTTY_COMMIT"
    # Each patch set keeps its own source beside the shared packages, so checkouts on different
    # patches build side by side.
    source_dir="$cache/source-${GHOSTTY_PATCHES_SHA256:0:16}"
    if [[ -f $source_dir/build.zig && -d $cache/zig-pkg ]]; then exit 0; fi
    mkdir -p "$cache"
    staging=$(mktemp -d "$cache/.staging.XXXXXX")
    trap 'rm -rf "$staging"' EXIT
    mkdir "$staging/download" "$staging/source"
    curl --fail --location --proto '=https' --tlsv1.2 --silent --show-error \
      --output "$staging/download/ghostty.tar.gz" \
      "https://github.com/ghostty-org/ghostty/archive/$GHOSTTY_COMMIT.tar.gz"
    echo "$GHOSTTY_ARCHIVE_SHA256  $staging/download/ghostty.tar.gz" | sha256sum --check --quiet
    tar --extract --gzip --no-same-owner --strip-components=1 \
      --file "$staging/download/ghostty.tar.gz" --directory "$staging/source"
    rm -r "$staging/download"
    for patch in "${patches[@]}"; do
      patch --directory "$staging/source" --strip 1 --forward --quiet <"$patch"
    done
    if [[ ! -d $cache/zig-pkg ]]; then
      zig=${ZIG:-zig}
      zig_required=$(sed -n 's/^ *\.minimum_zig_version = "\(.*\)",$/\1/p' "$staging/source/build.zig.zon")
      zig_found=$("$zig" version 2>/dev/null || echo "no version")
      # Ghostty accepts only its major.minor, and development builds predate the release API.
      if [[ ! $zig_found =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || ${zig_found%.*} != "${zig_required%.*}" ||
        ${zig_found##*.} -lt ${zig_required##*.} ]]; then
        echo "Ghostty $GHOSTTY_COMMIT needs a Zig $zig_required release, but $zig reports $zig_found; put one on PATH or point ZIG at it" >&2
        exit 1
      fi
      # Zig checks every package, transitive ones included, against the hashes the verified source
      # declares; its throwaway caches stay in the staging directory.
      (cd "$staging/source" && ZIG_GLOBAL_CACHE_DIR="$staging/zig-global" \
        "$zig" build --fetch=all --pkg-dir "$staging/zig-pkg" --cache-dir "$staging/zig-local")
      awk -F'"' '/^  "[^"]+": \{/ { print $2 }' "$staging/source/build.zig.zon.json" |
        while read -r expected; do
          if [[ ! -d $staging/zig-pkg/$expected ]]; then
            echo "Zig did not fetch package $expected into $staging/zig-pkg" >&2
            exit 1
          fi
        done
      mv "$staging/zig-pkg" "$cache/zig-pkg"
    fi
    rm -rf "$source_dir"
    mv "$staging/source" "$source_dir"
    echo "Cached Ghostty $GHOSTTY_COMMIT with its patches for libghostty-vt in $source_dir"

# Check that the release tag names the version shared by the workspace packages.
[group('release')]
[script('bash')]
check-release-tag tag:
    set -euo pipefail
    version=$(cargo metadata --locked --no-deps --format-version 1 | jq -ej '
      [.packages[].version] | unique |
      if length == 1 then .[0] else error("workspace versions disagree: \(.)") end')
    if [[ $1 != "v$version" ]]; then
        echo "Expected release tag v$version, got $1" >&2
        exit 1
    fi

# Run the release gate, rebuild, and deploy the loopback server.
[group('release')]
[unix]
ship *args:
    @cargo run --quiet -p xtask -- ship {{ args }}

# Build and install the named components on this machine only, without SSH or adb: `cli` (mimux and mimux-server), and on Linux `gui` (mimux-gui), `gnome-shell` (Mimux Shell, the GNOME Shell extension that docks the quake), `pet` (mimux-pet), `gtl` (gtl and git-tools), and `pwf` (pwf, pwf-nvim, and pwf-mcp). Without names it installs every component the platform builds, `gnome-shell` only where GNOME Shell is installed. Executables go where `cargo install` puts them, the pet and gtl into `~/.local/bin`, or all into `DIR/bin` with `--prefix DIR`; `--no-build` installs the files `target/install/release` holds, and arguments after `--` reach the Cargo build.
[group('release')]
install *args:
    #!/usr/bin/env bash
    set -euo pipefail
    components=()
    prefix=
    build=yes
    cargo_arguments=()
    while (($#)); do
        case $1 in
            --prefix) prefix=${2:?--prefix takes a directory}; shift 2 ;;
            --prefix=*) prefix=${1#--prefix=}; shift ;;
            --no-build) build=; shift ;;
            --) shift; cargo_arguments=("$@"); break ;;
            -*) echo "install: unknown option $1; arguments after \`--\` reach the Cargo build" >&2; exit 2 ;;
            *) components+=("$1"); shift ;;
        esac
    done
    if [[ -n $prefix && $prefix != /* && $prefix != [A-Za-z]:* ]]; then
        prefix={{ quote(invocation_directory()) }}/$prefix
    fi
    linux=
    if [[ $(uname -s) == Linux ]]; then linux=yes; fi
    if ((${#components[@]} == 0)); then
        if [[ -z $linux ]]; then
            components=(cli)
        elif command -v gnome-shell >/dev/null || [[ :${XDG_CURRENT_DESKTOP:-}: == *:GNOME:* ]]; then
            components=(cli gui gnome-shell pet gtl pwf)
        else
            components=(cli gui pet gtl pwf)
            echo "Leaving out Mimux Shell, the GNOME Shell extension, since GNOME Shell is not installed; \`just install gnome-shell\` installs it anyway."
        fi
    fi
    for component in "${components[@]}"; do
        case $component in
            cli) ;;
            gui | gnome-shell | pet | gtl | pwf)
                if [[ -z $linux ]]; then
                    echo "install: $component installs on Linux only" >&2
                    exit 2
                fi
                ;;
            *)
                echo "install: unknown component $component; choose cli, gui, gnome-shell, pet, gtl, or pwf" >&2
                exit 2
                ;;
        esac
    done
    chosen() {
        local component
        for component in "${components[@]}"; do
            if [[ $component == "$1" ]]; then return 0; fi
        done
        return 1
    }
    # Stamp the executables and the embedded client from the same checkout.
    if [[ -n $build && -z ${MIMUX_BUILD_COMMIT:-} ]] && git rev-parse --verify --quiet HEAD >/dev/null; then
        MIMUX_BUILD_COMMIT=$(git rev-parse --short=8 HEAD)
        MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS=$(git log -1 --format=%ct)
        export MIMUX_BUILD_COMMIT MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS
    fi
    output=target/install/release
    uninstall_hint='`mimux uninstall` removes Mimux again, and with `--purge` also its configuration, data, logs, and caches.'
    if [[ -n $linux ]]; then
        packages=()
        if chosen cli; then packages+=(-p mimux); fi
        if chosen gui; then packages+=(-p mimux-gui); fi
        if chosen pet; then packages+=(-p mimux-pet); fi
        if chosen gtl; then packages+=(-p gtl-cli); fi
        if chosen pwf; then packages+=(-p pwf-app --features pwf-app/nvim,pwf-app/mcp); fi
        if [[ -n $build ]] && ((${#packages[@]})); then
            just share-zig-cc
            # mimux and mimux-gui compile their SQL against the development database.
            if chosen cli || chosen gui; then just infra migrate-dev; fi
            if chosen cli; then just frontend build --release; fi
            if chosen gui; then just fetch-ghostty-vt; fi
            # One build links the binaries in parallel, where an install per package links them in turn.
            cargo build --release --locked --target-dir target/install "${packages[@]}" "${cargo_arguments[@]}"
        fi
    else
        if [[ -z $build ]]; then
            echo "install: --no-build installs on Linux only" >&2
            exit 2
        fi
        # `cargo install` replaces an executable that is running, which macOS and Windows need.
        root=()
        if [[ -n $prefix ]]; then root=(--root "$prefix"); fi
        just cli update ${root[@]+"${root[@]}"} ${cargo_arguments[@]+"${cargo_arguments[@]}"}
        exit 0
    fi
    if [[ -n $prefix ]]; then
        cargo_bin=$prefix/bin
        local_bin=$prefix/bin
    else
        cargo_bin=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin
        local_bin=$HOME/.local/bin
    fi
    directories=()
    # `install` replaces each file rather than writing into a running executable.
    place() {
        local directory=$1 file
        shift
        for file in "$@"; do
            if [[ ! -f $output/$file ]]; then
                echo "install: $output/$file is missing; \`just install\` without --no-build builds it" >&2
                exit 1
            fi
            install -D -m 0755 "$output/$file" "$directory/$file"
        done
        if [[ " ${directories[*]-} " != *" $directory "* ]]; then directories+=("$directory"); fi
    }
    if chosen cli; then place "$cargo_bin" mimux mimux-server; fi
    if chosen gui; then place "$cargo_bin" mimux-gui; fi
    if chosen pwf; then place "$cargo_bin" pwf pwf-nvim pwf-mcp; fi
    if chosen pet; then place "$local_bin" mimux-pet; fi
    if chosen gtl; then place "$local_bin" git-tools; install -D -m 0755 "$output/git-tools" "$local_bin/gtl"; fi
    for directory in ${directories[@]+"${directories[@]}"}; do
        echo "Installed into $directory."
        if [[ :$PATH: != *:"$directory":* ]]; then echo "$directory is not on PATH; add it to run what it holds by name."; fi
    done
    if chosen gnome-shell; then just gui shell-install; fi
    if chosen cli; then echo "$uninstall_hint"; fi

# Install here, restart a running server and Mimo, stop running quake and Ask windows and reopen Ask minimized on GNOME. With the server running, `mimux project deliver` installs the built files on the other box if it can fast-forward to this commit and run them. Finally, `just android update` publishes the signed app here if the Android toolchain is available and updates eligible USB phones. `--force` replaces a build on the other box with commits this checkout lacks. Other arguments reach the Cargo build.
[group('release')]
update *args:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo_arguments=()
    box_arguments=()
    for argument in "$@"; do
        if [[ $argument == --force ]]; then box_arguments+=(--force); else cargo_arguments+=("$argument"); fi
    done
    build=target/install/release
    # Set before `just install` reads it, so the Android step below stamps the same commit.
    MIMUX_BUILD_COMMIT=$(git rev-parse --short=8 HEAD)
    MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS=$(git log -1 --format=%ct)
    export MIMUX_BUILD_COMMIT MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS
    if [[ -n ${MIMUX_BUILD_DELIVERY_PREBUILT:-} ]]; then
        # `mimux project deliver` on the other box copied its build of this commit here, which only
        # Linux boxes deliver.
        if [[ $(uname -s) == Linux ]]; then
            just install --no-build
        fi
    else
        just install -- "${cargo_arguments[@]}"
    fi
    if [[ $(uname -s) == Linux ]]; then
        # The other box's step below runs this recipe there, which updates its pet too.
        "$HOME/.local/bin/mimux-pet" restart
    fi
    # A running quake or Ask window keeps the build it started from, so it stops; the quake's
    # extension starts the new build hidden, and so does this recipe for an Ask window that ran in
    # GNOME, once the server is back, where its sessions and conversations reattach. GNOME Shell
    # keeps the extension it loaded until the next login.
    gui="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin/mimux-gui"
    ask_environment=()
    if [[ $(uname -s) == Linux ]]; then
        "$gui" quake stop \
            || echo "The quake window did not stop; it keeps its old build until it closes." >&2
        # The Ask window's environment names its desktop session, which this recipe may run
        # outside of, as over SSH.
        ask_pid=$("$gui" ask status 2>/dev/null | sed -n 's/.*(pid \([0-9]*\),.*/\1/p')
        if [[ -n $ask_pid ]]; then
            mapfile -d '' ask_environment <"/proc/$ask_pid/environ" || ask_environment=()
        fi
        "$gui" ask stop \
            || echo "The Ask window did not stop; it keeps its old build until it closes." >&2
    fi
    # A running server keeps the build it started from, which newer clients' requests fail
    # against, so it restarts on the new one; terminal sessions outlive it and clients reattach.
    # Setup stops it and registers the service from this install, which a `just ship` deployment
    # would otherwise keep running.
    mimux="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin/mimux"
    server_running=
    if "$mimux" status >/dev/null 2>&1; then
        "$mimux" setup
        "$mimux" up
        # The service manager reports the server started before it answers on its socket, which
        # delivery uses.
        for _ in {1..60}; do
            if "$mimux" project ls >/dev/null 2>&1; then
                server_running=1
                break
            fi
            sleep 0.5
        done
    fi
    # Only GNOME keeps a window minimized from its first frame; elsewhere it would show.
    if (( ${#ask_environment[@]} )) && printf '%s\n' "${ask_environment[@]}" | grep -q '^XDG_CURRENT_DESKTOP=.*GNOME'; then
        env -i "${ask_environment[@]}" setsid -f "$gui" ask --background >/dev/null 2>&1 </dev/null \
            || echo "The Ask window did not start again in the background; its keybinding starts it." >&2
    fi
    # Delivery reads the project's setting from the server, so a box without a running server
    # leaves the other box's build alone.
    if [[ $(uname -s) == Linux && -n $server_running ]]; then
        "$mimux" project deliver "${box_arguments[@]}" --artifact "$build/mimux" --artifact "$build/mimux-server" \
            --artifact "$build/mimux-gui" --artifact "$build/mimux-pet" --artifact "$build/git-tools" \
            --artifact "$build/pwf" --artifact "$build/pwf-nvim" --artifact "$build/pwf-mcp"
    elif [[ $(uname -s) == Linux ]]; then
        echo "The server is not answering, so the other box keeps its build; start it with \`mimux up\` and run \`just update\` again." >&2
    fi
    # The Android app comes last, so whether it updates, skips, or fails leaves the steps above as
    # they were; a failure still fails the update once they are done.
    if [[ -n ${MIMUX_BUILD_DELIVERY_PREBUILT:-} ]]; then
        echo "Android app: skipped; this box installs another box's build without compiling, so \`just android update\` on a box with the Android toolchain publishes the app."
    # This build's server publishes the app and writes the computer list for USB installs.
    elif ! MIMUX_SERVER_EXE="$build/mimux-server" just android update; then
        echo "Android app: the Android step failed; run \`just android update\` again." >&2
        exit 1
    fi

# Run the hot-reloading hermetic development server.
[group('development')]
[unix]
up *args:
    @cargo run --quiet -p xtask -- up {{ args }}

# Stop the detached server.
[group('development')]
down *args: (server::down args)

# Write the README's screenshots of `mimux demo`, in headless Chromium at phone and desktop sizes, into `output`: Home with the sample agents, a project's terminal, a file preview, and a terminal on the desktop.
[group('development')]
demo-screenshots output='.artifacts/demo':
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin demo_screenshots -- "{{ output }}"

# Tile pictures, each shrunk to fit 1200 pixels and labelled with its file name, two to a row into the one picture `output`, so a set of scene pictures is one image to look at.
[group('development')]
contact-sheet output +pictures:
    @mkdir -p "$(dirname "$1")"
    @magick montage -label '%t' -pointsize 28 -fill '#e0e0e0' -background '#1e1e1e' -resize '1200x1200>' -geometry +6+6 -tile 2x -depth 8 "${@:2}" "$1"
    @echo "$1"

# Install matching browsers for performance benchmarks; defaults to Chromium.
[group('setup')]
install-browsers *args:
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- "$@"

# Report server and multiplexer status.
[group('development')]
status *args: (server::status args)

# Select a multiplexer session interactively.
[group('development')]
pick *args: (server::pick args)

# Run host unit, server, and API tests with Nextest, then the GNOME Shell extension's policy tests and the service worker's tests. Extra arguments select a focused Cargo scope.
[group('quality')]
test *args: _check-setup
    @if [ "$#" -eq 0 ]; then just _test-suite && bun test ./gnome-shell/tests ./crates/mimux-browser/pwa/tests; else cargo nextest run "$@"; fi

# The unfocused `test` suite, which `setup` compiles with `--no-run` so their Cargo arguments cannot drift.
_test-suite *args:
    #!/usr/bin/env bash
    set -euo pipefail
    MIMUX_TEST_DATABASE_DIRECTORY=$(mktemp -d)
    export MIMUX_TEST_DATABASE_DIRECTORY
    trap 'rm -rf "$MIMUX_TEST_DATABASE_DIRECTORY"' EXIT
    cargo nextest run --workspace --exclude mimux-browser-benchmarks "$@"

# Run workspace doctests, which Nextest does not execute.
[group('quality')]
test-docs: _check-setup
    @cargo test --doc --workspace --exclude mimux-browser-benchmarks

# Run every host test and doctest.
[group('quality')]
test-all *args:
    @just test "$@"
    @just test-docs

# Check mimux in front of a local app in headless Chromium and WebKit: the bundled stand-in, or the app prepared by the executable `adapter`, or else by the one `MIMUX_LOCAL_APP_ADAPTER` names, as `benchmarks/browser/src/bin/local_app_check/fixture.rs` describes, writing screenshots under `.artifacts/local-app-check/`.
[group('quality')]
e2e-local-app adapter='':
    @just build --release
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium webkit
    @for browser in chromium webkit; do MIMUX_LOCAL_APP_ADAPTER="${1:-${MIMUX_LOCAL_APP_ADAPTER:-}}" MIMUX_BROWSER="$browser" PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin local_app_check || exit 1; done

# Check the phone app's pwf tab in headless Chromium against stand-in pwf and git-tools: opening, returning, and the controls following pwf.
[group('quality')]
e2e-tool-companions:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin tool_companions_check

# Check, in headless Chromium at phone size against a stand-in pwf, that marking two tasks in the tasks sheet and starting them runs one `pwf session` on both with the agent, effort, and snippet chosen, and that a task's own Start then begins with those choices.
[group('quality')]
e2e-task-session:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin task_session_check

# Check, in headless WebKit and Chromium at the iPhone 11's size, the upload of several files picked at once: Files confirms them in one dialog and stores each, numbering a second file of the same name, a pick holding a file over the limit selects nothing and names that file, and, in Chromium, the terminal's quick upload lists every stored path, writing screenshots under `.artifacts/upload-batch-check/`.
[group('quality')]
e2e-upload-batch:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- webkit chromium
    @for browser in webkit chromium; do MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER="$browser" PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin upload_batch_check || exit 1; done

# Check, in headless Chromium at phone size against a configured host whose stand-in `ssh` and `tailscale` report it asleep, with its Mimux stopped, or cut off from the network, what the app does of each: where it lands, the rail's mark and sheet for an asleep host, the away panel, the status mark and its details, the tab's reason, Connections, Wake and its progress against a stand-in home network, the tabs' return once the host answers, the refusal to wake from another network, a refused session creation, a tab whose missing session starts without asking or says why it did not, a refused tab whose host returns without its session, and the status once the server itself goes silent, with its link to a configured wake relay or without one, in English and Brazilian Portuguese, writing a screenshot of each into `output`.
[group('quality')]
e2e-host-unavailable output='.artifacts/host-unavailable-check':
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin host_unavailable_check -- "{{ output }}"

# Check, in headless Chromium at phone size, the home phone screen against the wake relay mimux-android runs, on the loopback address with stand-in computers and network, and a server whose configuration names it: opening from Connections and from the status details while no computer answers, the computers' states, Wake and its progress, the phone away from the home Wi-Fi, and the relay's own page once the relay is gone or its certificates are out of date, in English and Brazilian Portuguese, writing a screenshot of each into `output`.
[group('quality')]
e2e-home-phone output='.artifacts/home-phone-check':
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin home_phone_check -- "{{ output }}"

# Check, in headless Chromium at phone size, a browser paired through a code bound to a made-up passcode against a server and the wake relay mimux-android runs: the lock screen before any saved workspace, a wrong passcode, unlocking, a reload that stays unlocked, the server refusing the device without its unlock, relocking once the page's clock moved past the hidden time allowed, the home phone within the lock screen, and too many wrong passcodes, in English and Brazilian Portuguese, writing a screenshot of each into `output`.
[group('quality')]
e2e-device-lock output='.artifacts/device-lock-check':
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin device_lock_check -- "{{ output }}"

# Check, in headless Chromium at phone size, that the app leaves a box that announces its sleep at once and says why, offers to wake it from the other box and says it is waking it, and names the sleep when the other box is asleep too, against two isolated servers, one with a stand-in logind, in English and Brazilian Portuguese, writing screenshots under `output`.
[group('quality')]
e2e-box-sleep output='.artifacts/box-sleep-check':
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin box_sleep_check -- "{{ output }}"

# Check, in headless Chromium at phone size, that the app reports its start and stream session to its server, that a panic shows the reload notice in English and Brazilian Portuguese and reaches the server once the notice reloads the page, that Connections lists both, and that sessions lost while the page was hidden are recorded as hidden and one lost in use as visible, writing screenshots under `.artifacts/client-events-check/`.
[group('quality')]
e2e-client-events:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin client_events_check

# Check, in headless Chromium at phone size, that the Details screen's Closed list finds a closed thread older than the newest it lists, reopens it from its row, and says when nothing matches, writing screenshots under `.artifacts/closed-search-check/`.
[group('quality')]
e2e-closed-search:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin closed_thread_search_check

# Check Home's project removal, undo, activity grouping, and add sheet in headless Chromium and WebKit.
[group('quality')]
e2e-home-projects:
    @just build
    @just install-browsers chromium webkit
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin home_projects_check
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=webkit PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin home_projects_check

# Check, in headless Chromium at phone size, that a swipe scrolls a terminal's history by the same lines after the terminal loses rows as before.
[group('quality')]
e2e-terminal-scroll:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin terminal_scroll_check

# Check one private herdr-core session in two Chromium viewports across input, automatic replies and a split Kitty image.
[group('quality')]
e2e-terminal-shared:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin terminal_shared_check

# Check, in headless Chromium at phone size, how an app that holds only its pairing cookie obtains a device credential of its own: when several windows open together, when only the cookie answers for a credential another computer issued, and when the browser keeps no storage, writing failures and server logs under `.artifacts/device-credential-check/`.
[group('quality')]
e2e-device-credential:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin device_credential_check

# Check, in headless Chromium at phone size, that keys typed while a terminal reconnects reach its session once each: as the page returns to a closed, late, or abandoned stream connection, and while the tab reconnects after a loss.
[group('quality')]
e2e-terminal-input:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin terminal_input_check

# Check, in headless Chromium at phone size, that a shown terminal that spent its tries while the app's stream session could not open attaches again by itself once the session opens, without a reload, a page return, or being shown again, after the app refreshed in place on learning its box's name, as after a move to another box.
[group('quality')]
e2e-terminal-recovery:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin terminal_recovery_check

# Check, in headless Chromium at phone size, that the app says how long ago the saved data it shows was saved: it saves the workspace under a clock set two days back, launches again while the server answers nothing, and reads the status mark's label and details, then that the mark leaves once the server answers, in English and Brazilian Portuguese, writing screenshots into `output`.
[group('quality')]
e2e-saved-data output='.artifacts/saved-data-check':
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin saved_data_check -- "{{ output }}"

# Check the different-version notice in headless Chromium at phone size against a client and server built with a fixed build identity, writing screenshots under `.artifacts/version-notice-check/`.
[group('quality')]
e2e-version-notice:
    #!/usr/bin/env bash
    set -euo pipefail
    export MIMUX_BUILD_COMMIT=0123abcd MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS=1795244820
    just build
    PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    MIMUX_BROWSER=chromium MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin version_notice_check

# Check in headless Chromium that Update app installs the client of another box the app uses and keeps it once the box that served the app answers with an older one, against a client and server built with a fixed build identity.
[group('quality')]
e2e-app-update:
    #!/usr/bin/env bash
    set -euo pipefail
    export MIMUX_BUILD_COMMIT=0123abcd MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS=1795244820
    just build
    PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    PW_EXPERIMENTAL_SERVICE_WORKER_NETWORK_EVENTS=1 MIMUX_BROWSER=chromium MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin app_update_check

# Check in headless Chromium that the installed app waits for a slow server once the browser evicted the copy its service worker keeps, and starts its previous copy offline after an update whose build files never arrived.
[group('quality')]
e2e-app-launch:
    #!/usr/bin/env bash
    set -euo pipefail
    just build
    PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    PW_EXPERIMENTAL_SERVICE_WORKER_NETWORK_EVENTS=1 MIMUX_BROWSER=chromium MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin app_launch_check

# Check, in headless Chromium at phone size, that the app page runs under its content security policy without a refusal while its WebTransport session carries a stand-in app's item to Home and the item opens the app's frame, writing a failure's screenshot and the server log under `.artifacts/content-security-check/`.
[group('quality')]
e2e-content-security:
    @just build
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- chromium
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/debug/mimux-server" MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin content_security_check

# Collect Nextest and doctest coverage, then remove the isolated coverage target.
[group('quality')]
coverage *args: _check-setup
    @if [ "$#" -eq 0 ]; then \
      cargo llvm-cov nextest --workspace --exclude mimux-browser-benchmarks; \
    else \
      cargo llvm-cov nextest "$@"; \
    fi
    @RUSTC_BOOTSTRAP=1 cargo llvm-cov --doc --workspace --exclude mimux-browser-benchmarks
    @cargo clean --target-dir target/llvm-cov-target

# Compare Criterion benchmarks against the local baseline. Use --update to replace it.
[arg("benchmark", help="Benchmark target or all", pattern="all|agents|application-sqlite|file-listing|file-search|terminal-activity|terminal-engine|terminal-frame|terminal-glyphs|terminal-quick-read|terminal-transport|terminal-wire")]
[arg("case", help="Exact Criterion benchmark case")]
[arg("update", long="update", value="--save-baseline local", help="Compare and replace the local baseline")]
[arg("quick", long="quick", value="--quick", help="Stop once Criterion reaches statistical significance")]
[group('performance')]
bench benchmark="all" case="" update="--baseline local" quick="":
    CRITERION_HOME="{{ justfile_directory() }}/.artifacts/benchmarks/criterion" cargo bench --locked -p mimux-benchmarks {{ if benchmark == "all" { "--bench agents --bench application_sqlite --bench file_listing --bench file_search --bench terminal_activity --bench terminal_engine --bench terminal_frame --bench terminal_glyphs --bench terminal_quick_read --bench terminal_transport --bench terminal_wire" } else { "--bench " + replace(benchmark, "-", "_") } }} -- {{ if case == "" { "" } else { quote(case) + " --exact" } }} {{ update }} {{ quick }}

# Measure project Git-ignore filtering through the release server's gRPC boundary.
[group('performance')]
bench-files *args:
    @cargo build --locked --release -p mimux-server
    @cargo run --locked --release -p mimux-benchmarks --bin file_ignore_report -- {{ args }}

# Measure Files catalog requests and SQLite reads with the release application.
[group('performance')]
bench-projects *args:
    @just build-client --release
    @cargo build --locked --release -p mimux-benchmarks --bin project_catalog_server
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/release/project_catalog_server" PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" MIMUX_BROWSER=chromium cargo run --locked --release -p mimux-browser-benchmarks --bin project_catalog_report -- {{ args }}

# Measure the vendored xterm renderer in a pinned Playwright browser.
[arg("case", help="Run one xterm case, such as write/4k")]
[arg("fast", long="fast", value="write/4k", help="Run only the bounded write/4k case")]
[group('performance')]
bench-browser case="" fast="":
    @just build --release
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers
    @{{ if fast + case == "" { "" } else { "MIMUX_BENCH_CASE=" + quote(if fast == "" { case } else { fast }) } }} PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo bench --locked -p mimux-browser-benchmarks --bench terminal_xterm

# Compare release-browser Terminal, Files, and Settings swipes with local baselines.
[group('performance')]
bench-swipes *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin terminal_swipe_report -- {{ args }}

# Compare browser renderer memory and CPU for 4-10 open terminals.
[group('performance')]
bench-terminal-browser *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin terminal_browser_report -- {{ args }}

# Compare source preview CPU and memory, including cached reopening.
[group('performance')]
bench-file-preview *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin file_preview_report -- {{ args }}

# Upload 100 MiB through the browser over a throttled uplink that drops twice, and report the bytes sent.
[group('performance')]
bench-upload-resume *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin upload_resume_report -- {{ args }}

# Compare visible TUI catch-up and simulated foreground recovery through isolated tmux.
[group('performance')]
bench-terminal-stream *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin terminal_stream_report -- {{ args }}

# Compare terminal network traffic and input latency through a constrained UDP link.
[group('performance')]
bench-terminal-network *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin terminal_network_report -- {{ args }}

# Compare profile workspace project-list rendering against the local baseline.
[group('performance')]
bench-terminal-picker *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin terminal_picker_report -- {{ args }}

# Compare profile editor rendering with the local baseline, excluding setup and saving.
[group('performance')]
bench-profile-projects *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-browser-benchmarks --bin profile_projects_report -- {{ args }}
