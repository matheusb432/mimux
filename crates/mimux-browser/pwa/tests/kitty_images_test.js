import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { Terminal } from "../../src/views/terminal/assets/xterm/xterm.js";

const source = readFileSync(
  new URL("../kitty-images.js", import.meta.url),
  "utf8",
);

function fixture() {
  const { MimuxKittyImages } = vm.runInNewContext(source + "\n;globalThis", {
    Blob,
    atob,
    createImageBitmap: async () => ({ width: 1, height: 1, close() {} }),
  });
  const terminal = new Terminal({ allowProposedApi: true });
  const images = new MimuxKittyImages();
  terminal.loadAddon(images);
  const write = (text) => new Promise((done) => terminal.write(text, done));
  return { terminal, images, write };
}

const command = (data) => "\x1b_G" + data + "\x1b\\";
const png =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
const upload =
  command("a=T,U=1,q=2,i=33554474,c=4,r=3,f=100,m=1;" + png.slice(0, 32)) +
  command("m=0;" + png.slice(32));
const cells = "\x1b[38;2;0;0;42m\u{10eeee}\u030d\u0305\u030e\u{10eeee}\x1b[0m";

test("a virtual placement survives a split upload and follows its placeholders without advancing the cursor", async () => {
  const { terminal, images, write } = fixture();
  try {
    await write(upload.slice(0, 56));
    // A fresh herdr-core paint resets terminal modes after transmitting cached images.
    await write(upload.slice(56) + "\x18\x1b[!p\x1b[H\x1b[2J" + cells);
    expect(terminal.buffer.active.cursorX).toBe(2);
    const row = terminal.buffer.active.getLine(0);
    const first = images.tile(row.getCell(0));
    expect(first).toMatchObject({
      row: 1,
      column: 0,
      image: { columns: 4, rows: 3 },
    });
    expect(images.tile(row.getCell(1), first)).toMatchObject({
      row: 1,
      column: 1,
    });
    await write(command("a=d,d=i,i=33554474"));
    expect(images.tile(row.getCell(0))).toBeUndefined();
    await write(command("a=p,U=1,i=33554474,c=3,r=2"));
    expect(images.tile(row.getCell(0))).toMatchObject({
      image: { columns: 3, rows: 2 },
    });
    await write(
      command("a=d,d=I,i=33554474") + command("a=p,U=1,i=33554474,c=3,r=2"),
    );
    expect(images.tile(row.getCell(0))).toBeUndefined();
  } finally {
    terminal.dispose();
  }
});

test("an interrupted upload cannot complete across a reset or a new transmission", async () => {
  const { terminal, images, write } = fixture();
  try {
    const [start, end] = upload.split("\\");
    for (const boundary of [
      "\x1bc",
      command("a=T,U=1,i=33554474,c=4,r=3,f=100,t=f;AAAA"),
    ]) {
      await write(start + "\\" + boundary + end + "\\" + "\r" + cells);
      expect(
        images.tile(terminal.buffer.active.getLine(0).getCell(0)),
      ).toBeUndefined();
    }
  } finally {
    terminal.dispose();
  }
});

test("a malformed placeholder or oversized PNG header leaves text rendering intact", async () => {
  const { terminal, images, write } = fixture();
  try {
    const badSize =
      atob(png).slice(0, 16) + "\xff\xff\xff\xff" + atob(png).slice(20);
    await write(
      command("a=T,U=1,i=33554474,c=4,r=3,f=100;" + btoa(badSize)) +
        cells +
        "\u{10eeee}\u0300ok",
    );
    const row = terminal.buffer.active.getLine(0);
    expect(images.tile(row.getCell(0))).toBeUndefined();
    expect(images.tile(row.getCell(2))).toBeUndefined();
    expect(row.translateToString(true).endsWith("ok")).toBe(true);
  } finally {
    terminal.dispose();
  }
});
