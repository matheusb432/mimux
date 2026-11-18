#!/bin/sh
# Stands in for rsync: copies the source folder's contents to HOST:PATH, the last two arguments,
# below the home directory that ssh-stub.sh maps HOST to.
for argument; do
  source=$destination
  destination=$argument
done
host=${destination%%:*}
path=${destination#*:}
if [ ! -f "$SSH_STUB_HOMES/$host" ]; then
  echo "ssh: connect to host $host port 22: Connection refused" >&2
  exit 255
fi
target="$(cat "$SSH_STUB_HOMES/$host")/$path"
mkdir -p "$target" && cp -R "${source}." "$target"
