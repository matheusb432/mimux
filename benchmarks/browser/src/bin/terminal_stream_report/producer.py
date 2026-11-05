import os
import select
import shutil
import sys
import time
import tty

tty.setraw(0)
busy = sys.argv[1] == "busy"
os.write(1, b"\x1b[?1049h\x1b[2J\x1b[Hfixture ready")
pending = b""
deadline = time.monotonic() + 300
counter = 0
# A busy session holds a command's response on screen briefly, so its reader can observe it.
quiet_until = 0


def redraw(sequence, iteration):
    columns, rows = shutil.get_terminal_size()
    width = max(1, min(columns - 1, 100))
    lines = [f"\x1b[{row + 1};1H\x1b[2K\x1b[3{(row + iteration) % 7}m" +
             (f"task {row:02} step {iteration:04} " + "abcdefghij" * 10)[:width]
             for row in range(min(rows, 24))]
    return ("".join(lines) + f"\x1b[0m\x1b[1;1H\x1b[2K{sequence}").encode()


while time.monotonic() < deadline:
    ready, _, _ = select.select([0], [], [], 0.05 if busy else 1)
    if ready:
        data = os.read(0, 65536)
        if not data:
            break
        pending += data
        if len(pending) > 65536:
            raise RuntimeError("fixture input limit exceeded")
        while b"\n" in pending:
            command, pending = pending.split(b"\n", 1)
            if not command:
                continue
            sequence = command[1:].decode("ascii")
            if command.startswith(b"B"):
                for iteration in range(128):
                    os.write(1, redraw("working", iteration))
            os.write(1, redraw(f"ready {sequence}", 128))
            quiet_until = time.monotonic() + 2
    elif busy and time.monotonic() >= quiet_until:
        counter += 1
        os.write(1, redraw("fixture ready", counter))
