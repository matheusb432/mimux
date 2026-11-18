#!/bin/sh
# Stands in for ssh: runs the remote command on this host, in the home directory that the file
# named after the host alias in $SSH_STUB_HOMES holds. An alias without that file is unreachable.
while [ $# -gt 0 ]; do
  case $1 in
    -o | -p | -l | -i) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
host=$1
shift
if [ ! -f "$SSH_STUB_HOMES/$host" ]; then
  echo "ssh: connect to host $host port 22: Connection refused" >&2
  exit 255
fi
home=$(cat "$SSH_STUB_HOMES/$host")
cd "$home" || exit 255
HOME=$home exec sh -c "$*"
