#!/bin/sh
# The program mimux-gui's copy checks run in its terminal: it shows a line to select, then copies a
# text to the clipboard and another to the primary selection (OSC 52) once for each trigger file
# the check creates, `<prefix>.1` and then `<prefix>.2`, waiting at most half a minute for each.
prefix=$1
printf 'copy-binding-text\n'
for round in 1 2; do
  waits=0
  while [ ! -e "$prefix.$round" ]; do
    [ "$waits" -lt 600 ] || exit 1
    waits=$((waits + 1))
    sleep 0.05
  done
  printf '\033]52;c;%s\a' "$(printf 'program-clipboard-%s' "$round" | base64)"
  printf '\033]52;p;%s\a' "$(printf 'program-primary-%s' "$round" | base64)"
done
exec sleep 600
