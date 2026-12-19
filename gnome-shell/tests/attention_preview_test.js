import { expect, test } from "bun:test";

import {
  previewContent,
  previewPlacement,
} from "../mimux-shell@mimux.github.io/policy/attention-preview.js";

test("a multiline request wraps as one paragraph without losing command spacing", () => {
  const content = previewContent({
    session: "atlas",
    host: "forge",
    kind: "permission",
    detail: "echo 'a  b'\r\n&&\nmake",
  });
  expect(content.place).toBe("atlas on forge");
  expect(content.ask).toBe("Asks to run echo 'a  b' && make");
});

test("the preview centers below the indicator on its monitor", () => {
  const placement = previewPlacement({
    button: { x: 400, y: 120, width: 40, height: 32 },
    monitor: { x: 0, width: 1280 },
    naturalWidth: 360,
    scale: 1,
  });
  expect(placement).toEqual({ x: 240, y: 160, width: 360 });
});

test("the preview stays inside either edge of an offset monitor at double scale", () => {
  const place = (x) =>
    previewPlacement({
      button: { x, y: 0, width: 80, height: 64 },
      monitor: { x: 1280, width: 1920 },
      naturalWidth: 720,
      scale: 2,
    });
  expect(place(1280).x).toBe(1296);
  expect(place(3120).x).toBe(2464);
});

test("a narrow monitor constrains the preview even with a large font", () => {
  const placement = previewPlacement({
    button: { x: 250, y: 0, width: 40, height: 32 },
    monitor: { x: 0, width: 640 },
    naturalWidth: 800,
    scale: 1,
  });
  expect(placement).toEqual({ x: 8, y: 40, width: 624 });
});
