#!/usr/bin/env bash
set -euo pipefail

fail() {
    printf 'mimux: %s\n' "$*" >&2
    exit 1
}

source_dir=
version=
desktop=false
update=false
while (($#)); do
    case "$1" in
        --from) source_dir=${2:?expected a directory or URL}; shift ;;
        --version) version=${2:?expected a version}; shift ;;
        --desktop) desktop=true ;;
        --update) update=true ;;
        --help|-h) echo "Usage: bash install.sh [--from DIRECTORY|URL] [--version X.Y.Z] [--desktop] [--update]"; exit ;;
        *) fail "unexpected argument: $1" ;;
    esac
    shift
done
[[ $(uname -s) == Linux ]] || fail "expected Linux"
arch=$(uname -m)
case "$arch" in x86_64|aarch64) ;; *) fail "unsupported architecture: $arch" ;; esac
target=$arch-unknown-linux-gnu
[[ -z $version || $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "expected version X.Y.Z"
bin=$HOME/.local/bin
data=${XDG_DATA_HOME:-$HOME/.local/share}/pwf
mkdir -p "$bin" "$data"
stage=$(mktemp -d "$bin/.mimux.XXXXXXXX")
runtime=
cleanup() {
    rm -rf -- "$stage"
    if [[ -n $runtime ]]; then rm -rf -- "$runtime"; fi
}
trap cleanup EXIT

case $source_dir in
    http://*)
        [[ $source_dir =~ ^http://(127[.]0[.]0[.]1|localhost)(:[0-9]+)?(/|$) ]] || fail "use HTTPS outside loopback" ;;
esac
api=https://api.github.com/repos/matheusb432/mimux/releases
token=${GITHUB_TOKEN:-}
unset GITHUB_TOKEN
download() {
    curl -q --globoff --fail --silent --show-error --location --max-time 600 --proto '=https,http' \
        --proto-redir '=https' --output "$stage/$1" "${@:2}"
}
github() {
    printf 'Authorization: Bearer %s\n' "$token" | download "$1" --header @- --header "Accept: $2" "$api/$3"
}
official=false
if [[ -z $source_dir ]]; then
    tag=latest
    [[ -z $version ]] || tag=tags/v$version
    if [[ -n $token ]]; then
        github release.json application/vnd.github+json "$tag"
    else
        official=true
        source_dir=https://github.com/matheusb432/mimux/releases/latest/download
        [[ -z $version ]] || source_dir=https://github.com/matheusb432/mimux/releases/download/v$version
    fi
fi
fetch() {
    local id
    case $source_dir in
        http://*|https://*) download "$1" "${source_dir%/}/$1" ;;
        '')
            id=$(python3 -I -c '
import json, sys
with open(sys.argv[1]) as release:
    ids = [a["id"] for a in json.load(release)["assets"] if a["name"] == sys.argv[2]]
if len(ids) != 1 or not isinstance(ids[0], int):
    sys.exit("missing or ambiguous release asset: " + sys.argv[2])
print(ids[0])
' "$stage/release.json" "$1")
            github "$1" application/octet-stream "assets/$id" ;;
        *) cp -- "$source_dir/$1" "$stage/$1" ;;
    esac
}

fetch SHA256SUMS
extract() {
    local prefix=$1 pattern hash file extra candidate name='' digest=''
    pattern="^${prefix}-([0-9]+[.][0-9]+[.][0-9]+)-${target}[.]tar[.]gz$"
    while read -r hash file extra || [[ -n $file ]]; do
        file=${file%$'\r'}
        file=${file#\*}
        [[ $file =~ $pattern ]] || continue
        candidate=${BASH_REMATCH[1]}
        [[ -z $version || $version == "$candidate" ]] || continue
        [[ -z $name && -z $extra && $hash =~ ^[[:xdigit:]]{64}$ ]] || fail "invalid or ambiguous checksum for $file"
        name=$file
        digest=$hash
    done < "$stage/SHA256SUMS"
    [[ -n $name ]] || fail "missing checksum for $prefix ${version:-release} ($target)"
    version=${name#"$prefix"-}
    version=${version%%-*}
    if $official; then source_dir=https://github.com/matheusb432/mimux/releases/download/v$version; fi
    fetch "$name"
    (cd "$stage" && printf '%s  %s\n' "$digest" "$name" | sha256sum -c -)
    mkdir "$stage/$prefix"
    tar --no-same-owner --no-same-permissions -xzf "$stage/$name" -C "$stage/$prefix"
}

extract mimux
files=(mimux mimux-server git-tools gtl pwf pwf-nvim pwf-mcp)
extension=false
if $desktop; then
    extract mimux-desktop
    files+=(mimux-gui mimux-pet)
    if [[ ${XDG_CURRENT_DESKTOP:-} == *GNOME* ]]; then
        command -v gnome-extensions >/dev/null || fail "install gnome-extensions first"
        [[ -f $stage/mimux-desktop/mimux-shell.zip ]] || fail "missing Mimux Shell"
        extension=true
    fi
fi
mkdir "$stage/bin" "$stage/backup"
for file in "${files[@]}"; do
    case $file in mimux-gui|mimux-pet) package=mimux-desktop ;; *) package=mimux ;; esac
    [[ -f $stage/$package/$file && ! -L $stage/$package/$file ]] || fail "missing executable: $file"
    [[ ! -d $bin/$file ]] || fail "directory in place of $bin/$file"
    if [[ -e $bin/$file || -L $bin/$file ]]; then ln -P "$bin/$file" "$stage/backup/$file"; fi
    install -m755 "$stage/$package/$file" "$stage/bin/$file"
done
[[ ! -f $data/runtime ]] || fail "file in place of pwf runtime"
runtime=$(mktemp -d "$data/.runtime.XXXXXXXX")
cp -R "$stage/mimux/pwf-runtime" "$runtime/new"
[[ -d $runtime/new && ! -L $runtime/new ]] || fail "missing pwf runtime"

rollback() {
    trap - ERR
    trap - EXIT
    echo "Installation failed. Restoring files from $stage and $runtime." >&2
    for file in "${changed[@]}"; do
        backup=$stage/backup/$file
        if [[ -e $backup || -L $backup ]]; then
            mv -fT "$backup" "$bin/$file"
        else
            rm -f "$bin/$file"
        fi
    done
    if [[ ! -e $runtime/new ]]; then mv -T "$data/runtime" "$runtime/new"; fi
    if [[ -e $runtime/old || -L $runtime/old ]]; then mv -T "$runtime/old" "$data/runtime"; fi
    cleanup
    if $update; then "$bin/mimux" up; fi
    exit 1
}
changed=()
if $update; then "$bin/mimux" down; fi
trap rollback ERR
for file in "${files[@]}"; do
    mv -fT "$stage/bin/$file" "$bin/$file"
    changed+=("$file")
done
if [[ -e $data/runtime || -L $data/runtime ]]; then mv -T "$data/runtime" "$runtime/old"; fi
mv -T "$runtime/new" "$data/runtime"
if $update; then
    "$bin/mimux" setup --non-interactive
else
    "$bin/mimux" setup
fi
trap - ERR
if $update; then
    "$bin/mimux" up
else
    echo "Start the server with: $bin/mimux up"
    if $desktop; then echo "Then open the terminal with: $bin/mimux-gui"; fi
    if [[ :$PATH: != *:"$bin":* ]]; then echo "Add $bin to PATH to use mimux by name."; fi
fi
if $extension; then
    gnome-extensions install --force "$stage/mimux-desktop/mimux-shell.zip"
    if ! $update; then
        echo "To dock the quake terminal, log out and back in, then run: gnome-extensions enable mimux-shell@mimux.github.io"
    fi
fi
