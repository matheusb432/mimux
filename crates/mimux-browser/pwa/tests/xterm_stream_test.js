import { expect, test } from "bun:test";
import { Terminal } from "../../src/views/terminal/assets/xterm/xterm.js";

test("a resize parses earlier bytes at the old width and distinguishes replies from typing", async () => {
  const terminal = new Terminal({ cols: 12, rows: 4 });
  try {
    const events = [];
    terminal._core.coreService.onUserInput(() => events.push("user"));
    terminal.onData((data) => events.push(data));
    terminal.write("\x1b[1;10H\x1b[6n");
    terminal.resize(6, 4);
    expect(events).toEqual(["\x1b[1;10R"]);
    terminal.input("x", true);
    await new Promise((done) => terminal.write("\x1b[1;10H\x1b[6n", done));
    expect(events).toEqual(["\x1b[1;10R", "user", "x", "\x1b[1;6R"]);
  } finally {
    terminal.dispose();
  }
});
