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

# Run mimux-gui's tests that need GTK, which `just test` skips as ignored, each in its own process in one private headless GNOME Shell, failing when one fails or outlasts a minute; arguments filter them by name as a test binary's do.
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
    gnome-shell/harness/session.sh --monitor 1360x860 --runtime-max 600 \
      -- env GIO_USE_VFS=local bash -c "$session" bash "$state/tests"

# Draw the Agents sidebar with invented agents in a private headless GNOME Shell at scale 2, into `.artifacts/agents-sidebar/`, failing if a scene panics or the arrival scene finds a row or zone spilling out of its box; the `glass-` scenes draw its column over a terminal running an invented shader, and arguments such as `--blur-radius 24 --tint 'rgba(10, 8, 20, 0.3)'` tune their glass (`mimux-gui dev-agents --help` lists them).
[linux]
[script('bash')]
agents-preview *args:
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m .artifacts/agents-sidebar)
    mkdir -p "$output"
    scenes='status=0
    for scene in triage calm compact review stale resume busy empty reopen arrival restart restart-limit glass-triage glass-calm glass-compact glass-resume glass-plain; do
      "$1" dev-agents --scene "$scene" --output "$2/$scene.png" "${@:3}" || status=1
      echo "$2/$scene.png"
    done
    exit "$status"'
    gnome-shell/harness/session.sh --monitor 3200x2000 --scale 2 --runtime-max 600 \
      -- bash -c "$scenes" bash "$gui" "$output" "$@"

# Open the tab menu on invented tabs in a private headless GNOME Shell at scale 2 and write the window with its menu into `output`, one picture per scene: a live tab, a stopped tab, a tab with agents, Kill asking to confirm on the live and the agents tab, a tab on an offline host, the quake's, and a quake too short for its menu; then the quake's session list, and the list asking to confirm a kill.
[linux]
[script('bash')]
tab-menu output='.artifacts/tab-menu':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    scenes='status=0
    for scene in live stopped agent kill agent-kill offline quake quake-short quake-list quake-list-kill; do
      "$1" dev-tab-menu --scene "$scene" --output "$2/$scene.png" || status=1
      echo "$2/$scene.png"
    done
    exit "$status"'
    gnome-shell/harness/session.sh --monitor 3200x2000 --scale 2 --runtime-max 300 \
      -- bash -c "$scenes" bash "$gui" "$output"

# Open the task picker on invented pwf tasks over invented tabs and terminal text in a private headless GNOME Shell at scale 2 and write the window into `output`, one picture per scene: the tasks beside the highlighted task's preview, two tasks marked with snippets, an agent, an effort, a model, and a prompt chosen and a mark refused, a fetch that failed, a window too narrow for the preview, a window shorter than the picker, and the New task row: after Page Down past matching tasks, alone for shorthand no task matches, blocked on a tab outside every project, joining marked tasks, after Alt+Enter added it, and after an add pwf never answered.
[linux]
[script('bash')]
task-picker output='.artifacts/task-picker':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    scenes='status=0
    for scene in default options failed narrow small new-title new-shorthand new-outside new-marked new-added new-failed; do
      "$1" dev-task-picker --scene "$scene" --output "$2/$scene.png" || status=1
      echo "$2/$scene.png"
    done
    exit "$status"'
    gnome-shell/harness/session.sh --monitor 3200x2000 --scale 2 --runtime-max 300 \
      -- bash -c "$scenes" bash "$gui" "$output"

# Draw the Ask window's header bar over invented conversation text, and saying a conversation is starting over an empty terminal, in a private headless GNOME Shell at scale 2 into `output`.
[linux]
[script('bash')]
ask-chrome output='.artifacts/ask-chrome':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    gnome-shell/harness/session.sh --monitor 3200x2000 --scale 2 --runtime-max 120 \
      -- "$gui" dev-ask --output "$output/ask-chrome.png"
    gnome-shell/harness/session.sh --monitor 3200x2000 --scale 2 --runtime-max 120 \
      -- "$gui" dev-ask --starting --output "$output/ask-chrome-starting.png"
    echo "$output/ask-chrome.png"
    echo "$output/ask-chrome-starting.png"

# Open each of the window's panels over invented agents and tabs in a private headless GNOME Shell at scale 2 and write the window into `output`, one picture per panel: none, so its header and tab row show over the terminal, the usage details, a question's options, the profile selector, a tab's menu with agents, the Appearance panel's Animation choices, the session palette, and the task picker, each over a terminal running an animated shader that blurs beneath the panel, and the window without a panel, the palette, and the picker again over a terminal without one, as `-plain` pictures; then the tab menu's scenes from `tab-menu`, over invented terminal text, into `output/tab-menu`.
[linux]
[script('bash')]
panels output='.artifacts/panels':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    scenes='status=0
    for picture in chrome usage answers profile tab-menu appearance palette task-picker chrome-plain palette-plain task-picker-plain; do
      panel=${picture%-plain}
      plain=()
      [[ $picture == "$panel" ]] || plain=(--plain)
      "$1" dev-agents --scene "panel-$panel" "${plain[@]}" --output "$2/$picture.png" || status=1
      echo "$2/$picture.png"
    done
    exit "$status"'
    gnome-shell/harness/session.sh --monitor 3200x2000 --scale 2 --runtime-max 600 \
      -- bash -c "$scenes" bash "$gui" "$output"
    just gui tab-menu "$output/tab-menu"

# Draw invented terminal text in a private headless GNOME Shell at 100%, 125%, 150%, and 200%, in a window with GTK's title bar and shadow at 125% and 150%, and at 125% switched to 150% with the window open, and fail unless each screenshot shows the terminal's frame pixel for pixel, writing each run's screen, frame, and differences into a directory of `output` named after it.
[linux]
[script('bash')]
scale-check output='.artifacts/scale-check':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    status=0
    check() {
      local scale=$1 name=$2
      shift 2
      echo "$name:"
      gnome-shell/harness/session.sh --monitor 1920x1080 --scale "$scale" --runtime-max 120 \
        -- "$gui" dev-scale-check --output "$output/$name" "$@" || status=1
    }
    for scale in 1 1.25 1.5 2; do
      check "$scale" "$scale"
    done
    for scale in 1.25 1.5; do
      check "$scale" "$scale-decorated" --decorated
    done
    check 1.25 1.25-to-1.5 --rescale 1.5
    exit "$status"

# Drag invented project tabs with input emulated through libei in a private headless GNOME Shell, then close a tab that is not shown with the close button it shows while hovered, move the pointer off the row, and click another tab that is not shown, writing the window mid-drag in tab mode, after the tab's drop, mid-drag in rail mode, after the run's drop, after Esc cancelled a drag, with the hovered tab's close button, with the closed tab's neighbors held, and with them widened into `output`, failing if a drop leaves another order than the drag asked for, a drag selects a tab, the hovered tab shows no close button or its click selects it, the next tab does not slide under the pointer, the tabs do not fill the row once the pointer leaves, or a click on a tab that is not shown does not select it.
[linux]
[script('bash')]
tab-drag output='.artifacts/tab-drag':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    gnome-shell/harness/session.sh --monitor 1360x860 --runtime-max 120 \
      -- "$gui" dev-tab-drag --output "$output"

# Drag the Agents column's edge with input emulated through libei in a private headless GNOME Shell, writing each drawn frame's pointer and edge positions, the final picture, and a video of the drag into `.artifacts/agents-sidebar-resize/`, failing if the edge strays from the pointer or the grid reflows other than once; arguments reach `mimux-gui dev-agents`.
[linux]
[script('bash')]
agents-drag *args:
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m .artifacts/agents-sidebar-resize)
    mkdir -p "$output"
    # The scene's window, 1360x860, fits beside the top bar.
    gnome-shell/harness/session.sh --monitor 1600x1000 --runtime-max 120 --media \
      -- "$gui" dev-record --output "$output/drag.webm" \
      -- "$gui" dev-agents --scene glass-triage --output "$output/drag-end.png" --drag-log "$output/drag.tsv" "$@"
    echo "$output/drag.tsv"
    echo "$output/drag-end.png"
    echo "$output/drag.webm"

# Run an animated custom shader capped by `custom-shader-fps` in a private headless GNOME Shell at 60 Hz and at 144 Hz, failing when its presented frames miss the rate and spacing the cap allows on that refresh; each run's report goes into `.artifacts/shader-pacing/`.
[linux]
[script('bash')]
shader-pacing seconds='5':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m .artifacts/shader-pacing)
    mkdir -p "$output"
    work=$(mktemp -d -t mimux-gui-shader-pacing.XXXXXX)
    trap 'rm -rf "$work"' EXIT
    cat >"$work/animated.glsl" <<'GLSL'
    void mainImage(out vec4 fragColor, in vec2 fragCoord) {
        vec2 uv = fragCoord / iResolution.xy;
        vec4 terminal = texture(iChannel0, uv);
        float scanline = 0.92 + 0.08 * sin(fragCoord.y * 3.14159 + iTime * 4.0);
        fragColor = vec4(terminal.rgb * scanline, terminal.a);
    }
    GLSL
    status=0
    # Each run is a monitor and the cap that draws on every second or third of its refreshes.
    for run in 1920x1080@60:30 1920x1080@144:48; do
      monitor=${run%%:*}
      cap=${run##*:}
      name="${monitor//@/-}hz-cap$cap"
      printf '%s\n' "custom-shader = $work/animated.glsl" "custom-shader-animation = always" \
        "custom-shader-fps = $cap" >"$work/$name.conf"
      if gnome-shell/harness/session.sh --monitor "$monitor" --runtime-max 120 --logs "$output/$name-logs" \
        -- "$gui" dev-terminal --config "$work/$name.conf" --columns 120 --rows 36 \
        --pacing-check-seconds "{{ seconds }}" -- cat >"$output/$name.log" 2>&1; then
        echo "ok   $name: $(grep ' fps ' "$output/$name.log" || true)"
      else
        status=1
        echo "FAIL $name: $(grep ' fps \|pacing check' "$output/$name.log" || tail -3 "$output/$name.log")"
      fi
    done
    exit "$status"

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
      echo "Installed Mimux Shell $build into $target; it is not enabled (see docs/gui/quake.md#mimux-shell)."
    fi

# Run Mimux Shell's checks in a private headless GNOME Shell against a stand-in quake, mimux-gui's recovery window, and its terminal's copies and scrolling, writing the results and screenshots into `output`, then its checks while every monitor is off into `output/monitor-off`.
[linux]
[script('bash')]
shell-check output='.artifacts/shell-check':
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    MIMUX_GUI="$gui" gnome-shell/harness/run.sh "{{ output }}"
    gnome-shell/harness/monitor-off.sh "{{ output }}/monitor-off"
