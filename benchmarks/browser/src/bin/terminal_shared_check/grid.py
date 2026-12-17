"""Draw the PTY grid and exercise automatic terminal replies and image output."""
import os
import select
import time
import tty

tty.setraw(0)
deadline = time.monotonic() + 90


def send(text):
    os.write(1, text.encode())


def draw(size, stage):
    cols, rows = size
    send(f"\033[2J\033[H{stage} {cols}x{rows}\033[{rows};{cols - 2}HEND\033[2;1H")


def query(size):
    # Watch through the second viewer's reply, even if the first has answered.
    send("\033[6n")
    until = time.monotonic() + 1
    replies = b""
    while time.monotonic() < until:
        if select.select([0], [], [], 0.05)[0]:
            replies += os.read(0, 1024)
        if os.get_terminal_size() != size:
            raise RuntimeError("cursor query changed the PTY size")
    if b"R" not in replies:
        raise RuntimeError("no cursor position reply")


def image():
    # Let the first half reach the repaint hold before completing the Kitty command.
    send("\033[3;1H\033_Ga=T,U=1,q=2,i=42,c=2,r=1,f=24,s=2,v=2;/wAA")
    time.sleep(0.05)
    send("/wAA/wAA/wAA\033\\")
    send("\033[38;2;0;0;42m\U0010eeee\u0305\u0305\U0010eeee\u0305\u030d\033[0m")
    send("\033[5;1Himage complete")


size = None
stage = "attached"
while time.monotonic() < deadline:
    current = os.get_terminal_size()
    if current != size:
        size = current
        draw(size, stage)
        if stage == "phone":
            image()
    if select.select([0], [], [], 0.02)[0]:
        key = os.read(0, 1024)
        if key in (b"w", b"p"):
            size = os.get_terminal_size()
            query(size)
            stage = "wide" if key == b"w" else "phone"
            draw(size, stage)
