#!/bin/sh
# The program mimux-gui's scroll checks run in its terminal: it turns on the terminal's pointer
# motion and wheel reports, asks for its cell size, and appends what the terminal sends to the
# file `$1`, for at most two minutes.
stty raw -echo
printf '\033[?1003h\033[?1006h\033[16t'
exec timeout 120 cat >>"$1"
