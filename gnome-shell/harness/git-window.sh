#!/usr/bin/env bash
# Runs the git window's scene inside the private GNOME Shell that session.sh starts, against an
# isolated mimux-server with two invented projects, after `gtl diff` opened a tab, whose diff window
# command a stand-in systemd-run records instead of starting.
#
#   git-window.sh BIN_DIR OUTPUT_DIR
#
# BIN_DIR holds mimux-dev, mimux-gui and git-tools. The pictures go into OUTPUT_DIR/scene, beside
# the server's log, the recorded diff window commands, and the window's output.
set -euo pipefail
bin=$1
out=$2
mkdir -p "$out"
root=$HOME/drive
mkdir -p "$root/bin" "$root/tmux"
for stub in systemctl tailscale; do
    printf '#!/bin/sh\nexit 0\n' >"$root/bin/$stub"
    chmod +x "$root/bin/$stub"
done
# Records the diff window's command line instead of starting it.
printf '#!/bin/sh\nprintf "%%s\\n" "$*" >>"%s"\n' "$out/diff-window-commands.txt" >"$root/bin/systemd-run"
chmod +x "$root/bin/systemd-run"
export PATH="$root/bin:$PATH"
export XDG_CONFIG_HOME=$HOME/.config XDG_DATA_HOME=$HOME/.local/share
export XDG_STATE_HOME=$HOME/.local/state XDG_CACHE_HOME=$HOME/.cache
export TMUX_TMPDIR=$root/tmux
mkdir -p "$XDG_CONFIG_HOME/mimux" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME"
export MIMUX_CONFIG=$XDG_CONFIG_HOME/mimux/config.toml
printf '[remote]\nname = "drive"\n' >"$MIMUX_CONFIG"
port=7791
export MIMUX_PORT=$port

make_repo() {
    local repo=$1 remote=$2
    git init -q --bare "$remote"
    git init -q -b main "$repo"
    cd "$repo"
    git config user.email drive@example.invalid
    git config user.name Drive
    git remote add origin "$remote"
    mkdir -p src docs
    cat >src/lib.rs <<'EOF'
//! Counts words.

pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

pub fn longest_word(text: &str) -> Option<&str> {
    text.split_whitespace().max_by_key(|word| word.len())
}
EOF
    printf '# Words\n\nCounts words in text.\n' >README.md
    git add . && git commit -qm "feat: count words"
    git push -q -u origin main
    cat >src/lib.rs <<'EOF'
//! Counts words and lines.

/// The number of words, split on whitespace.
pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The number of lines, counting a last line without a newline.
pub fn count_lines(text: &str) -> usize {
    text.lines().count()
}

pub fn longest_word(text: &str) -> Option<&str> {
    text.split_whitespace().max_by_key(|word| word.chars().count())
}
EOF
    # One line longer than the rows the git module streams, which copying reads in full, and a
    # tab-indented one ending in a combining accent, which selecting characters copies whole.
    printf '{"counts":[%s]}\n\tnote: cafe\xcc\x81\n' "$(seq -s, 1 600)" >src/counts.json
    git add src/counts.json && git commit -qam "feat: count lines"
    printf 'Usage notes.\n' >docs/usage.md
    git add docs && git commit -qm "docs: add usage notes"
    printf '# Words\n\nCounts words and lines in text.\n' >README.md
    cd - >/dev/null
}

make_repo "$root/words" "$root/words.git"
make_repo "$root/tally" "$root/tally.git"
git -C "$root/tally" push -q

"$bin/mimux-dev" --port "$port" >"$out/server.log" 2>&1 &
server=$!
trap 'kill $server 2>/dev/null || true' EXIT
added=
for _ in $(seq 1 300); do
    if "$bin/git-tools" project add "{\"project_id\":\"WRD\",\"title\":\"words\",\"source\":{\"kind\":\"directory\",\"path\":\"$root/words\"}}" >/dev/null 2>&1; then
        added=1
        break
    fi
    sleep 0.2
done
[[ -n $added ]] || { echo "the git module never answered" >&2; exit 1; }
"$bin/git-tools" project add "{\"project_id\":\"TAL\",\"title\":\"tally\",\"source\":{\"kind\":\"directory\",\"path\":\"$root/tally\"}}" >/dev/null

(cd "$root/words" && "$bin/git-tools" diff >"$out/diff.out" 2>&1) || true
grep -q -- "--port $port git" "$out/diff-window-commands.txt" \
    || { echo "gtl diff did not ask for the git window" >&2; exit 1; }
"$bin/mimux-gui" --port "$port" git --scene "$out/scene" >"$out/scene.out" 2>&1
