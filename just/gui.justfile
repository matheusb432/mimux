set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set positional-arguments

_default:
    @just --list gui

# Build the native terminal application.
build *args:
    cargo build -p mimux-gui {{ args }}

# Cache the pinned libghostty-vt source, then install the native terminal application; arguments reach `cargo install`.
[linux]
install *args:
    just fetch-ghostty-vt
    cargo install --path crates/mimux-gui --locked --force --target-dir target/install {{ args }}

# Run mimux-gui's tests that need GTK, which `just test` skips as ignored, each in its own process on one private display, failing when one fails or outlasts a minute; arguments filter them by name as a test binary's do.
[linux]
[script('bash')]
gtk-tests *args:
    set -Eeuo pipefail
    mapfile -t binaries < <(cargo test --quiet --locked -p mimux-gui --no-run --message-format=json |
      jq -r 'select(.reason == "compiler-artifact" and .profile.test and .executable != null) | .executable')
    (( ${#binaries[@]} )) || { echo "could not find mimux-gui's built tests" >&2; exit 1; }
    state=$(mktemp -d -t mimux-gui-gtk-tests.XXXXXX)
    trap 'rm -rf "$state"' EXIT
    # Test names hold no spaces, so each line is a name, then the binary that runs it.
    for binary in "${binaries[@]}"; do
      "$binary" --list --ignored --format terse "$@" | sed -n 's/: test$//p' | while read -r name; do
        printf '%s %s\n' "$name" "$binary"
      done
    done >"$state/tests"
    [[ -s $state/tests ]] || { echo "no GTK test matches $*" >&2; exit 1; }
    mkdir -m 700 "$state/runtime"
    mkdir -p "$state/home" "$state/tmp"
    # GTK refuses a second thread's initialization, so each test runs in a process of its own.
    session='status=0
    while read -r name binary; do
      if output=$(timeout 60 "$binary" --ignored --exact "$name" </dev/null 2>&1); then
        echo "ok      $name"
      else
        echo "FAILED  $name"
        printf "%s\n" "$output"
        status=1
      fi
    done <"$1"
    exit "$status"'
    # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
    systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=600 \
      -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$state/home" XDG_CONFIG_HOME="$state/config" \
      XDG_DATA_HOME="$state/data" XDG_CACHE_HOME="$state/cache" XDG_STATE_HOME="$state/state" \
      XDG_RUNTIME_DIR="$state/runtime" TMPDIR="$state/tmp" GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 \
      GTK_A11Y=none GIO_USE_VFS=local \
      xvfb-run --auto-servernum --server-args='-screen 0 1360x860x24' \
      dbus-run-session -- bash -c "$session" bash "$state/tests"

# Draw the Agents sidebar with invented agents on a private display, into `.artifacts/agents-sidebar/`, failing if a scene panics or the arrival scene finds a row or zone spilling out of its box; the `glass-` scenes draw its column over a terminal running an invented shader, and arguments such as `--blur-radius 24 --tint 'rgba(10, 8, 20, 0.3)'` tune their glass (`mimux-gui dev-agents --help` lists them).
[linux]
[script('bash')]
agents-preview *args:
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m .artifacts/agents-sidebar)
    mkdir -p "$output"
    for scene in triage calm compact review stale resume busy empty reopen arrival restart restart-limit glass-triage glass-calm glass-compact glass-resume glass-plain; do
      # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
      systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
        -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=2 LIBGL_ALWAYS_SOFTWARE=1 \
        xvfb-run --auto-servernum --server-args='-screen 0 2800x1800x24' \
        dbus-run-session -- "$gui" dev-agents --scene "$scene" --output "$output/$scene.png" "$@"
      echo "$output/$scene.png"
    done

# Open the tab menu on invented tabs on a private display and write the window with its menu into `output`, one picture per scene: a live tab, a stopped tab, a tab with agents, Kill asking to confirm on the live and the agents tab, a tab on an offline host, the quake's, and a quake too short for its menu; then the quake's session list, and the list asking to confirm a kill.
[linux]
[script('bash')]
tab-menu output='.artifacts/tab-menu':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    for scene in live stopped agent kill agent-kill offline quake quake-short quake-list quake-list-kill; do
      # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
      systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
        -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=2 LIBGL_ALWAYS_SOFTWARE=1 \
        xvfb-run --auto-servernum --server-args='-screen 0 2400x1200x24' \
        dbus-run-session -- "$gui" dev-tab-menu --scene "$scene" --output "$output/$scene.png"
      echo "$output/$scene.png"
    done

# Open the task picker on invented pwf tasks over invented tabs and terminal text on a private display and write the window into `output`, one picture per scene: the tasks beside the highlighted task's preview, two tasks marked with snippets, an agent, an effort, a model, and a prompt chosen and a mark refused, a fetch that failed, a window too narrow for the preview, a window shorter than the picker, and the New task row: after Page Down past matching tasks, alone for shorthand no task matches, blocked on a tab outside every project, joining marked tasks, after Alt+Enter added it, and after an add pwf never answered.
[linux]
[script('bash')]
task-picker output='.artifacts/task-picker':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    for scene in default options failed narrow small new-title new-shorthand new-outside new-marked new-added new-failed; do
      # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
      systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
        -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=2 LIBGL_ALWAYS_SOFTWARE=1 \
        xvfb-run --auto-servernum --server-args='-screen 0 2800x1800x24' \
        dbus-run-session -- "$gui" dev-task-picker --scene "$scene" --output "$output/$scene.png"
      echo "$output/$scene.png"
    done

# Draw the Ask window's label row over invented conversation text on a private display into `output`.
[linux]
[script('bash')]
ask-chrome output='.artifacts/ask-chrome':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
    systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
      -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=2 LIBGL_ALWAYS_SOFTWARE=1 \
      xvfb-run --auto-servernum --server-args='-screen 0 2400x1200x24' \
      dbus-run-session -- "$gui" dev-ask --output "$output/ask-chrome.png"
    echo "$output/ask-chrome.png"

# Open each of the window's panels over invented agents and tabs on a private display and write the window into `output`, one picture per panel: none, so its header and tab row show over the terminal, the usage details, a question's options, the profile selector, a tab's menu with agents, the Appearance panel's Animation choices, the session palette, and the task picker, each over a terminal running an animated shader that blurs beneath the panel, and the window without a panel, the palette, and the picker again over a terminal without one, as `-plain` pictures; then the tab menu's scenes from `tab-menu`, over invented terminal text, into `output/tab-menu`.
[linux]
[script('bash')]
panels output='.artifacts/panels':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    for picture in chrome usage answers profile tab-menu appearance palette task-picker chrome-plain palette-plain task-picker-plain; do
      panel=${picture%-plain}
      plain=()
      [[ $picture == "$panel" ]] || plain=(--plain)
      # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
      systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
        -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=2 LIBGL_ALWAYS_SOFTWARE=1 \
        xvfb-run --auto-servernum --server-args='-screen 0 2800x1800x24' \
        dbus-run-session -- "$gui" dev-agents --scene "panel-$panel" "${plain[@]}" --output "$output/$picture.png"
      echo "$output/$picture.png"
    done
    just gui tab-menu "$output/tab-menu"

# Drag invented project tabs with xdotool on a private display, then close a tab that is not shown with the close button it shows while hovered, move the pointer off the row, and click another tab that is not shown, writing the window mid-drag in tab mode, after the tab's drop, mid-drag in rail mode, after the run's drop, after Esc cancelled a drag, with the hovered tab's close button, with the closed tab's neighbors held, and with them widened into `output`, failing if a drop leaves another order than the drag asked for, a drag selects a tab, the hovered tab shows no close button or its click selects it, the next tab does not slide under the pointer, the tabs do not fill the row once the pointer leaves, or a click on a tab that is not shown does not select it.
[linux]
[script('bash')]
tab-drag output='.artifacts/tab-drag':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
    systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
      -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=1 LIBGL_ALWAYS_SOFTWARE=1 \
      xvfb-run --auto-servernum --server-args='-screen 0 1360x860x24' \
      dbus-run-session -- "$gui" dev-tab-drag --output "$output"

# Drag the Agents column's edge with xdotool on a private display, writing each drawn frame's pointer and edge positions, a screencast, and the final picture into `.artifacts/agents-sidebar-resize/`, failing if the edge strays from the pointer or the grid reflows other than once; arguments reach `mimux-gui dev-agents`.
[linux]
[script('bash')]
agents-drag *args:
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m .artifacts/agents-sidebar-resize)
    mkdir -p "$output"
    # Records the display beside the drag, then stops the recording however the drag ended.
    drag='ffmpeg -nostdin -loglevel error -y -f x11grab -draw_mouse 1 -framerate 30 -video_size 1360x860 -i "$DISPLAY" -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$2/drag.mp4" &
    recorder=$!
    status=0
    "$1" dev-agents --scene glass-triage --output "$2/drag-end.png" --drag-log "$2/drag.tsv" "${@:3}" || status=$?
    kill -INT "$recorder"
    wait "$recorder" || true
    exit "$status"'
    # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
    systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
      -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=1 LIBGL_ALWAYS_SOFTWARE=1 \
      xvfb-run --auto-servernum --server-args='-screen 0 1360x860x24' \
      dbus-run-session -- bash -c "$drag" bash "$gui" "$output" "$@"
    echo "$output/drag.tsv"
    echo "$output/drag.mp4"

# Install Mimux Shell, the GNOME Shell extension that docks and toggles the quake, into the user's GNOME Shell extensions with its schema compiled, and say whether the running GNOME Shell needs a re-login to load it; enabling it is left to the user.
[linux]
[script('bash')]
shell-install:
    set -Eeuo pipefail
    uuid=mimux-shell@mimux.github.io
    source="gnome-shell/$uuid"
    extensions="${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions"
    target="$extensions/$uuid"
    # The installed build names its sources, so a running GNOME Shell can tell an older one.
    build=$(cd gnome-shell && find "$uuid" -type f | LC_ALL=C sort | xargs sha256sum | sha256sum | cut -c1-16)
    mkdir -p "$extensions"
    staging=$(mktemp -d "$extensions/.$uuid.XXXXXX")
    trap 'rm -rf "$staging"' EXIT
    cp -r "$source/." "$staging/"
    jq --arg build "$build" '. + {"mimux-build": $build}' "$source/metadata.json" >"$staging/metadata.json"
    glib-compile-schemas --strict "$staging/schemas"
    chmod 755 "$staging"
    rm -rf "$target"
    mv "$staging" "$target"
    trap - EXIT
    running=$(gdbus call --session --dest org.gnome.Shell --object-path /io/github/mimux/Shell \
      --method org.freedesktop.DBus.Properties.Get io.github.mimux.Shell1 Build 2>/dev/null |
      sed -n "s/^(<'\(.*\)'>,)$/\1/p") || true
    if [[ $running == "$build" ]]; then
      echo "GNOME Shell runs this Mimux Shell already."
    elif [[ -n $running ]]; then
      echo "Installed Mimux Shell $build; GNOME Shell keeps running $running until you log out and back in."
    elif gnome-extensions info "$uuid" 2>/dev/null | grep -q 'Enabled: Yes'; then
      echo "Installed Mimux Shell $build; log out and back in to load it."
    else
      echo "Installed Mimux Shell $build into $target; it is not enabled (see docs/gui.md#quake-window)."
    fi

# Run Mimux Shell's checks in private headless GNOME Shells, on X11 and on Wayland, against a stand-in quake and mimux-gui's recovery window, writing each mode's results and screenshots into `output`.
[linux]
[script('bash')]
shell-check output='.artifacts/shell-check':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    status=0
    for mode in x11 wayland; do
      echo "$mode:"
      MIMUX_GUI="$gui" gnome-shell/harness/run.sh "$mode" "$output/$mode" || status=1
    done
    exit "$status"
