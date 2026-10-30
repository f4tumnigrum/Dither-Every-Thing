import { expect, test } from "vitest";
import {
  blobMessage,
  EVENTS,
  FRAME_FORMATS,
  frameMessage,
  isEvent,
  isId,
  isMethod,
  MAX_BLOB_BYTES,
  METHODS,
  payloadBytes,
  PROTOCOL,
  requestProblem,
  type FrameFormat,
  type FrameHeader,
} from "../src/index";

test("the generated constants", () => {
  expect(PROTOCOL).toBe(2);
  expect(METHODS).toContain("doc/patch");
  expect(METHODS).not.toContain("view/render");
  expect(EVENTS).toEqual(["view/frame", "view/failed", "engine/log"]);
  expect(FRAME_FORMATS).toContain("char_grid");
  expect(MAX_BLOB_BYTES).toBeGreaterThan(64 * 1024 * 1024);
});

test("ids are u32 integers", () => {
  expect(isId(0)).toBe(true);
  expect(isId(0xffff_ffff)).toBe(true);
  expect(isId(-1)).toBe(false);
  expect(isId(1.5)).toBe(false);
  expect(isId(2 ** 32)).toBe(false);
  expect(isId("1")).toBe(false);
});

test("methods and events are named", () => {
  expect(isMethod("view/open")).toBe(true);
  expect(isMethod("view/render")).toBe(false);
  expect(isEvent("view/failed")).toBe(true);
  expect(isEvent("view/open")).toBe(false);
});

test("request envelopes", () => {
  expect(requestProblem({ id: 1, method: "cache/stats" })).toBeNull();
  expect(requestProblem({ id: 1, method: "doc/patch", params: { rev: 1, ops: [] } })).toBeNull();
  expect(requestProblem({ id: 1, method: "cache/stats", params: null })).toBeNull();
  expect(requestProblem({ method: "cache/stats" })?.code).toBe("bad_message");
  expect(requestProblem({ id: 1 })?.code).toBe("bad_message");
  expect(requestProblem({ id: 1, method: "nope" })?.code).toBe("unknown_method");
  expect(requestProblem({ id: 1, method: "doc/set", params: "x" })?.code).toBe("bad_params");
  expect(requestProblem({ id: 1, method: "doc/set", other: 1 })?.code).toBe("bad_message");
  expect(requestProblem([1])?.code).toBe("bad_message");
});

test("blobs carry an asset id and an ArrayBuffer under the limit", () => {
  const bytes = new ArrayBuffer(4);
  expect(blobMessage({ kind: "blob", id: "photo", bytes })).toEqual({ kind: "blob", id: "photo", bytes });
  expect(blobMessage({ kind: "blob", id: "photo", bytes: new Uint8Array(4) })).toBeNull();
  expect(blobMessage({ kind: "blob", id: "", bytes })).toBeNull();
  expect(blobMessage({ kind: "blob", id: 3, bytes })).toBeNull();
  expect(blobMessage({ kind: "frame" })).toBeNull();
});

test("payload sizes follow the format", () => {
  expect(payloadBytes({ type: "indexed8", colors: 4 }, [3, 2])).toBe(12 + 6);
  expect(payloadBytes({ type: "indexed8", colors: 0 }, [3, 2])).toBeNull();
  expect(payloadBytes({ type: "bitmap1", colors: ["#000000", "#ffffff"], stride: 2 }, [10, 3])).toBe(6);
  expect(payloadBytes({ type: "bitmap1", colors: ["#000000", "#ffffff"], stride: 1 }, [10, 3])).toBeNull();
  expect(payloadBytes({ type: "gray8" }, [3, 2])).toBe(6);
  expect(payloadBytes({ type: "rgba8" }, [3, 2])).toBe(24);
  expect(payloadBytes({ type: "char_grid", atlas: "0", cell: [8, 16] }, [3, 2])).toBe(72);
  const vector: FrameFormat = { type: "vector", width: 1, height: 1, paths: 2, path_points: 5, points: 1, layers: [] };
  expect(payloadBytes(vector, [1, 1])).toBe(2 * 16 + 5 * 8 + 16);
  expect(payloadBytes({ type: "signal", value: { scalar: 1 } }, [0, 0])).toBe(0);
});

test("frames must hold the payload their header describes", () => {
  const header: FrameHeader = {
    view: 1,
    generation: 2,
    rev: 3,
    time: [0, 1],
    target: { node: "d", port: "indexed" },
    format: { type: "indexed8", colors: 2 },
    size: [3, 2],
    scale: 1,
    partial: false,
    approximate: false,
    timings: [],
  };
  const frame = { kind: "frame", header, payload: new Uint8Array(6 + 6) };
  expect(frameMessage(frame)).toEqual(frame);
  expect(frameMessage({ ...frame, payload: new Uint8Array(11) })).toBeNull();
  expect(frameMessage({ ...frame, payload: new ArrayBuffer(12) })).toBeNull();
  expect(frameMessage({ ...frame, header: { ...header, size: [1.5, 2] } })).toBeNull();
  expect(frameMessage({ ...frame, header: { ...header, partial: "no" } })).toBeNull();
  expect(frameMessage({ kind: "blob" })).toBeNull();
});
