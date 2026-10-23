set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# The invented Ghostty configuration's `background` and `foreground`.
background_rgb := '30 30 46'
foreground_rgb := '240 230 200'
scope_memory_max := '2G'
scope_tasks_max := '256'
scope_runtime_max_sec := '180'

_default:
    @just --list gui

# Build the native terminal application.
build *args:
    cargo build -p mimux-gui {{ args }}

# Install the native terminal application; arguments reach `cargo install`.
[linux]
install *args:
    cargo install --path crates/mimux-gui --locked --force --target-dir target/install {{ args }}

# Launch a build against an isolated server on a private X display and session bus inside a bounded user scope, check the startup errors, Ghostty configuration logging and live reload, tab keybindings, raising with an activation token, status and stop, log rotation, launcher entries, the startup palette, the saved tabs the CLI seeds against stub tmux sessions, the text the shown tab draws, an animated custom shader, the palette opened and searched with keys over that tab, and the quake window beside it with its own entry, scratch sessions, corner chip, and session list, then tear down. Without binaries, build the debug ones.
[linux]
[script('bash')]
launch binary='' server='' cli='':
    set -Eeuo pipefail
    binary={{ quote(binary) }}
    server={{ quote(server) }}
    cli={{ quote(cli) }}
    if [[ -z $binary || -z $server || -z $cli ]]; then
      cargo run --quiet -p xtask -- database-setup
      # The `mimux` package builds the CLI beside the same server binary as `mimux-server`.
      cargo build --quiet -p mimux-gui -p mimux
      binary=${binary:-target/debug/mimux-gui}
      server=${server:-target/debug/mimux-server}
      cli=${cli:-target/debug/mimux}
    fi
    binary=$(realpath "$binary")
    server=$(realpath "$server")
    cli=$(realpath "$cli")
    artifacts=$(realpath -m .artifacts/gui)
    rm -rf "$artifacts"
    mkdir -p "$artifacts"
    unit="mimux-gui-launch-$$-$RANDOM"
    trap 'systemctl --user stop "$unit.scope" 2>/dev/null || true' EXIT
    systemd-run --user --scope --quiet --unit="$unit" \
      -p MemoryMax={{ scope_memory_max }} -p TasksMax={{ scope_tasks_max }} -p RuntimeMaxSec={{ scope_runtime_max_sec }} \
      -- env -u DISPLAY -u WAYLAND_DISPLAY -u XAUTHORITY -u DBUS_SESSION_BUS_ADDRESS \
        -u MIMUX_CONFIG -u MIMUX_PORT -u MIMUX_DATABASE_PATH -u MIMUX_TMUX_BINARY -u XDG_ACTIVATION_TOKEN -u DESKTOP_STARTUP_ID \
      just gui _session "$unit.scope" "$binary" "$server" "$cli" "$artifacts"

[script('bash')]
_session scope binary server cli artifacts:
    set -Eeuo pipefail
    scope={{ quote(scope) }}
    binary={{ quote(binary) }}
    server={{ quote(server) }}
    cli={{ quote(cli) }}
    artifacts={{ quote(artifacts) }}

    grep -q "/$scope\$" /proc/self/cgroup || { echo "not running inside $scope" >&2; exit 1; }
    for limit in MemoryMax TasksMax RuntimeMaxUSec; do
      [[ $(systemctl --user show -P "$limit" "$scope") != infinity ]] || { echo "$scope has no $limit" >&2; exit 1; }
    done
    [[ -z ${DISPLAY-} && -z ${WAYLAND_DISPLAY-} && -z ${DBUS_SESSION_BUS_ADDRESS-} ]] || { echo "live session variables leaked into $scope" >&2; exit 1; }

    state=$(mktemp -d -t mimux-gui.XXXXXX)
    trap 'kill $(jobs -p) 2>/dev/null || true; wait; cp -r "$state/config/mimux/gui" "$state/data/applications" "$state/stubs/calls.log" "$artifacts/" 2>/dev/null || true; rm -rf "$state"' EXIT
    mkdir -m 700 "$state/runtime"
    export HOME="$state/home" XDG_CONFIG_HOME="$state/config" XDG_DATA_HOME="$state/data" \
      XDG_CACHE_HOME="$state/cache" XDG_STATE_HOME="$state/state" XDG_RUNTIME_DIR="$state/runtime" \
      GSETTINGS_BACKEND=memory GTK_A11Y=none NO_AT_BRIDGE=1 GDK_DEBUG=no-portals GIO_USE_VFS=local \
      TMUX_TMPDIR="$state/tmux" LOOM_DATA_DIR="$state/loom"
    mkdir -p "$HOME" "$TMUX_TMPDIR" "$LOOM_DATA_DIR"

    fail() {
      echo "$*" >&2
      exit 1
    }
    # Waits up to `attempts` tenths of a second, ten seconds unless the caller sets it.
    wait_for() {
      local description=$1 _
      shift
      for _ in $(seq 1 "${attempts:-100}"); do
        "$@" && return 0
        sleep 0.1
      done
      fail "timed out waiting for $description"
    }

    # No service directories: the private bus activates nothing from the host.
    printf '%s\n' '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">' \
      "<busconfig><type>session</type><listen>unix:dir=$state/runtime</listen><auth>EXTERNAL</auth>" \
      '<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>' \
      >"$state/bus.conf"
    dbus-daemon --config-file="$state/bus.conf" --nofork --nopidfile --print-address=3 3>"$state/bus-address" 2>"$artifacts/dbus.log" &
    wait_for "the private session bus" test -s "$state/bus-address"
    export DBUS_SESSION_BUS_ADDRESS=$(head -n 1 "$state/bus-address")

    display_number=
    for candidate in $(seq 90 189); do
      if [[ ! -e /tmp/.X$candidate-lock && ! -e /tmp/.X11-unix/X$candidate ]]; then display_number=$candidate; break; fi
    done
    [[ -n $display_number ]] || fail "no free X display number"
    display=":$display_number"
    touch "$state/xauthority"
    xauth -q -f "$state/xauthority" add "$display" . "$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
    Xvfb "$display" -auth "$state/xauthority" -nolisten tcp -screen 0 1280x800x24 2>"$artifacts/xvfb.log" &
    xvfb=$!
    wait_for "the private display" test -S "/tmp/.X11-unix/X$display_number"

    # Xvfb has no GPU, so pin glvnd to Mesa's software renderer instead of the NVIDIA vendor.
    gui_environment=(
      DISPLAY="$display" XAUTHORITY="$state/xauthority" GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1
      __GLX_VENDOR_LIBRARY_NAME=mesa __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json
    )
    x() {
      env "${gui_environment[@]}" "$@"
    }
    # GTK's 1x1 client leader carries the title too; count only mapped toplevels.
    mimux_windows() {
      x xwininfo -root -tree | grep '"Mimux"' | grep -v ' 1x1+' || true
    }
    window_count() {
      mimux_windows | grep -c . || true
    }
    window_shown() {
      [[ $(window_count) -ge 1 ]]
    }
    window_gone() {
      [[ $(window_count) -eq 0 ]]
    }
    port_closed() {
      ! (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null
    }
    expect_failure() {
      local name=$1 expected=$2
      shift 2
      if x timeout 20 "$binary" "$@" >"$artifacts/$name.out" 2>"$artifacts/$name.err"; then
        fail "$name: mimux-gui succeeded; expected an error mentioning: $expected"
      fi
      grep -qF -- "$expected" "$artifacts/$name.err" || fail "$name: stderr lacks '$expected'; see $artifacts/$name.err"
      window_gone || fail "$name: a window opened despite the startup error"
    }

    # Startup errors: no credential before any server ran, then no server on the port.
    closed_port=
    for _ in $(seq 1 50); do
      candidate=$((20000 + RANDOM % 20000))
      if port_closed "$candidate"; then closed_port=$candidate; break; fi
    done
    [[ -n $closed_port ]] || fail "no closed loopback port"
    expect_failure credential-missing "host credential" --port "$closed_port"

    # Stubs lead the server's PATH, so no multiplexer server starts: tmux runs the seeded sessions
    # itself and records the sessions the quake starts, ssh finds the remote host unreachable, and
    # systemd-run runs the stub tmux it scopes inside this check's scope instead of the scope a
    # multiplexer server would escape this one into. Each records its calls.
    stubs="$state/stubs"
    calls="$stubs/calls.log"
    local_sessions=(alpha alpha-1 beta)
    remote_host=notebook
    mkdir "$stubs"
    printf '%s\n' "${local_sessions[@]}" >"$stubs/sessions"
    cat >"$stubs/tmux" <<'EOF'
    #!/bin/bash
    stubs=${0%/*}
    printf 'tmux %s\n' "$*" >>"$stubs/calls.log"
    running() {
      grep -qxF -- "$1" "$stubs/sessions"
    }
    case "$*" in
      -V) echo 'tmux 3.5' ;;
      'list-sessions -F #{session_name}:#{session_attached}') sed 's/$/:0/' "$stubs/sessions" ;;
      'has-session -t ='*) running "${3#=}" ;;
      'refresh-client '*) ;;
      'new-session -d -s '*) printf '%s\n' "$4" >>"$stubs/sessions" ;;
      # The server closes the tabs of numbered sessions without panes.
      '-N -u list-panes '*) awk '{ printf "%%%d\t%s\t1\tcat\t\n", NR, $0 }' "$stubs/sessions" ;;
      '-N -u -C attach-session '*) exec cat >/dev/null ;;
      '-N -T sync set-option -w -t ='*': window-size smallest ; attach-session '*)
        session=${!#}
        session=${session#=}
        running "$session" || exit 1
        printf 'Mimux launch check\nattached %s\n' "$session"
        # A bell in a tab the window does not show asks for attention.
        if [[ $session == beta ]]; then printf '\a'; fi
        exec cat >/dev/null ;;
      *) exit 64 ;;
    esac
    EOF
    cat >"$stubs/ssh" <<'EOF'
    #!/bin/bash
    printf 'ssh %s\n' "$*" >>"${0%/*}/calls.log"
    echo 'ssh: connect to host: Connection refused' >&2
    exit 255
    EOF
    cat >"$stubs/systemd-run" <<'EOF'
    #!/bin/bash
    printf 'systemd-run %s\n' "$*" >>"${0%/*}/calls.log"
    while [[ $# -gt 0 && $1 != -- ]]; do shift; done
    [[ ${2##*/} == tmux ]] || exit 1
    shift
    exec "$@"
    EOF
    chmod +x "$stubs/tmux" "$stubs/ssh" "$stubs/systemd-run"
    mkdir -p "$XDG_CONFIG_HOME/mimux"
    printf '%s\n' '[remote]' "hosts = [\"$remote_host\"]" >"$XDG_CONFIG_HOME/mimux/config.toml"

    (cd "$state" && PATH="$stubs:$PATH" exec "$server" --mux tmux --port 0 --webtransport-port 0 --webtransport-interface 127.0.0.1) \
      >"$artifacts/server.out" 2>"$artifacts/server.log" &
    server_started() {
      grep -q '^mimux-server up: http://127.0.0.1:' "$artifacts/server.out"
    }
    # Migrations sync the database repeatedly, which a busy disk slows down.
    attempts=900 wait_for "the isolated server" server_started
    port=$(sed -n 's|^mimux-server up: http://127\.0\.0\.1:\([0-9]*\).*|\1|p' "$artifacts/server.out" | head -n 1)
    while ! port_closed "$closed_port" || [[ $closed_port == "$port" ]]; do closed_port=$((closed_port + 1)); done
    expect_failure server-down "no Mimux server answers on port $closed_port" --port "$closed_port"
    expect_failure profile-missing "has no profile named \`missing-profile\`" --port "$port" --profile missing-profile
    expect_failure active-profile-missing "create a profile in Mimux first" --port "$port"

    seed() {
      "$cli" --port "$port" "$@" 2>>"$artifacts/seed.err" | tee -a "$artifacts/seed.out" \
        || fail "mimux $* failed; see $artifacts/seed.err"
    }
    profile=$(seed profile ensure-active)
    profile=${profile##* }

    id="io.github.mimux.Gui.p$port"
    entry="$XDG_DATA_HOME/applications/$id.desktop"
    log="$XDG_CONFIG_HOME/mimux/gui/$port/main.log"
    [[ ! -e $XDG_CONFIG_HOME/mimux/gui/$closed_port ]] || fail "a failed launch rotated its log"
    gui_pid=
    start_primary() {
      local name=$1
      # `env` execs the binary, so `$!` is the window's pid.
      env "${gui_environment[@]}" "$binary" --port "$port" >"$artifacts/$name.out" 2>"$artifacts/$name.err" &
      gui_pid=$!
      wait_for "the Mimux window" window_shown
    }
    stop_primary() {
      x "$binary" --port "$port" stop >"$artifacts/stop.out"
      grep -q '^Stopped' "$artifacts/stop.out" || fail "stop did not report stopping; see $artifacts/stop.out"
      wait "$gui_pid" || fail "the window exited with an error; see $log"
      x "$binary" --port "$port" status | grep -q '^No Mimux window' || fail "status still reports a window after stop"
    }

    # An invented Ghostty configuration: the window warns about its misspelled key and only
    # mentions the Ghostty setting it does not apply. A steady cursor fills its cell while its
    # terminal has the keyboard and is hollow otherwise, whenever a capture lands.
    ghostty_config="$XDG_CONFIG_HOME/ghostty/config"
    mkdir -p "${ghostty_config%/*}"
    printf '%s\n' 'font-size = 13' 'window-height = 30' 'font-sise = 30' \
      "background = $(printf '%02x' {{ background_rgb }})" "foreground = $(printf '%02x' {{ foreground_rgb }})" \
      'cursor-style-blink = false' >"$ghostty_config"
    # An invented custom shader beside it passes the terminal through and paints the surface's
    # lower right corner a gray that follows iTime, so the corner changes only while it animates.
    shader="$XDG_CONFIG_HOME/ghostty/shaders/launch-check.glsl"
    mkdir -p "${shader%/*}"
    printf '%s\n' 'void mainImage(out vec4 fragColor, in vec2 fragCoord) {' \
      '    fragColor = texture(iChannel0, fragCoord / iResolution.xy);' \
      '    if (fragCoord.x > iResolution.x - 16.0 && fragCoord.y < 16.0) fragColor = vec4(vec3(fract(iTime)), 1.0);' \
      '}' >"$shader"
    printf '%s\n' 'custom-shader = shaders/launch-check.glsl' 'custom-shader-animation = always' >>"$ghostty_config"

    # First launch registers the missing launcher entry under the window's application id.
    start_primary primary
    grep -qF "ghostty configuration: warning: $ghostty_config:3: \`font-sise\` is not a Ghostty 1.3.1 setting" "$log" \
      || fail "the window did not warn about the unknown key; see $log"
    grep -qxF "ghostty configuration: ignoring Ghostty settings mimux-gui does not apply: window-height" "$log" \
      || fail "the window did not list the Ghostty setting it ignores; see $log"
    ! grep -q 'warning: .*window-height' "$log" || fail "the window warned about a Ghostty setting it only ignores; see $log"
    grep -q '^terminal font: .* at 13 points and 96 DPI' "$log" || fail "the window did not apply the configured font size; see $log"
    grep -qF "ghostty configuration: translated custom shader \`$shader\`" "$log" \
      || fail "the window did not translate the configured custom shader; see $log"
    grep -qx "StartupWMClass=$id" "$entry" || fail "missing or unexpected launcher entry $entry"
    grep -qx "Exec=env MIMUX_CONFIG=$XDG_CONFIG_HOME/mimux/config.toml $binary --port $port" "$entry" \
      || fail "the launcher entry does not relaunch this port: $(grep ^Exec= "$entry")"
    [[ -s $XDG_DATA_HOME/icons/hicolor/scalable/apps/io.github.mimux.Mimux.svg ]] || fail "missing launcher icon"
    window=$(mimux_windows | awk '{ print $1 }')
    x xprop -id "$window" _GTK_APPLICATION_ID | grep -qF "\"$id\"" || fail "the window does not carry application id $id"
    x xprop -id "$window" WM_CLASS | grep -qF "\"$id\"" || fail "the window class does not name $id"

    background={{ quote(background_rgb) }}
    surface_inset=24
    # Saves the root window as `$artifacts/<name>.png`, keeping a PPM to sample.
    capture() {
      x xwd -root -silent >"$state/$1.xwd"
      xwdtopnm "$state/$1.xwd" 2>/dev/null | pamdepth 255 >"$state/$1.ppm"
      pnmtopng "$state/$1.ppm" >"$artifacts/$1.png"
    }
    # Prints the "R G B" of capture $1 at x $2 and y $3.
    pixel_at() {
      pamcut -left "$2" -top "$3" -width 1 -height 1 "$state/$1.ppm" | pnmtoplainpnm | tail -n 1 | xargs
    }
    measure_window() {
      local geometry
      geometry=$(x xwininfo -id "$window")
      left=$(awk '/Absolute upper-left X/ { print $NF }' <<<"$geometry")
      top=$(awk '/Absolute upper-left Y/ { print $NF }' <<<"$geometry")
      width=$(awk '/Width:/ { print $NF }' <<<"$geometry")
      height=$(awk '/Height:/ { print $NF }' <<<"$geometry")
    }
    tolerance=3
    # Prints "R G B" for color $1 painted over $2 at $3 percent opacity.
    blend() {
      local -a color=($1) base=($2)
      local channel
      for channel in 0 1 2; do
        printf '%d ' $(( ($3 * color[channel] + (100 - $3) * base[channel] + 50) / 100 ))
      done
    }
    near() {
      local -a pixel=($1) expected=($2)
      local channel
      for channel in 0 1 2; do
        (( pixel[channel] - expected[channel] <= tolerance && expected[channel] - pixel[channel] <= tolerance )) || return 1
      done
    }
    # The content area's top in capture $1: the first terminal background pixel down the
    # surface's left inset, which stays above any drawn terminal text and beside the palette.
    content_top_y() {
      pamcut -left $((left + surface_inset)) -top "$top" -width 1 -height "$height" "$state/$1.ppm" \
        | pnmtoplainpnm \
        | awk -v background="$background" -v top="$top" '
            NR > 3 { for (field = 1; field <= NF; field++) values[count++] = $field }
            END {
              for (row = 0; 3 * row < count; row++)
                if (values[3 * row] " " values[3 * row + 1] " " values[3 * row + 2] == background) { print top + row; exit }
            }'
    }
    # The palette's card color and its distance below the content area's top (style.css,
    # session_palette.rs); its first rows are blank at the card's horizontal center.
    palette_card_rgb='56 56 61'
    palette_margin_top=56
    palette_pixel_at() {
      pixel_at "$1" $((left + width / 2)) $(($2 + palette_margin_top + 6))
    }
    # Without saved tabs the window opens on the palette over the empty page, which keeps the
    # terminal background undimmed.
    first_window_drawn() {
      capture root
      measure_window
      empty_page_pixel=$(pixel_at root $((left + surface_inset)) $((top + height - surface_inset)))
      [[ $empty_page_pixel == "$background" ]] || return 1
      local content_top
      content_top=$(content_top_y root)
      [[ -n $content_top ]] || return 1
      startup_palette_pixel=$(palette_pixel_at root "$content_top")
      near "$startup_palette_pixel" "$palette_card_rgb"
    }
    attempts=50 wait_for "the palette over the empty page in the terminal background $background; see $artifacts/root.png" first_window_drawn

    # A second launch raises the running window with the launcher's activation token.
    token="mimux-launch-check-$RANDOM"
    x DESKTOP_STARTUP_ID="$token" timeout 10 "$binary" --port "$port" >"$artifacts/secondary.out" 2>"$artifacts/secondary.err" \
      || fail "second launch did not raise the running window; see $artifacts/secondary.err"
    kill -0 "$gui_pid" 2>/dev/null || fail "the primary window exited"
    [[ $(window_count) -eq 1 ]] || fail "expected one Mimux window, found $(window_count)"
    startup_id_set() {
      x xprop -id "$window" _NET_STARTUP_ID | grep -qF "\"$token\""
    }
    wait_for "the forwarded activation token on the window" startup_id_set
    grep -q 'raising the window with an activation token' "$log" || fail "the primary did not log the raise; see $log"
    x "$binary" --port "$port" status >"$artifacts/status.out" 2>&1 || fail "status failed; see $artifacts/status.out"
    grep -q "running (pid $gui_pid," "$artifacts/status.out" || fail "status does not report pid $gui_pid; see $artifacts/status.out"
    first_pid=$gui_pid
    stop_primary

    # Saved tabs for the relaunch: two sessions of the first project, one of the second, and the
    # second project's session on the unreachable host.
    selected_project_color=2ec27e
    mkdir "$state/alpha" "$state/beta"
    seed project add "{\"id\":\"ALP\",\"display_name\":\"Alpha\",\"directory\":\"$state/alpha\",\"mux_session_name\":\"alpha\",\"color\":\"#$selected_project_color\"}" >/dev/null
    seed project add "{\"id\":\"BET\",\"display_name\":\"Beta\",\"directory\":\"$state/beta\",\"mux_session_name\":\"beta\",\"color\":\"#c061cb\"}" >/dev/null
    seed profile projects add "$profile" ALP BET >/dev/null
    for session in "${local_sessions[@]}"; do
      seed profile tabs open "$profile" "$session" >/dev/null
    done
    seed profile tabs open "$profile" beta --host "$remote_host" >/dev/null

    # Relaunch with a stale entry: it stays until the window closes, and the previous log rotates.
    printf '%s\n' '[Desktop Entry]' 'Name=stale' >"$entry"
    start_primary relaunch
    grep -qx 'Name=stale' "$entry" || fail "the launcher entry changed while its window was open"
    grep -q "pid $first_pid)" "$log.1" || fail "the previous launch's log did not rotate to $log.1"
    grep -q "pid $gui_pid)" "$log" || fail "the relaunch did not start a fresh log"

    # The relaunch restores the saved tabs and attaches each through the server.
    attached() {
      grep -qxE "tmux -N -T sync set-option -w -t =$1: window-size smallest ; attach-session (-f ignore-size )?-t =$1" "$calls"
    }
    for session in "${local_sessions[@]}"; do
      wait_for "the window to attach $session" attached "$session"
    done
    remote_attach_tried() {
      grep -q "^ssh .* $remote_host .*attach-session" "$calls"
    }
    wait_for "the window to try the tab on $remote_host" remote_attach_tried
    window=$(mimux_windows | awk '{ print $1 }')
    measure_window
    # Prints how many pixels near "R G B" $6 capture $1 holds in the rectangle at x $2 and y $3,
    # $4 wide and $5 high.
    count_near() {
      pamcut -left "$2" -top "$3" -width "$4" -height "$5" "$state/$1.ppm" \
        | pnmtoplainpnm \
        | awk -v expected="$6" -v tolerance="$tolerance" '
            BEGIN { split(expected, color, " ") }
            NR > 3 { for (field = 1; field <= NF; field++) values[count++] = $field }
            END {
              for (pixel = 0; 3 * pixel < count; pixel++) {
                close_enough = 1
                for (channel = 0; channel < 3; channel++) {
                  difference = values[3 * pixel + channel] - color[channel + 1]
                  if (difference > tolerance || -difference > tolerance) close_enough = 0
                }
                matches += close_enough
              }
              print matches + 0
            }'
    }
    # The stub attachment's first line, "Mimux launch check", spans 18 cells from the surface's
    # padded top left; strokes of its glyphs cover whole pixels in the foreground.
    read -r cell_width cell_height < <(sed -n 's/^terminal font: .* a \([0-9]*\)x\([0-9]*\) pixel cell$/\1 \2/p' "$log" | tail -n 1) \
      || fail "the window did not log its terminal cell; see $log"
    foreground={{ quote(foreground_rgb) }}
    text_width=$((surface_inset + 20 * cell_width))
    text_pixels_min=20
    project_rgb="$((16#${selected_project_color:0:2})) $((16#${selected_project_color:2:2})) $((16#${selected_project_color:4:2}))"
    # Inside the first tab, past the row's 8px padding (style.css) and its underline's rounded start.
    tab_x=$((left + 8 + 24))
    # Upward from the content area: libadwaita's 3px padding below stacked top bars, the row's 1px
    # border (style.css), the underline's 3 rows at 0.9 opacity, its 2px spacing (tab_row.rs), and
    # the tab, which the window selects on restore and highlights with 0.1 white (style.css).
    # Downward, the selected tab's terminal draws its first row of text, padded by Ghostty's
    # default 2 points, and the rest of that row in the background.
    restored_window_drawn() {
      capture tabs
      surface_pixel=$(pixel_at tabs $((left + surface_inset)) $((top + height - surface_inset)))
      printf 'surface %s (expected %s)\n' "$surface_pixel" "$background" >"$artifacts/tabs.pixels"
      [[ $surface_pixel == "$background" ]] || return 1
      content_top=$(content_top_y tabs)
      [[ -n $content_top ]] || return 1
      border_y=$((content_top - 3 - 1))
      underline_pixel=$(pixel_at tabs "$tab_x" $((border_y - 2)))
      row_pixel=$(pixel_at tabs "$tab_x" $((border_y - 4)))
      tab_pixel=$(pixel_at tabs "$tab_x" $((border_y - 8)))
      underline_expected=$(blend "$project_rgb" "$row_pixel" 90)
      tab_expected=$(blend '255 255 255' "$row_pixel" 10)
      printf 'tab row border y %s, row %s, underline %s (expected %s), selected tab %s (expected %s)\n' "$border_y" \
        "$row_pixel" "$underline_pixel" "$underline_expected" "$tab_pixel" "$tab_expected" >>"$artifacts/tabs.pixels"
      near "$underline_pixel" "$underline_expected" && near "$tab_pixel" "$tab_expected" || return 1
      local row_height=$((2 + cell_height)) blank_width=$((width - surface_inset - text_width))
      text_pixels=$(count_near tabs "$left" "$content_top" "$text_width" "$row_height" "$foreground")
      blank_pixels=$(count_near tabs $((left + text_width)) "$content_top" "$blank_width" "$row_height" "$background")
      printf 'first terminal row: %s foreground pixels (at least %s), %s of %s background pixels after the text\n' \
        "$text_pixels" "$text_pixels_min" "$blank_pixels" $((blank_width * row_height)) >>"$artifacts/tabs.pixels"
      (( text_pixels >= text_pixels_min && blank_pixels == blank_width * row_height ))
    }
    attempts=50 wait_for "the restored tabs and the shown terminal's text over its background; see $artifacts/tabs.png and $artifacts/tabs.pixels" restored_window_drawn
    # The shader's corner turns a gray that changes between captures while the frame clock draws.
    shader_corner() {
      capture "shader-$1"
      pixel_at "shader-$1" $((left + width - 6)) $((top + height - 6))
    }
    shader_animated() {
      local -a first second
      first=($(shader_corner 1))
      sleep 0.3
      second=($(shader_corner 2))
      printf 'shader corner %s then %s\n' "${first[*]}" "${second[*]}" >>"$artifacts/shader.pixels"
      (( first[0] == first[1] && first[1] == first[2] && second[0] == second[1] && second[1] == second[2] )) \
        && [[ ${first[*]} != "${second[*]}" ]] && shader_pixels="${first[*]} to ${second[*]}"
    }
    attempts=10 wait_for "the custom shader to animate the surface's lower right corner; see $artifacts/shader.pixels" shader_animated
    ! grep -q 'custom shaders do not run' "$log" || fail "the GL driver rejected the custom shader; see $log"

    # Ctrl+Shift+T shows the palette over the shown terminal, dimmed by the palette's scrim
    # (style.css). Typing the second project's session and Enter switch to its tab, which hides the
    # palette; Enter without the typed search would keep the first tab selected.
    x xdotool mousemove --window "$window" $((width / 2)) $((height - surface_inset))
    x xdotool key --clearmodifiers ctrl+shift+t
    dimmed_rgb=$(blend '8 9 12' "$background" 55)
    palette_over_terminal() {
      capture palette
      dimmed_pixel=$(pixel_at palette $((left + surface_inset)) $((top + height - surface_inset)))
      palette_pixel=$(palette_pixel_at palette "$content_top")
      printf 'dimmed terminal %s (expected %s), palette card %s (expected %s)\n' \
        "$dimmed_pixel" "$dimmed_rgb" "$palette_pixel" "$palette_card_rgb" >"$artifacts/palette.pixels"
      near "$dimmed_pixel" "$dimmed_rgb" && near "$palette_pixel" "$palette_card_rgb"
    }
    attempts=50 wait_for "the palette over the dimmed terminal after Ctrl+Shift+T; see $artifacts/palette.png and $artifacts/palette.pixels" palette_over_terminal
    x xdotool type --delay 30 "${local_sessions[2]}"
    x xdotool key Return
    switched_to_typed_tab() {
      capture switched
      local surface first_tab
      surface=$(pixel_at switched $((left + surface_inset)) $((top + height - surface_inset)))
      first_tab=$(pixel_at switched "$tab_x" $((border_y - 8)))
      printf 'terminal %s (expected %s), first tab %s (expected unselected %s)\n' \
        "$surface" "$background" "$first_tab" "$row_pixel" >"$artifacts/switched.pixels"
      [[ $surface == "$background" ]] && near "$first_tab" "$row_pixel"
    }
    attempts=50 wait_for "the typed session's tab to replace the palette; see $artifacts/switched.png and $artifacts/switched.pixels" switched_to_typed_tab
    # Esc closes a palette over the same tab, whose terminal takes the keyboard back: its steady
    # cursor, alone on the row after the stub's two lines, fills its cell again once focused,
    # where an unfocused one draws only an outline. The sampled rectangle spans that row's
    # padding and first cells.
    x xdotool key --clearmodifiers ctrl+shift+t
    attempts=50 wait_for "the palette over the dimmed terminal again; see $artifacts/palette.png and $artifacts/palette.pixels" palette_over_terminal
    x xdotool key Escape
    cursor_cell_pixels=$((cell_width * cell_height))
    terminal_refocused() {
      capture refocused
      local surface
      surface=$(pixel_at refocused $((left + surface_inset)) $((top + height - surface_inset)))
      cursor_pixels=$(count_near refocused "$left" $((content_top + 2 * cell_height)) \
        "$surface_inset" $((cell_height + 4)) "$foreground")
      printf 'terminal %s (expected %s), %s cursor pixels in the foreground (a cell holds %s)\n' \
        "$surface" "$background" "$cursor_pixels" "$cursor_cell_pixels" >"$artifacts/refocused.pixels"
      [[ $surface == "$background" ]] && (( cursor_pixels * 10 >= cursor_cell_pixels * 8 ))
    }
    attempts=50 wait_for "Esc to close the palette and focus the terminal's filled cursor; see $artifacts/refocused.png and $artifacts/refocused.pixels" terminal_refocused

    # Ghostty's tab keybindings: Alt+1 selects the first tab and Ctrl+Page Down the next one.
    first_tab_selected() {
      capture "keys-$1"
      local first_tab
      first_tab=$(pixel_at "keys-$1" "$tab_x" $((border_y - 8)))
      printf '%s: first tab %s (selected %s, unselected %s)\n' "$1" "$first_tab" "$tab_expected" "$row_pixel" \
        >>"$artifacts/keys.pixels"
      if [[ $2 == selected ]]; then near "$first_tab" "$tab_expected"; else near "$first_tab" "$row_pixel"; fi
    }
    x xdotool key --clearmodifiers alt+1
    attempts=50 wait_for "Alt+1 to select the first tab; see $artifacts/keys.pixels" first_tab_selected alt-1 selected
    x xdotool key --clearmodifiers ctrl+Page_Down
    attempts=50 wait_for "Ctrl+Page Down to select the next tab; see $artifacts/keys.pixels" first_tab_selected next unselected

    # Editing the configuration reloads it: the terminal takes the new background, and a binding
    # the edit adds selects the first tab.
    reloaded_rgb='16 32 48'
    sed -i "s/^background = .*/background = 102030/" "$ghostty_config"
    printf '%s\n' 'keybind = ctrl+shift+y=goto_tab:1' >>"$ghostty_config"
    configuration_reloaded() {
      grep -qx 'ghostty configuration: reloaded' "$log" || return 1
      capture reloaded
      reloaded_pixel=$(pixel_at reloaded $((left + surface_inset)) $((top + height - surface_inset)))
      printf 'terminal %s (expected %s)\n' "$reloaded_pixel" "$reloaded_rgb" >"$artifacts/reloaded.pixels"
      [[ $reloaded_pixel == "$reloaded_rgb" ]]
    }
    attempts=50 wait_for "the edited configuration's background; see $artifacts/reloaded.png, $artifacts/reloaded.pixels, and $log" configuration_reloaded
    x xdotool key --clearmodifiers ctrl+shift+y
    attempts=50 wait_for "the reloaded binding to select the first tab; see $artifacts/keys.pixels" first_tab_selected reloaded selected

    # The quake window runs beside the session window as its own application, with its own entry,
    # log, and sessions, and leaves the profile's saved tabs alone. The session window registered
    # the quake's entry, hidden from menus, which the quake-terminal GNOME extension launches.
    quake_id="io.github.mimux.Gui.Quake.p$port"
    quake_entry="$XDG_DATA_HOME/applications/$quake_id.desktop"
    quake_log="$XDG_CONFIG_HOME/mimux/gui/$port/quake.log"
    quake_saved="$XDG_CONFIG_HOME/mimux/gui/$port/quake.json"
    grep -qx "Exec=env MIMUX_CONFIG=$XDG_CONFIG_HOME/mimux/config.toml $binary --port $port quake" "$quake_entry" \
      || fail "the session window did not register the quake's launcher entry; see $quake_entry"
    grep -qx 'NoDisplay=true' "$quake_entry" || fail "the quake's launcher entry shows in application menus"
    saved_tabs=$(seed profile tabs list "$profile")
    quake_windows() {
      x xwininfo -root -tree | grep '"Mimux Quake"' | grep -v ' 1x1+' || true
    }
    quake_shown() {
      [[ -n $(quake_windows) ]]
    }
    env "${gui_environment[@]}" "$binary" --port "$port" quake >"$artifacts/quake.out" 2>"$artifacts/quake.err" &
    quake_pid=$!
    wait_for "the quake window" quake_shown
    quake_window=$(quake_windows | awk '{ print $1 }')
    x xprop -id "$quake_window" _GTK_APPLICATION_ID | grep -qF "\"$quake_id\"" || fail "the quake does not carry application id $quake_id"
    x xprop -id "$quake_window" WM_CLASS | grep -qF "\"$quake_id\"" || fail "the quake's window class does not name $quake_id"
    [[ $(window_count) -eq 1 ]] || fail "the quake changed the session window count to $(window_count)"
    # Without saved sessions, the quake starts a scratch session on this machine.
    wait_for "the quake to start and attach its scratch session" attached quake
    grep -q '^tmux new-session -d -s quake -c ' "$calls" || fail "the quake did not start its scratch session; see $artifacts/calls.log"
    quake_geometry=$(x xwininfo -id "$quake_window")
    quake_left=$(awk '/Absolute upper-left X/ { print $NF }' <<<"$quake_geometry")
    quake_top=$(awk '/Absolute upper-left Y/ { print $NF }' <<<"$quake_geometry")
    quake_width=$(awk '/Width:/ { print $NF }' <<<"$quake_geometry")
    quake_height=$(awk '/Height:/ { print $NF }' <<<"$quake_geometry")
    # The terminal runs to the window's top edge, with no header or frame. The chip sits 10px in
    # from the top right corner, at least 28px high with 10px of padding inside its right edge
    # (quake_overlay.rs, style.css); the session list's card takes its place there.
    chip_x=$((quake_left + quake_width - 10 - 5))
    chip_y=$((quake_top + 10 + 14))
    chip_rgb=$(blend '40 40 45' "$reloaded_rgb" 94)
    quake_chip_drawn() {
      capture quake
      quake_top_pixel=$(pixel_at quake $((quake_left + quake_width / 2)) $((quake_top + 4)))
      chip_pixel=$(pixel_at quake "$chip_x" "$chip_y")
      printf 'top edge %s (expected the terminal %s), chip %s (expected %s)\n' \
        "$quake_top_pixel" "$reloaded_rgb" "$chip_pixel" "$chip_rgb" >>"$artifacts/quake.pixels"
      [[ $quake_top_pixel == "$reloaded_rgb" ]] && near "$chip_pixel" "$chip_rgb"
    }
    attempts=50 wait_for "the chrome-less quake with its corner chip; see $artifacts/quake.png and $artifacts/quake.pixels" quake_chip_drawn
    quake_list_shown() {
      capture quake-list
      list_pixel=$(pixel_at quake-list $((quake_left + quake_width - 10 - 2)) $((quake_top + 10 + 60)))
      printf 'list %s (expected %s)\n' "$list_pixel" "$palette_card_rgb" >>"$artifacts/quake.pixels"
      near "$list_pixel" "$palette_card_rgb"
    }
    x xdotool mousemove "$chip_x" "$chip_y"
    attempts=50 wait_for "hovering the chip to open the session list; see $artifacts/quake-list.png and $artifacts/quake.pixels" quake_list_shown
    x xdotool mousemove $((quake_left + 40)) $((quake_top + quake_height - 40))
    attempts=50 wait_for "the pointer leaving the list to show the chip again; see $artifacts/quake.png and $artifacts/quake.pixels" quake_chip_drawn
    # Ghostty's new_tab binding opens the list for the keyboard; the row after the shown session
    # starts another scratch session on this machine.
    x xdotool key --clearmodifiers ctrl+shift+t
    attempts=50 wait_for "Ctrl+Shift+T to open the session list; see $artifacts/quake-list.png and $artifacts/quake.pixels" quake_list_shown
    x xdotool key Down Return
    wait_for "the quake to start and attach a second scratch session" attached quake-1
    quake_saves_both() {
      grep -q '"quake"' "$quake_saved" && grep -q '"quake-1"' "$quake_saved"
    }
    wait_for "the quake to save both sessions in $quake_saved" quake_saves_both
    [[ $(seed profile tabs list "$profile") == "$saved_tabs" ]] || fail "the quake changed the profile's saved tabs; see $artifacts/seed.out"
    x "$binary" --port "$port" quake status >"$artifacts/quake-status.out" 2>&1 || fail "quake status failed; see $artifacts/quake-status.out"
    grep -q "running (pid $quake_pid," "$artifacts/quake-status.out" || fail "quake status does not report pid $quake_pid; see $artifacts/quake-status.out"
    x "$binary" --port "$port" quake stop >"$artifacts/quake-stop.out"
    grep -q '^Stopped the Mimux Quake window' "$artifacts/quake-stop.out" || fail "quake stop did not report stopping; see $artifacts/quake-stop.out"
    wait "$quake_pid" || fail "the quake exited with an error; see $quake_log"
    grep -q "^started $quake_id " "$quake_log" || fail "the quake did not log to $quake_log"
    kill -0 "$gui_pid" 2>/dev/null || fail "stopping the quake stopped the session window"

    stop_primary
    grep -qx "StartupWMClass=$id" "$entry" || fail "the launcher entry was not refreshed after its window closed"
    ! grep '^systemd-run ' "$calls" | grep -qv -- '-- [^ ]*tmux new-session -d -s quake' \
      || fail "the server scoped something besides the quake's stub sessions; see $artifacts/calls.log"

    kill -0 "$xvfb"
    echo "the custom shader animated the surface corner from gray RGB $shader_pixels"
    echo "mimux-gui checks passed on $display against port $port: startup errors, Ghostty configuration, raise with token, status and stop, log rotation, launcher entry, the startup palette RGB $startup_palette_pixel over the empty page RGB $empty_page_pixel, ${#local_sessions[@]} local tabs restored and attached with the selected project's underline RGB $underline_pixel, the shown terminal's first row drawn with $text_pixels foreground pixels, the palette over the terminal dimmed to RGB $dimmed_pixel, typing a session's name switching to its tab, Esc returning the keyboard to the terminal, tab keybindings, a configuration edit reloading the background to RGB $reloaded_pixel and its keybindings, and the quake window beside it with its own entry, two scratch sessions, the chip RGB $chip_pixel over its edge-to-edge terminal, and its session list on hover and on Ctrl+Shift+T; artifacts in $artifacts"

# Drive a build's `dev-terminal` window with synthetic X11 input on a private display and session bus inside a bounded user scope: keys and the kitty keyboard protocol for an invented agent TUI, dead keys and a composed character with its preedit, mouse reports, wheel scrolling, selections copied to the primary selection, middle-click and bracketed paste, paste confirmation, focus reports, Ghostty keybindings and configuration reload, and tmux mouse mode copying through OSC 52 with keys passing through to tmux. Without a binary, build the debug one.
[linux]
[script('bash')]
input binary='':
    set -Eeuo pipefail
    binary={{ quote(binary) }}
    if [[ -z $binary ]]; then
      cargo build --quiet -p mimux-gui
      binary=target/debug/mimux-gui
    fi
    binary=$(realpath "$binary")
    command -v tmux >/dev/null || { echo "tmux is required for the tmux mouse mode check" >&2; exit 1; }
    artifacts=$(realpath -m .artifacts/gui-input)
    rm -rf "$artifacts"
    mkdir -p "$artifacts"
    unit="mimux-gui-input-$$-$RANDOM"
    trap 'systemctl --user stop "$unit.scope" 2>/dev/null || true' EXIT
    # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
    systemd-run --user --scope --quiet --unit="$unit" \
      -p MemoryMax={{ scope_memory_max }} -p TasksMax={{ scope_tasks_max }} -p RuntimeMaxSec={{ scope_runtime_max_sec }} \
      -- env -i PATH="$PATH" LANG=C.UTF-8 \
      just gui _input_session "$unit.scope" "$binary" "$(command -v tmux)" "$artifacts"

[script('bash')]
_input_session scope binary tmux artifacts:
    set -Eeuo pipefail
    scope={{ quote(scope) }}
    binary={{ quote(binary) }}
    tmux={{ quote(tmux) }}
    artifacts={{ quote(artifacts) }}
    fail() {
      echo "$*" >&2
      exit 1
    }
    grep -q "/$scope\$" /proc/self/cgroup || fail "not running inside $scope"
    runtime_max=$(XDG_RUNTIME_DIR="/run/user/$(id -u)" systemctl --user show -P RuntimeMaxUSec "$scope")
    [[ -n $runtime_max && $runtime_max != infinity ]] || fail "$scope has no RuntimeMaxSec"
    [[ -z ${DISPLAY-}${WAYLAND_DISPLAY-}${DBUS_SESSION_BUS_ADDRESS-}${XAUTHORITY-}${HOME-} ]] \
      || fail "live session variables leaked into $scope"

    state=$(mktemp -d -t mimux-gui-input.XXXXXX)
    trap 'kill $(jobs -p) 2>/dev/null || true; wait; rm -rf "$state"' EXIT
    mkdir -m 700 "$state/runtime"
    export HOME="$state/home" XDG_CONFIG_HOME="$state/config" XDG_DATA_HOME="$state/data" \
      XDG_CACHE_HOME="$state/cache" XDG_STATE_HOME="$state/state" XDG_RUNTIME_DIR="$state/runtime" \
      TMPDIR="$state/tmp" TMUX_TMPDIR="$state/tmux" GSETTINGS_BACKEND=memory GTK_A11Y=none NO_AT_BRIDGE=1 \
      GDK_DEBUG=no-portals GIO_USE_VFS=local GTK_IM_MODULE=gtk-im-context-simple
    mkdir -p "$HOME" "$TMPDIR" "$TMUX_TMPDIR"

    # Waits up to `attempts` tenths of a second, five seconds unless the caller sets it.
    wait_for() {
      local description=$1 _
      shift
      for _ in $(seq 1 "${attempts:-50}"); do
        "$@" && return 0
        sleep 0.1
      done
      fail "timed out waiting for $description"
    }

    printf '%s\n' '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">' \
      "<busconfig><type>session</type><listen>unix:dir=$state/runtime</listen><auth>EXTERNAL</auth>" \
      '<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>' \
      >"$state/bus.conf"
    dbus-daemon --config-file="$state/bus.conf" --nofork --nopidfile --print-address=3 3>"$state/bus-address" 2>"$artifacts/dbus.log" &
    wait_for "the private session bus" test -s "$state/bus-address"
    export DBUS_SESSION_BUS_ADDRESS=$(head -n 1 "$state/bus-address")

    cookie=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
    touch "$state/xauthority"
    xauth -q -f "$state/xauthority" add :0 . "$cookie"
    Xvfb -displayfd 3 -auth "$state/xauthority" -nolisten tcp -screen 0 1280x800x24 3>"$state/display" 2>"$artifacts/xvfb.log" &
    wait_for "the private display" test -s "$state/display"
    display=":$(head -n 1 "$state/display")"
    xauth -q -f "$state/xauthority" add "$display" . "$cookie"
    export DISPLAY="$display" XAUTHORITY="$state/xauthority" GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 \
      __GLX_VENDOR_LIBRARY_NAME=mesa __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json \
      EGL_LOG_LEVEL=fatal
    # The US international layout has dead keys, which the input method composes.
    setxkbmap -layout us -variant intl

    # An invented appearance without padding, so cells start at the window's corner.
    foreground_rgb='240 230 200'
    printf '%s\n' 'font-size = 12' 'window-padding-x = 0' 'window-padding-y = 0' \
      'background = 1e1e2e' 'foreground = f0e6c8' 'cursor-style-blink = false' >"$state/appearance"

    # The program under test records every byte it receives and writes what the check sends
    # through its control pipe, hex-encoded one line at a time.
    cat >"$state/recorder.py" <<'EOF'
    import os, select, sys, termios, tty
    record = open(sys.argv[1], "ab", buffering=0)
    control = os.open(sys.argv[2], os.O_RDONLY | os.O_NONBLOCK)
    writer = os.open(sys.argv[2], os.O_WRONLY)
    terminal = sys.stdin.fileno()
    tty.setraw(terminal)
    open(sys.argv[3], "w").close()
    pending = b""
    while True:
        readable, _, _ = select.select([terminal, control], [], [])
        if terminal in readable:
            data = os.read(terminal, 4096)
            if not data:
                break
            record.write(data)
        if control in readable:
            pending += os.read(control, 4096)
            while b"\n" in pending:
                line, pending = pending.split(b"\n", 1)
                os.write(1, bytes.fromhex(line.decode()))
    EOF
    record="$state/record"
    control="$state/control"
    touch "$record"
    mkfifo "$control"

    "$binary" dev-terminal --config "$state/appearance" --columns 60 --rows 12 -- \
      python3 -I "$state/recorder.py" "$record" "$control" "$state/recorder-ready" \
      >"$artifacts/recorder.out" 2>"$artifacts/recorder.err" &
    recorder_pid=$!
    window_shown() {
      window=$(xdotool search --onlyvisible --name '^Mimux$' 2>/dev/null | head -n 1)
      [[ -n $window ]]
    }
    attempts=200 wait_for "the development window" window_shown
    read -r cell_width cell_height < <(sed -n 's/^terminal font: .* a \([0-9]*\)x\([0-9]*\) pixel cell$/\1 \2/p' "$artifacts/recorder.err" | tail -n 1) \
      || fail "the window did not log its terminal cell; see $artifacts/recorder.err"
    xdotool windowfocus --sync "$window"

    # Writes printf-escaped $1 to the terminal through the recorder.
    show() {
      printf '%b' "$1" | od -An -tx1 | tr -d ' \n' >"$control"
      printf '\n' >"$control"
    }
    received=0
    # Waits until the program received printf-escaped $2 after what earlier checks consumed.
    expect_input() {
      local description=$1 expected="$state/expected" actual="$state/actual" length
      printf '%b' "$2" >"$expected"
      length=$(stat -c %s "$expected")
      arrived() {
        (( $(stat -c %s "$record") >= received + length ))
      }
      wait_for "$description" arrived
      tail -c +$((received + 1)) "$record" | head -c "$length" >"$actual"
      cmp -s "$expected" "$actual" \
        || fail "$description: expected $(od -An -c "$expected" | xargs), received $(od -An -c "$actual" | xargs)"
      received=$((received + length))
      checks+=("$description")
    }
    expect_nothing() {
      sleep 0.5
      (( $(stat -c %s "$record") == received )) \
        || fail "$1: the program received $(tail -c +$((received + 1)) "$record" | od -An -c | xargs)"
      checks+=("$1")
    }
    # Moves the pointer to the center of cell ($1, $2).
    point_at() {
      xdotool mousemove --window "$window" $(( $1 * cell_width + cell_width / 2 )) $(( $2 * cell_height + cell_height / 2 ))
    }
    primary_is() {
      [[ $(xclip -o -selection primary 2>/dev/null) == "$1" ]]
    }
    clipboard_is() {
      [[ $(xclip -o -selection clipboard 2>/dev/null) == "$1" ]]
    }
    checks=()
    wait_for "the recorder's raw terminal" test -e "$state/recorder-ready"
    sleep 0.5

    # Keys in legacy encoding.
    xdotool type --delay 20 'hi'
    xdotool key Return ctrl+c alt+x Up
    expect_input "typed text and legacy keys" 'hi\r\003\033x\033[A'
    show '\033[?1h'
    sleep 0.2
    xdotool key Up
    expect_input "an application-mode arrow" '\033OA'
    show '\033[?1l'

    # An agent TUI in the style of Claude Code: kitty keyboard disambiguation, bracketed paste,
    # and focus reports.
    show '\033[>1u\033[?2004h\033[?1004h'
    sleep 0.2
    xdotool key shift+Return ctrl+c Escape
    xdotool type 'ok'
    expect_input "kitty-encoded keys" '\033[13;2u\033[99;5u\033[27uok'
    root=$(xwininfo -root -int | awk '/Window id:/ { print $4 }')
    xdotool windowfocus --sync "$root"
    expect_input "a focus-lost report" '\033[O'
    xdotool windowfocus --sync "$window"
    expect_input "a focus-gained report" '\033[I'
    show '\033[<u\033[?1004l\033[?2004l'

    # Dead keys and a composed character; the composition shows at the cursor first.
    xdotool key dead_acute e
    expect_input "a dead key composing e acute" '\303\251'
    # The cursor hides, so only the preedit draws in the foreground on the first row.
    show '\033[2J\033[H\033[?25l'
    sleep 0.3
    capture() {
      xdotool getwindowgeometry "$window" >/dev/null
      xwd -silent -id "$window" | xwdtopnm 2>/dev/null | pamdepth 255 >"$state/$1.ppm"
      pnmtopng "$state/$1.ppm" >"$artifacts/$1.png"
    }
    # Prints how many pixels near the foreground the first row's first eight cells hold.
    foreground_pixels() {
      pamcut -left 0 -top 0 -width $((8 * cell_width)) -height "$cell_height" "$state/$1.ppm" \
        | pnmtoplainpnm \
        | awk -v expected="$foreground_rgb" '
            BEGIN { split(expected, color, " ") }
            NR > 3 { for (field = 1; field <= NF; field++) values[count++] = $field }
            END {
              for (pixel = 0; 3 * pixel < count; pixel++) {
                near = 1
                for (channel = 0; channel < 3; channel++) {
                  difference = values[3 * pixel + channel] - color[channel + 1]
                  if (difference > 24 || -difference > 24) near = 0
                }
                matches += near
              }
              print matches + 0
            }'
    }
    capture before-preedit
    xdotool key ctrl+shift+u
    xdotool type '2603'
    preedit_drawn() {
      capture preedit
      (( $(foreground_pixels preedit) > $(foreground_pixels before-preedit) + 40 ))
    }
    wait_for "the preedit at the cursor; see $artifacts/preedit.png" preedit_drawn
    checks+=("preedit drawn at the cursor")
    expect_nothing "no input while composing"
    xdotool key space
    expect_input "a character composed by code point" '\342\230\203'
    show '\033[?25h'

    # Mouse reports in SGR format, button-event tracking, and wheel steps of three rows.
    show '\033[?1002h\033[?1006h'
    sleep 0.2
    point_at 4 2
    xdotool click 1
    expect_input "an SGR click report" '\033[<0;5;3M\033[<0;5;3m'
    xdotool mousedown 1
    point_at 7 2
    xdotool mouseup 1
    expect_input "an SGR drag report" '\033[<0;5;3M\033[<32;8;3M\033[<0;8;3m'
    xdotool click 4
    expect_input "wheel reports" '\033[<64;8;3M\033[<64;8;3M\033[<64;8;3M'
    xdotool click 3
    expect_input "a right-click report" '\033[<2;8;3M\033[<2;8;3m'
    show '\033[?1002l\033[?1006l'

    # A pager on the alternate screen receives the wheel as arrow keys.
    show '\033[?1049h'
    sleep 0.2
    xdotool click 5
    expect_input "wheel arrows on the alternate screen" '\033[B\033[B\033[B'
    show '\033[?1049l'

    # Selections copy to the primary selection, which a middle click pastes.
    show '\033[2J\033[Halpha beta gamma\r\n'
    sleep 0.3
    point_at 7 0
    xdotool click --repeat 2 --delay 80 1
    wait_for "a double click to copy the word to the primary selection" primary_is beta
    checks+=("double-click word selection copied to the primary selection")
    xdotool click 2
    expect_input "a middle-click paste" 'beta'
    point_at 0 0
    xdotool mousedown 1
    point_at 5 0
    xdotool mouseup 1
    wait_for "a drag to copy its cells to the primary selection" primary_is alpha
    checks+=("drag selection copied to the primary selection")
    show '\033[?2004h'
    sleep 0.2
    xdotool click 2
    expect_input "a bracketed middle-click paste" '\033[200~alpha\033[201~'
    show '\033[?2004l'

    # A paste with a line break waits for confirmation; Escape cancels it.
    printf 'one\ntwo' | xclip -selection primary -i
    sleep 0.2
    xdotool click 2
    # Outside a libadwaita window, the confirmation opens its own window.
    dialog_shown() {
      dialog=$(xdotool search --onlyvisible --pid "$recorder_pid" 2>/dev/null | grep -vx "$window" | head -n 1)
      [[ -n $dialog ]]
    }
    wait_for "the paste confirmation" dialog_shown
    expect_nothing "nothing pasted before confirmation"
    xdotool windowfocus --sync "$dialog"
    xdotool key Escape
    dialog_closed() {
      ! dialog_shown
    }
    wait_for "Escape to close the paste confirmation" dialog_closed
    expect_nothing "nothing pasted after cancelling"
    kill "$recorder_pid"
    wait "$recorder_pid" || fail "the development window exited with an error; see $artifacts/recorder.err"

    # Ghostty keybindings from an invented configuration over Ghostty's defaults: text, CSI, and
    # escape bindings, an unbound default, a key sequence, a performable copy, pastes, and font
    # sizes. The window reloads the file when an editor replaces it, and on the reload binding.
    keys_config="$state/keys.conf"
    write_keys_config() {
      printf '%s\n' 'font-size = 12' 'window-padding-x = 0' 'window-padding-y = 0' \
        "background = $1" 'foreground = f0e6c8' 'cursor-style-blink = false' \
        'keybind = ctrl+shift+h=text:hello\n' 'keybind = ctrl+alt+k=csi:42~' 'keybind = ctrl+alt+e=esc:E' \
        'keybind = ctrl+shift+a=unbind' 'keybind = ctrl+b>n=text:sequence' \
        'keybind = performable:ctrl+c=copy_to_clipboard' "${@:2}" >"$keys_config.new"
      mv "$keys_config.new" "$keys_config"
    }
    write_keys_config 1e1e2e
    record="$state/record-keys"
    control="$state/control-keys"
    received=0
    touch "$record"
    mkfifo "$control"
    rm -f "$state/recorder-ready"
    "$binary" dev-terminal --config "$keys_config" --columns 60 --rows 12 -- \
      python3 -I "$state/recorder.py" "$record" "$control" "$state/recorder-ready" \
      >"$artifacts/keys.out" 2>"$artifacts/keys.err" &
    keys_pid=$!
    attempts=200 wait_for "the keybinding window" window_shown
    xdotool windowfocus --sync "$window"
    wait_for "the keybinding recorder's raw terminal" test -e "$state/recorder-ready"
    sleep 0.5
    xdotool key ctrl+shift+h
    expect_input "a text binding" 'hello\n'
    xdotool key ctrl+alt+k ctrl+alt+e
    expect_input "CSI and escape bindings" '\033[42~\033E'
    # Ghostty binds Ctrl+Shift+O to splits, which mimux-gui lacks, so the key reaches the program
    # like the keys Ghostty does not bind.
    xdotool key ctrl+shift+o alt+s ctrl+o
    expect_input "a key bound to an action mimux-gui does not perform, and unbound keys" '\033[111;6u\033s\017'
    xdotool key ctrl+b n
    expect_input "a key sequence" 'sequence'
    xdotool key ctrl+b x
    expect_input "an unmatched key sequence sending its keys" '\002x'
    xdotool key ctrl+c
    expect_input "a performable copy without a selection sending its key" '\003'
    # Releasing the letter before its modifiers, as people type, so kitty reports carry them.
    chord() {
      xdotool keydown "$1+$2" keyup "$2" keyup "$1"
    }
    show '\033[>3u'
    sleep 0.2
    chord ctrl+shift a
    expect_input "an unbound default binding reaching a kitty program" '\033[97;6u\033[97;6:3u'
    chord ctrl+shift c
    expect_input "the copy binding without a selection" '\033[99;6u\033[99;6:3u'
    show '\033[2J\033[Hgamma delta\r\n'
    sleep 0.3
    point_at 8 0
    xdotool click --repeat 2 --delay 80 1
    wait_for "a double click to select a word" primary_is delta
    printf 'stale' | xclip -selection clipboard -i
    chord ctrl+shift c
    wait_for "the copy binding to copy the selection" clipboard_is delta
    expect_nothing "the copy binding swallowing its press and release"
    show '\033[<u'
    printf 'stale' | xclip -selection clipboard -i
    xdotool key ctrl+c
    wait_for "a performable copy to copy the selection" clipboard_is delta
    expect_nothing "a performable copy swallowing its key"
    printf 'pasted' | xclip -selection clipboard -i
    sleep 0.2
    xdotool key ctrl+shift+v
    expect_input "the paste binding" 'pasted'
    font_logged() {
      (( $(grep -c "^terminal font: .* at $1 points" "$artifacts/keys.err") >= $2 ))
    }
    xdotool key ctrl+equal
    wait_for "Ctrl+= to measure a 13 point font" font_logged 13 1
    xdotool key ctrl+0
    wait_for "Ctrl+0 to return to the 12 point font" font_logged 12 2
    checks+=("font size bindings")
    reloaded() {
      (( $(grep -c '^ghostty configuration: reloaded$' "$artifacts/keys.err") >= $1 ))
    }
    write_keys_config 203040 'keybind = ctrl+shift+y=text:reloaded'
    wait_for "the replaced file to reload; see $artifacts/keys.err" reloaded 1
    xdotool key ctrl+shift+y
    expect_input "a binding the reload added" 'reloaded'
    reloaded_background() {
      capture reloaded
      local pixel
      pixel=$(pamcut -left $((60 * cell_width - 4)) -top $((12 * cell_height - 4)) -width 1 -height 1 "$state/reloaded.ppm" \
        | pnmtoplainpnm | tail -n 1 | xargs)
      [[ $pixel == '32 48 64' ]]
    }
    wait_for "the reloaded background; see $artifacts/reloaded.png" reloaded_background
    checks+=("the reloaded background")
    xdotool key ctrl+shift+comma
    wait_for "the reload binding to reload" reloaded 2
    checks+=("the reload binding")
    kill "$keys_pid"
    wait "$keys_pid" || fail "the keybinding window exited with an error; see $artifacts/keys.err"

    # tmux with mouse mode: dragging selects in tmux, which copies through OSC 52, and Shift
    # selects over it. Its root-table keys, such as a scratch popup toggle, and a key whose Ghostty
    # binding the configuration unbinds reach tmux; a key Ghostty binds does not.
    cat >"$state/tmux.conf" <<'EOF'
    set -g mouse on
    set -g set-clipboard on
    set -as terminal-features ',xterm-256color:clipboard'
    set -g status off
    EOF
    printf '%s\n' "bind -n M-u run-shell 'touch $state/scratch-toggled'" \
      "bind -n S-PPage run-shell 'touch $state/unbound-reached-tmux'" \
      "bind -n S-NPage run-shell 'touch $state/bound-reached-tmux'" >>"$state/tmux.conf"
    cp "$state/appearance" "$state/tmux-appearance"
    printf '%s\n' 'keybind = shift+page_up=unbind' >>"$state/tmux-appearance"
    "$binary" dev-terminal --config "$state/tmux-appearance" --columns 60 --rows 12 -- \
      "$tmux" -L mimux-input -f "$state/tmux.conf" new-session "printf 'alpha beta gamma\n'; exec cat >/dev/null" \
      >"$artifacts/tmux.out" 2>"$artifacts/tmux.err" &
    attempts=200 wait_for "the tmux window" window_shown
    xdotool windowfocus --sync "$window"
    sleep 1.5
    point_at 0 0
    xdotool mousedown 1
    point_at 3 0
    sleep 0.2
    point_at 4 0
    capture tmux-drag
    xdotool mouseup 1
    # tmux copies up to the cell before the pointer.
    wait_for "tmux to copy its mouse selection through OSC 52; see $artifacts/tmux-drag.png" clipboard_is alph
    checks+=("tmux mouse-mode drag copied through OSC 52")
    point_at 6 0
    xdotool keydown shift mousedown 1
    point_at 11 0
    xdotool mouseup 1 keyup shift
    wait_for "a Shift drag to select over tmux" primary_is beta
    checks+=("Shift drag selected over tmux mouse mode")
    xdotool key alt+u
    wait_for "Alt+U to reach tmux's root table" test -e "$state/scratch-toggled"
    checks+=("a key Ghostty does not bind reaching tmux")
    xdotool key shift+Page_Up
    wait_for "Shift+Page Up, unbound from Ghostty's scroll, to reach tmux" test -e "$state/unbound-reached-tmux"
    checks+=("an unbound Ghostty default reaching tmux")
    xdotool key shift+Page_Down
    sleep 1
    [[ ! -e $state/bound-reached-tmux ]] || fail "Shift+Page Down reached tmux although Ghostty binds it to scrolling"
    checks+=("a Ghostty-bound key kept from tmux")
    "$tmux" -L mimux-input kill-server 2>/dev/null || true

    echo "mimux-gui input checks passed on $display: ${#checks[@]} checks, cell ${cell_width}x${cell_height}"
    printf '  %s\n' "${checks[@]}"
