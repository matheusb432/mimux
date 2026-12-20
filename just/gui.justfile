set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set positional-arguments

# Scene recipes draw at scale 2 unless `MIMUX_SCENE_SCALE=1` asks for scale 1, whose pictures hold a quarter of the pixels; the monitor keeps 1600x1000 logical pixels at either scale.
scene_scale := env('MIMUX_SCENE_SCALE', '2')
scene_monitor := if scene_scale == '2' { '3200x2000' } else if scene_scale == '1' { '1600x1000' } else { error('MIMUX_SCENE_SCALE takes 1 or 2, not ' + scene_scale) }

_default:
    @just --list gui

# Build the native terminal application.
build *args:
    cargo build -p mimux-gui {{ args }}

# Run mimux-gui's tests that need GTK, which `just test` skips as ignored, each in its own process in one private headless GNOME Shell, failing when one fails or outlasts a minute; arguments filter them by name as a test binary's do. Test processes inherit `MIMUX_GUI_SOFTWARE_RENDERING`.
[linux]
[script('bash')]
gtk-tests *args:
    set -Eeuo pipefail
    mapfile -t binaries < <(cargo test --quiet --locked -p mimux-gui --no-run --message-format=json-render-diagnostics |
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
    # The test binaries bypass mimux-gui's main. Apply the renderer to them inside the private session.
    test_environment=()
    case ${MIMUX_GUI_SOFTWARE_RENDERING-} in
      1)
        test_environment+=(MIMUX_GUI_SOFTWARE_RENDERING=1 LIBGL_ALWAYS_SOFTWARE=1 __GLX_VENDOR_LIBRARY_NAME=mesa
          __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json
          MIMUX_GUI_FRAME_HANDOFF=readback GSK_RENDERER=cairo)
        if pkg-config --atleast-version=4.16 gtk4; then
          test_environment+=(GDK_DISABLE=gles-api,vulkan)
        else
          test_environment+=(GDK_DEBUG=gl-disable-gles,vulkan-disable)
        fi ;;
      0) test_environment+=(MIMUX_GUI_SOFTWARE_RENDERING=0) ;;
      '') ;;
      *) echo 'MIMUX_GUI_SOFTWARE_RENDERING takes 1 or 0' >&2; exit 2 ;;
    esac
    gnome-shell/harness/session.sh --monitor 1360x860 --runtime-max 600 \
      -- env GIO_USE_VFS=local "${test_environment[@]}" \
      bash -c "$session" bash "$state/tests"

# Build mimux-gui, and the other packages `-p` arguments name, showing Cargo's diagnostics, and print the path of mimux-gui's executable; arguments reach `cargo build`.
[script('bash')]
_built-gui *args:
    set -Eeuo pipefail
    gui=$(cargo build --quiet -p mimux-gui --message-format=json-render-diagnostics "$@" |
      jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)
    [[ -n $gui ]] || { echo "could not find the built mimux-gui" >&2; exit 1; }
    realpath "$gui"

# Tile the pictures a scene recipe wrote into `output` since `started`, in seconds since the epoch, in the order it wrote them, into contact sheets of at most six, `output/contact-sheet-N.png`, replacing the sheets an earlier run left there, and print their paths.
[script('bash')]
_contact-sheets output started:
    set -Eeuo pipefail
    rm -f "$1"/contact-sheet-*.png
    since=$(mktemp -t mimux-gui-contact-sheets.XXXXXX)
    trap 'rm -f "$since"' EXIT
    touch -d "@$2" "$since"
    pictures=()
    for picture in "$1"/*.png; do
      if [[ $picture -nt $since ]]; then pictures+=("$picture"); fi
    done
    (( ${#pictures[@]} )) || exit 0
    mapfile -t pictures < <(ls -1 --sort=time --reverse -- "${pictures[@]}")
    # Pages share the pictures evenly, so seven make two sheets of four and three rather than six and one.
    pages=$(( (${#pictures[@]} + 5) / 6 ))
    per_page=$(( (${#pictures[@]} + pages - 1) / pages ))
    for ((page = 0; page < pages; page++)); do
      just contact-sheet "$1/contact-sheet-$((page + 1)).png" "${pictures[@]:page * per_page:per_page}"
    done

# Draw the Agents sidebar with invented agents in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, into `.artifacts/agents-sidebar/` with contact sheets of the pictures, failing if a scene panics or the arrival scene finds a row or zone spilling out of its box; the `glass-` scenes draw its column over a terminal running an invented shader, and arguments such as `--blur-radius 24 --tint 'rgba(10, 8, 20, 0.3)'` tune their glass (`mimux-gui dev-agents --help` lists them). The `session-window` scene draws the column in the session window's own frame below its top bar. The `inbox-` scenes draw the quake's needs-you strip and sheet at 640 and 1000 pixels wide.
[linux]
[script('bash')]
agents-preview *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m .artifacts/agents-sidebar)
    mkdir -p "$output"
    scenes='status=0
    for scene in triage calm compact review closed-search stale resume busy empty reopen arrival restart restart-limit glass-triage glass-calm glass-compact glass-resume glass-plain glass-long session-window; do
      "$1" dev-agents --scene "$scene" --output "$2/$scene.png" "${@:3}" || status=1
      echo "$2/$scene.png"
    done
    for width in 640 1000; do
      for scene in inbox-strip inbox-strip-failed inbox-permission inbox-question inbox-typed inbox-failed; do
        "$1" dev-agents --scene "$scene" --width "$width" --output "$2/$scene-$width.png" "${@:3}" || status=1
        echo "$2/$scene-$width.png"
      done
    done
    exit "$status"'
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 600 \
      -- bash -c "$scenes" bash "$gui" "$output" "$@" || status=$?
    just gui _contact-sheets "$output" "$started"
    exit "$status"

# Draw the Branches panel over sixteen invented projects in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, into `output` with a contact sheet of the pictures: the panel alone at the side panel slot's opening width, the panel with Push all asking to confirm, and the session window's own frame with the Agents column and the Branches panel open beside its stage. Arguments after `output`, such as `--glass-light bold`, reach each scene.
[linux]
[script('bash')]
branches-preview output='.artifacts/branches-sidebar' *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    scenes='status=0
    for scene in branches-panel branches-panel-confirm branches-window; do
      "$1" dev-agents --scene "$scene" --output "$2/$scene.png" "${@:3}" || status=1
      echo "$2/$scene.png"
    done
    exit "$status"'
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 300 \
      -- bash -c "$scenes" bash "$gui" "$output" "${@:2}" || status=$?
    just gui _contact-sheets "$output" "$started"
    exit "$status"

# Open the tab menu on invented tabs in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, and write the window with its menu into `output`, one picture per scene, with contact sheets of them: a live tab, a stopped tab, a tab with agents, Kill asking to confirm on the live and the agents tab, a tab on an offline host, that tab's card saying its host is asleep or off and since when, and saying its host went to sleep when and why, the tab row with an away host's chip in place of its tabs, the palette that chip opens, one of those tabs with its card, the row once the host answers again, the quake's list with the away host's one row, the card of a tab whose stream dropped as its host went to sleep offering Wake, the same card on a tab shown after it stayed hidden while its host sleeps, the quake's Hosts page offering Wake, the palette's row offering a new session on the away host offering Wake, the card naming another host that can wake it, the quake's, and a quake too short for its menu; then the quake's session list, and the list asking to confirm a kill. Arguments after `output`, such as `--glass-light bold`, reach each scene.
[linux]
[script('bash')]
tab-menu output='.artifacts/tab-menu' *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    scenes='status=0
    for scene in live stopped agent kill agent-kill offline host-unavailable host-went-to-sleep host-away host-away-tabs host-away-card host-woken host-away-quake-list host-away-lost-card host-away-paused-card host-away-quake-hosts host-away-session-rows host-away-waker quake quake-short quake-list quake-list-kill; do
      "$1" dev-tab-menu --scene "$scene" --output "$2/$scene.png" "${@:3}" || status=1
      echo "$2/$scene.png"
    done
    exit "$status"'
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 300 \
      -- bash -c "$scenes" bash "$gui" "$output" "${@:2}" || status=$?
    just gui _contact-sheets "$output" "$started"
    exit "$status"

# Open the task picker on invented pwf tasks over invented tabs and terminal text in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, and write the window into `output`, one picture per scene, with contact sheets of them: the tasks beside the highlighted task's preview, two tasks marked with snippets, an agent, an effort, a model, and a prompt chosen and a mark refused, a fetch that failed, a window too narrow for the preview, a window shorter than the picker, and the New task row: after Page Down past matching tasks, alone for shorthand no task matches, blocked on a tab outside every project, joining marked tasks, after Alt+Enter added it, and after an add pwf never answered. Arguments after `output`, such as `--glass-light bold`, reach each scene.
[linux]
[script('bash')]
task-picker output='.artifacts/task-picker' *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    scenes='status=0
    for scene in default options marked marked-group failed narrow small new-title new-shorthand new-outside new-marked new-added new-failed; do
      "$1" dev-task-picker --scene "$scene" --output "$2/$scene.png" "${@:3}" || status=1
      echo "$2/$scene.png"
    done
    exit "$status"'
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 300 \
      -- bash -c "$scenes" bash "$gui" "$output" "${@:2}" || status=$?
    just gui _contact-sheets "$output" "$started"
    exit "$status"

# Draw the Ask window's header bar over invented conversation text, and saying a conversation is starting over an empty terminal, in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, into `output` with a contact sheet of both. Arguments after `output`, such as `--glass-light bold`, reach each scene.
[linux]
[script('bash')]
ask-chrome output='.artifacts/ask-chrome' *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 120 \
      -- "$gui" dev-ask --output "$output/ask-chrome.png" "${@:2}" || status=$?
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 120 \
      -- "$gui" dev-ask --starting --output "$output/ask-chrome-starting.png" "${@:2}" || status=$?
    echo "$output/ask-chrome.png"
    echo "$output/ask-chrome-starting.png"
    just gui _contact-sheets "$output" "$started"
    exit "$status"

# Run the git window's scene in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, against an isolated mimux-server holding two invented projects, after `gtl diff` asked for the window, and write a picture of each step into `output`/scene, with contact sheets of them: the dashboard, a project's diff, whose copied rows it keeps in `output`/scene/copy.txt after checking a long line copies whole, a character selection across a long line, whose copies it keeps in `output`/scene/selected-characters.txt after checking each holds exactly the selected characters, the side-by-side layout, one commit's diff, the find bar's matches, the rename dialog and the renamed tab, the push confirmation, the dashboard again, the commit finder, and the project editor; failing when a step does not come.
[linux]
[script('bash')]
git-window output='.artifacts/git-window':
    set -Eeuo pipefail
    gui=$(just gui _built-gui -p mimux-server -p gtl-cli)
    output=$(realpath -m "{{ output }}")
    rm -rf "$output"
    mkdir -p "$output"
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 300 \
      -- "$PWD/gnome-shell/harness/git-window.sh" "$(dirname "$gui")" "$output" || status=$?
    ls "$output"/scene/*.png
    just gui _contact-sheets "$output/scene" "$started"
    exit "$status"

# Open each of the window's panels over invented agents and tabs in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, and write the window into `output`, one picture per panel, with contact sheets of them: none, so its header and tab row show over the terminal, the usage details, a question's options, the profile selector, a tab's menu with agents, the Appearance panel's Animation choices, its shader strip over invented shaders with their pictures, the session palette and its Profiles page, and the task picker, each over a terminal running an animated shader that blurs beneath the panel, then the terminal framed while the shown tab shows its scratch, and the window without a panel, the palette, the picker, and the scratch frame again over a terminal without one, as `-plain` pictures; then the tab menu's scenes from `tab-menu`, over invented terminal text, into `output/tab-menu`. Arguments after `output`, such as `--glass-light bold`, reach each scene.
[linux]
[script('bash')]
panels output='.artifacts/panels' *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    scenes='status=0
    for picture in chrome usage answers profile tab-menu appearance shaders palette palette-profiles task-picker scratch chrome-plain palette-plain task-picker-plain scratch-plain; do
      panel=${picture%-plain}
      plain=()
      [[ $picture == "$panel" ]] || plain=(--plain)
      "$1" dev-agents --scene "panel-$panel" "${plain[@]}" --output "$2/$picture.png" "${@:3}" || status=1
      echo "$2/$picture.png"
    done
    exit "$status"'
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 600 \
      -- bash -c "$scenes" bash "$gui" "$output" "${@:2}" || status=$?
    just gui _contact-sheets "$output" "$started"
    [[ $status == 0 ]] || exit "$status"
    just gui tab-menu "$output/tab-menu" "${@:2}"

# Open the catalog editor, the card that edits profiles and projects, over invented ones in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`, and write the window into `output`, one picture per state over a terminal running an animated shader that blurs beneath the card, then each again over a terminal without one as a `-plain` picture, with contact sheets of them: a project's look, the look after a choice saved and after one failed, its details, details that do not parse, the delete and folder confirmations, a profile's look while it searches, its details, a new project, a new profile, a project that was not read, and a look, details, and a delete confirmation in a window as short as a low quake. `MIMUX_CATALOG_EDITOR_STATES` picks the states. Arguments after `output`, such as `--glass-light bold`, reach each scene.
[linux]
[script('bash')]
catalog-editor output='.artifacts/catalog-editor' *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    states=${MIMUX_CATALOG_EDITOR_STATES:-project-look project-undo look-failure project-details field-errors delete-project folder-warning profile-look profile-details new-project new-profile load-failure short-look short-details short-delete}
    scenes='status=0
    for shader in shader plain; do
      for state in $3; do
        picture=$state
        plain=()
        [[ $shader == shader ]] || { picture=$state-plain; plain=(--plain); }
        "$1" dev-agents --scene panel-catalog-editor --catalog-editor "$state" "${plain[@]}" --output "$2/$picture.png" "${@:4}" || status=1
        echo "$2/$picture.png"
      done
    done
    exit "$status"'
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 900 \
      -- bash -c "$scenes" bash "$gui" "$output" "$states" "${@:2}" || status=$?
    just gui _contact-sheets "$output" "$started"
    exit "$status"

# Draw invented terminal text in a private headless GNOME Shell at 100%, 125%, 150%, and 200%, in a window with GTK's title bar and shadow at 125% and 150%, and at 125% switched to 150% with the window open, and fail unless each screenshot shows the terminal's frame pixel for pixel, writing each run's screen, frame, and differences into a directory of `output` named after it. The window inherits `MIMUX_GUI_FRAME_HANDOFF` and `MIMUX_GUI_SOFTWARE_RENDERING`.
[linux]
[script('bash')]
scale-check output='.artifacts/scale-check':
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    status=0
    check() {
      local scale=$1 name=$2
      shift 2
      echo "$name:"
      gnome-shell/harness/session.sh --monitor 1920x1080 --scale "$scale" --runtime-max 120 \
        -- env ${MIMUX_GUI_FRAME_HANDOFF:+"MIMUX_GUI_FRAME_HANDOFF=$MIMUX_GUI_FRAME_HANDOFF"} \
        ${MIMUX_GUI_SOFTWARE_RENDERING:+"MIMUX_GUI_SOFTWARE_RENDERING=$MIMUX_GUI_SOFTWARE_RENDERING"} \
        "$gui" dev-scale-check --output "$output/$name" "$@" || status=1
    }
    for scale in 1 1.25 1.5 2; do
      check "$scale" "$scale"
    done
    for scale in 1.25 1.5; do
      check "$scale" "$scale-decorated" --decorated
    done
    check 1.25 1.25-to-1.5 --rescale 1.5
    exit "$status"

# Drag invented project tabs with input emulated through libei in a private headless GNOME Shell, then close a tab that is not shown with the close button it shows while hovered, move the pointer off the row, and click another tab that is not shown, writing the window mid-drag in tab mode, after the tab's drop, mid-drag in rail mode, after the run's drop, after Esc cancelled a drag, with the hovered tab's close button, with the closed tab's neighbors held, and with them widened into `output`, with contact sheets of them, failing if a drop leaves another order than the drag asked for, a drag selects a tab, the hovered tab shows no close button or its click selects it, the next tab does not slide under the pointer, the tabs do not fill the row once the pointer leaves, or a click on a tab that is not shown does not select it.
[linux]
[script('bash')]
tab-drag output='.artifacts/tab-drag':
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    started=$(date +%s.%N)
    status=0
    gnome-shell/harness/session.sh --monitor 1360x860 --runtime-max 120 \
      -- "$gui" dev-tab-drag --output "$output" || status=$?
    just gui _contact-sheets "$output" "$started"
    exit "$status"

# Record the shown tab's glow in a private headless GNOME Shell at scale 2, or 1 with `MIMUX_SCENE_SCALE=1`: the session window, over a terminal running an animated shader, shows in turn invented project tabs and a tab outside every project, goes into the background behind another window and comes back, then a quake window shows a project tab and the tab outside every project; `dev-record` writes the video to `output/tab-glow.webm` and the scene its pictures of the rested glows beside it, with contact sheets of them. Arguments reach `mimux-gui dev-agents`, such as `--tab-glow bold` for a named look. A GPU-heavy check: docs/agents/verification.md#gpu-heavy-checks says when and how to run it.
[linux]
[script('bash')]
tab-glow output='.artifacts/tab-glow' *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m "{{ output }}")
    shift
    mkdir -p "$output"
    started=$(date +%s.%N)
    gnome-shell/harness/session.sh --monitor {{ scene_monitor }} --scale {{ scene_scale }} --runtime-max 180 --media \
      -- "$gui" dev-record --output "$output/tab-glow.webm" \
      -- "$gui" dev-agents --scene panel-tab-glow --output "$output/tab-glow.png" "$@"
    ls "$output"/tab-glow*
    just gui _contact-sheets "$output" "$started"

# Drag the Agents column's edge with input emulated through libei in a private headless GNOME Shell, writing each drawn frame's pointer and edge positions, the final picture, and a video of the drag into `.artifacts/agents-sidebar-resize/`, failing if the edge strays from the pointer or the grid reflows other than once; arguments reach `mimux-gui dev-agents`. A GPU-heavy check: docs/agents/verification.md#gpu-heavy-checks says when and how to run it.
[linux]
[script('bash')]
agents-drag *args:
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
    output=$(realpath -m .artifacts/agents-sidebar-resize)
    mkdir -p "$output"
    # The scene's window, 1360x860, fits beside the top bar.
    gnome-shell/harness/session.sh --monitor 1600x1000 --runtime-max 120 --media \
      -- "$gui" dev-record --output "$output/drag.webm" \
      -- "$gui" dev-agents --scene glass-triage --output "$output/drag-end.png" --drag-log "$output/drag.tsv" "$@"
    echo "$output/drag.tsv"
    echo "$output/drag-end.png"
    echo "$output/drag.webm"

# Run an animated custom shader paced by `custom-shader-fps` in a private headless GNOME Shell at 60 Hz and at 144 Hz, alone and beside a spinner that keeps the window painting every refresh, failing when its presented terminal frames miss the rate and spacing its target gives on that refresh; each run's report goes into `.artifacts/shader-pacing/`. A GPU-heavy check: docs/agents/verification.md#gpu-heavy-checks says when and how to run it.
[linux]
[script('bash')]
shader-pacing seconds='5':
    set -Eeuo pipefail
    gui=$(just gui _built-gui)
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
    # Each run is a monitor, the target, which draws on every refresh or every second or third of
    # them, and whether a spinner turns beside the terminal.
    runs=(1920x1080@60:30 1920x1080@60:60 1920x1080@144:48 1920x1080@144:60
      1920x1080@60:60:spinner 1920x1080@144:48:spinner 1920x1080@144:60:spinner)
    for run in "${runs[@]}"; do
      IFS=: read -r monitor cap spinner <<<"$run"
      name="${monitor//@/-}hz-cap$cap${spinner:+-$spinner}"
      spinner_flag=()
      [[ -n $spinner ]] && spinner_flag=(--pacing-spinner)
      printf '%s\n' "custom-shader = $work/animated.glsl" "custom-shader-animation = always" \
        "custom-shader-fps = $cap" >"$work/$name.conf"
      if gnome-shell/harness/session.sh --monitor "$monitor" --runtime-max 120 --logs "$output/$name-logs" \
        -- "$gui" dev-terminal --config "$work/$name.conf" --columns 120 --rows 36 \
        --pacing-check-seconds "{{ seconds }}" "${spinner_flag[@]}" -- cat >"$output/$name.log" 2>&1; then
        echo "ok   $name: $(grep ' fps ' "$output/$name.log" || true)"
      else
        status=1
        echo "FAIL $name: $(grep ' fps \|pacing check' "$output/$name.log" || tail -3 "$output/$name.log")"
      fi
    done
    exit "$status"

# Measure how long the GTK main thread spends on the terminal in each frame, how long its render thread draws each frame, and whether the window's frame clock misses refreshes while a dot circles over the terminal's corner, under each load of `mimux-gui dev-frame-budget`, with a release build, in a private headless GNOME Shell, on each monitor `WxH@R:scale` given after `output` and `seconds`, by default 2560x1440 at 60 Hz and 144 Hz at scales 1 and 2; each run's frame log, draw log, and report go into `output/<monitor>/<load>`, the host's busiest processes before and after into `output/host.txt`, and a table of the runs into `output/summary.tsv`. `MIMUX_FRAME_BUDGET_LOADS` names the loads to run, space-separated, all six by default, and `MIMUX_FRAME_BUDGET_ARGUMENTS` adds space-separated arguments to every `dev-frame-budget` run, such as `--type-interval-ms 150` or `--custom-shader /absolute/path.glsl`, and `MIMUX_FRAME_BUDGET_ENVIRONMENT` sets space-separated `NAME=VALUE` variables for the window, such as `GSK_RENDERER=vulkan`. The window inherits `MIMUX_GUI_SOFTWARE_RENDERING` unless overridden in `MIMUX_FRAME_BUDGET_ENVIRONMENT`. A GPU-heavy check: docs/agents/verification.md#gpu-heavy-checks says when and how to run it.
[linux]
[script('bash')]
frame-budget output='.artifacts/frame-budget' seconds='10' *monitors:
    set -Eeuo pipefail
    gui=$(just gui _built-gui --release)
    output=$(realpath -m "{{ output }}")
    mkdir -p "$output"
    monitors=("${@:3}")
    ((${#monitors[@]})) || monitors=(2560x1440@60:1 2560x1440@144:1 2560x1440@60:2 2560x1440@144:2)
    read -ra loads <<<"${MIMUX_FRAME_BUDGET_LOADS:-idle flood shader glass glyphs combined}"
    read -ra arguments <<<"${MIMUX_FRAME_BUDGET_ARGUMENTS-}"
    read -ra window_environment <<<"${MIMUX_FRAME_BUDGET_ENVIRONMENT-}"
    for assignment in "${window_environment[@]}"; do
      [[ $assignment =~ ^[A-Za-z_][A-Za-z0-9_]*= ]] || { echo "MIMUX_FRAME_BUDGET_ENVIRONMENT expects NAME=VALUE, got $assignment" >&2; exit 2; }
    done
    host() {
      echo "$1: $(date -Is) on $(hostname), load average $(cut -d' ' -f1-3 /proc/loadavg)"
      ps -eo pcpu,comm --sort=-pcpu | head -n 8
    }
    host before >"$output/host.txt"
    runs='status=0
    gui=$1 seconds=$2 count=$3
    shift 3
    arguments=("${@:1:count}")
    shift "$count"
    for load in "$@"; do
      "$gui" dev-frame-budget --load "$load" --seconds "$seconds" --output "$output/$load" "${arguments[@]}" || status=1
    done
    exit "$status"'
    status=0
    names=()
    for monitor in "${monitors[@]}"; do
      mode=${monitor%:*}
      scale=${monitor##*:}
      name="${mode//@/-}hz-scale$scale"
      names+=("$name")
      echo "$name:"
      gnome-shell/harness/session.sh --monitor "$mode" --scale "$scale" --runtime-max 900 \
        --logs "$output/$name/session" \
        -- env output="$output/$name" ${MIMUX_GUI_SOFTWARE_RENDERING:+"MIMUX_GUI_SOFTWARE_RENDERING=$MIMUX_GUI_SOFTWARE_RENDERING"} \
        "${window_environment[@]}" bash -c "$runs" bash "$gui" "{{ seconds }}" "${#arguments[@]}" "${arguments[@]}" "${loads[@]}" || status=1
    done
    host after >>"$output/host.txt"
    {
      printf '%s\t' monitor load gpu pixels scale cells refresh_ms frames frames_per_s main_p50_ms main_p95_ms \
        main_p99_ms main_max_ms main_p99_share main_take_p99_ms main_blocked_p99_ms draws draws_per_s draw_p50_ms \
        draw_p99_ms draw_max_ms cells_mean_ms gl_mean_ms gpu_wait_mean_ms handoff_mean_ms gpu_p50_ms gpu_p99_ms \
        cycle_p99_ms cycles_over_refresh over_by_terminal missed missed_by_terminal missed_by_frame_work \
        missed_elsewhere trailed trailed_beyond_one trail_max window_fps terminal_fps main_busy_percent \
        gpu_busy_render_thread_percent gpu_busy_gtk_percent gpu_busy_compositor_percent gpu_clock_mean_mhz \
        key_to_photon_p50_ms key_to_photon_p99_ms key_match_exact
      echo load_average
      for name in "${names[@]}"; do
        for load in "${loads[@]}"; do
          report="$output/$name/$load/report.json"
          [[ -f $report ]] || continue
          jq -r --arg monitor "$name" 'def ms: . / 10 | round / 100; def tenths: . * 10 | round / 10;
            def optional(format): if . == null then "" else format end;
            .environment as $e | .report as $r | .gpu as $g | .input_latency as $k |
            ($k != null and $k.matched > 0) as $typed |
            [$monitor, $e.load, ($e.gl.renderer // ""), "\($e.width_px)x\($e.height_px)", $e.scale,
             "\($e.columns)x\($e.rows)", ($r.refresh_us | ms), $r.frames_taken,
             ($r.frames_taken_per_second | round), ($r.main.p50 | ms), ($r.main.p95 | ms), ($r.main.p99 | ms),
             ($r.main.max | ms), ($r.main_share_percent.p99 | round), ($r.main_take.p99 | ms),
             ($r.main_blocked.p99 | ms), $r.draws, ($r.draws_per_second | round), ($r.draw.p50 | ms),
             ($r.draw.p99 | ms), ($r.draw.max | ms), ($r.parts.cells.mean | ms), ($r.parts.gl.mean | ms),
             ($r.parts.gpu_wait.mean | ms), ($r.parts.handoff.mean | ms),
             (($r.gpu.total.p50 // null) | if . == null then "" else ms end),
             (($r.gpu.total.p99 // null) | if . == null then "" else ms end), ($r.cycle_work.p99 | ms),
             $r.cycles_over_refresh, $r.cycles_over_refresh_by_terminal, $r.missed_refreshes,
             $r.missed_refreshes_by_terminal, $r.missed_refreshes_by_frame_work, $r.missed_refreshes_elsewhere,
             $r.geometry_trail.snapshots, $r.geometry_trail.beyond_one, $r.geometry_trail.max, ($r.window_fps | round), ($r.terminal_fps | round), ($r.main_thread_busy_percent | round),
             ($g.busy_percent.render_thread | optional(tenths)), ($g.busy_percent.gtk | optional(tenths)),
             ($g.busy_percent.compositor | optional(tenths)), ($g.frequency.mean_mhz // null | optional(round)),
             (if $typed then $k.pressed_to_presented_ms.p50 | tenths else "" end),
             (if $typed then $k.pressed_to_presented_ms.p99 | tenths else "" end),
             (if $k == null then "" else $k.match_exact end),
             ($e.load_average | join("->"))] | @tsv' "$report"
        done
      done
    } >"$output/summary.tsv"
    column -t -s $'\t' "$output/summary.tsv"
    exit "$status"

[linux]
[script('bash')]
_stage-shell staging:
    set -Eeuo pipefail
    staging="$1"
    uuid=mimux-shell@mimux.github.io
    source="gnome-shell/$uuid"
    # The installed build names its sources, so a running GNOME Shell can tell an older one.
    build=$(cd gnome-shell && find "$uuid" -type f | LC_ALL=C sort | xargs sha256sum | sha256sum | cut -c1-16)
    cp -r "$source/." "$staging/"
    jq --arg build "$build" '. + {"mimux-build": $build}' "$source/metadata.json" >"$staging/metadata.json"

# Pack Mimux Shell into the desktop release's extension bundle.
[linux]
[script('bash')]
shell-pack:
    set -Eeuo pipefail
    mkdir -p target
    staging=$(mktemp -d "$PWD/target/shell.XXXXXXXX")
    trap 'rm -rf "$staging"' EXIT
    just gui _stage-shell "$staging"
    cd "$staging"
    extra=(--extra-source=policy)
    for file in *.js; do
        if [[ $file != extension.js ]]; then extra+=("--extra-source=$file"); fi
    done
    for file in schemas/*.gschema.xml; do extra+=("--schema=$file"); done
    gnome-extensions pack "${extra[@]}" .
    mv ./*.shell-extension.zip ../mimux-shell.zip

# Install Mimux Shell, the GNOME Shell extension that docks and toggles the quake, into the user's GNOME Shell extensions with its schema compiled, and say whether the running GNOME Shell needs a re-login to load it; enabling it is left to the user. `just install` runs it where GNOME Shell is installed.
[linux]
[script('bash')]
shell-install:
    set -Eeuo pipefail
    uuid=mimux-shell@mimux.github.io
    extensions="${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions"
    target="$extensions/$uuid"
    mkdir -p "$extensions"
    staging=$(mktemp -d "$extensions/.$uuid.XXXXXX")
    trap 'rm -rf "$staging"' EXIT
    just gui _stage-shell "$staging"
    build=$(jq -r '."mimux-build"' "$staging/metadata.json")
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
    gui=$(just gui _built-gui)
    MIMUX_GUI="$gui" gnome-shell/harness/run.sh "{{ output }}"
    gnome-shell/harness/monitor-off.sh "{{ output }}/monitor-off"
