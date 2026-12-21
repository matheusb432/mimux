#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
export HOME="$root/test home"
export XDG_DATA_HOME="$HOME/.local/share" XDG_STATE_HOME="$HOME/.local/state" XDG_CACHE_HOME="$HOME/.cache" XDG_CONFIG_HOME="$HOME/.config" XDG_RUNTIME_DIR="$HOME/run"
export PATH=/usr/bin:/bin
export GITHUB_TOKEN=invented
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
mkdir -p "$HOME" "$root/core/pwf-runtime" "$root/files" "$root/desktop" "$XDG_RUNTIME_DIR"
printf 'example\n' > "$root/core/pwf-runtime/init.lua"
for command in mimux mimux-server git-tools gtl pwf pwf-nvim pwf-mcp; do
    cat > "$root/core/$command" <<'SCRIPT'
#!/bin/sh
test -z "${GITHUB_TOKEN:-}" || exit 1
echo "$1" >> "$HOME/calls"
SCRIPT
done
touch "$root/desktop"/{mimux-gui,mimux-pet,mimux-shell.zip}
suffix="1.2.3-$(uname -m)-unknown-linux-gnu.tar.gz"
archive="mimux-$suffix"
tar -C "$root/core" -czf "$root/files/$archive" .
tar -C "$root/desktop" -czf "$root/files/mimux-desktop-$suffix" .
(cd "$root/files" && sha256sum -- *.tar.gz > SHA256SUMS)
install=(bash install.sh --from "$root/files")
"${install[@]}"
[[ $(cat "$HOME/calls") == setup && -x "$HOME/.local/bin/pwf" && ! -e "$HOME/.local/bin/mimux-gui" ]]
cmp "$root/core/pwf-runtime/init.lua" "$XDG_DATA_HOME/pwf/runtime/init.lua"

# A first desktop install on GNOME ends by naming how to open the terminal and dock the quake.
mkdir "$root/gnome" "$root/gnome home"
printf '#!/bin/sh\n' > "$root/gnome/gnome-extensions"
chmod +x "$root/gnome/gnome-extensions"
desktop_install=(env HOME="$root/gnome home" XDG_DATA_HOME="$root/gnome home/data" PATH="$root/gnome:$PATH")
output=$("${desktop_install[@]}" XDG_CURRENT_DESKTOP=ubuntu:GNOME "${install[@]}" --desktop)
[[ $output == *"$root/gnome home/.local/bin/mimux-gui"* && $output == *'gnome-extensions enable mimux-shell@mimux.github.io'* ]]
output=$("${desktop_install[@]}" XDG_CURRENT_DESKTOP=sway "${install[@]}" --desktop)
[[ $output == *"$root/gnome home/.local/bin/mimux-gui"* && $output != *gnome-extensions* ]]

XDG_CURRENT_DESKTOP=sway "${install[@]}" --version 1.2.3 --desktop --update
[[ $(cat "$HOME/calls") == $'setup\ndown\nsetup\nup' && -x "$HOME/.local/bin/mimux-gui" ]]
expect_failure() {
    if "${install[@]}" --update "$@"; then
        echo "unexpected successful install" >&2
        exit 1
    fi
    [[ $(cat "$HOME/calls") == $'setup\ndown\nsetup\nup' ]]
}
expect_failure --version 1.2.4
printf 'corrupt' >> "$root/files/mimux-desktop-$suffix"
expect_failure --desktop
printf 'corrupt' >> "$root/files/$archive"
expect_failure

# A broken installer must put the previous executable and plugin back.
printf '#!/bin/sh\nexit 42\n' > "$root/core/mimux"
printf 'new runtime\n' > "$root/core/pwf-runtime/init.lua"
tar -C "$root/core" -czf "$root/files/$archive" .
(cd "$root/files" && sha256sum "$archive" > SHA256SUMS)
if "${install[@]}" --update; then exit 1; fi
cmp "$HOME/.local/bin/mimux" "$root/core/pwf"
[[ $(cat "$XDG_DATA_HOME/pwf/runtime/init.lua") == example ]]
[[ $(tail -n2 "$HOME/calls") == $'down\nup' ]]
