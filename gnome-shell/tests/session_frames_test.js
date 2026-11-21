import { expect, test } from "bun:test";

import { FrameRecord } from "../harness/mimux-session@mimux.github.io/frames.js";

test("commits that one paint shows count as one frame at the first commit", () => {
  const record = new FrameRecord();
  expect(record.damaged(100)).toBe(true);
  expect(record.damaged(105)).toBe(false);
  expect(record.painted()).toBe(100);
  expect(record.painted()).toBe(0);
  expect(record.damaged(120)).toBe(true);
  expect(record.painted()).toBe(120);
  expect(record.count(0, 1000)).toBe(2);
});

test("the next frame is the first at or after the given time", () => {
  const record = new FrameRecord();
  expect(record.since(0)).toBe(0);
  for (const frameUs of [100, 200, 300]) {
    record.damaged(frameUs);
    record.painted();
  }
  expect(record.since(50)).toBe(100);
  expect(record.since(200)).toBe(200);
  expect(record.since(201)).toBe(300);
  expect(record.since(301)).toBe(0);
});

test("counts include both ends of the window", () => {
  const record = new FrameRecord();
  for (const frameUs of [100, 200, 300, 400]) {
    record.damaged(frameUs);
    record.painted();
  }
  expect(record.count(200, 300)).toBe(2);
  expect(record.count(201, 299)).toBe(0);
});

test("a full record drops its oldest half", () => {
  const record = new FrameRecord(4);
  for (const frameUs of [1, 2, 3, 4, 5]) {
    record.damaged(frameUs);
    record.painted();
  }
  expect(record.count(0, 10)).toBe(3);
  expect(record.since(0)).toBe(3);
});
