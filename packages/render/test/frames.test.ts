import type { FrameHeader, FrameMessage } from "@dither/protocol";
import { expect, test } from "vitest";
import { decodeFrame, pixelAt } from "../src/frames";

function header(format: FrameHeader["format"], size: [number, number], scale = 1): FrameHeader {
  return {
    view: 1,
    generation: 1,
    rev: 1,
    time: [0, 1],
    target: { node: "n", port: "p" },
    format,
    size,
    scale,
    partial: false,
    approximate: false,
    timings: [],
  };
}

function frame(format: FrameHeader["format"], size: [number, number], payload: number[], scale = 1): FrameMessage {
  return { kind: "frame", header: header(format, size, scale), payload: new Uint8Array(payload) };
}

test("indexed frames keep their indices and palette and color every pixel", () => {
  const picture = decodeFrame(frame({ type: "indexed8", colors: 2 }, [3, 1], [0, 0, 0, 255, 128, 0, 1, 0, 1], 4));
  expect(picture?.palette).toEqual(["#000000", "#ff8000"]);
  expect([...(picture?.indices ?? [])]).toEqual([1, 0, 1]);
  expect(picture?.scale).toBe(4);
  expect(picture === null ? null : pixelAt(picture, 0, 0)).toEqual([255, 128, 0]);
  expect(picture === null ? null : pixelAt(picture, 1, 0)).toEqual([0, 0, 0]);
});

test("bitmaps read most significant bit first, row by row with their stride", () => {
  const picture = decodeFrame(
    frame(
      { type: "bitmap1", colors: ["#ffffff", "#000000"], stride: 2 },
      [10, 2],
      [0b1010_0000, 0b0100_0000, 0, 0b1000_0000],
    ),
  );
  expect([...(picture?.indices ?? [])]).toEqual([1, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]);
  expect(picture === null ? null : pixelAt(picture, 0, 0)).toEqual([0, 0, 0]);
  expect(picture === null ? null : pixelAt(picture, 1, 0)).toEqual([255, 255, 255]);
});

test("gray frames become opaque gray pixels and rgba frames pass through", () => {
  const gray = decodeFrame(frame({ type: "gray8" }, [2, 1], [0, 200]));
  expect([...(gray?.rgba ?? [])]).toEqual([0, 0, 0, 255, 200, 200, 200, 255]);
  expect(gray?.indices).toBeNull();
  const rgba = decodeFrame(frame({ type: "rgba8" }, [1, 1], [1, 2, 3, 4]));
  expect([...(rgba?.rgba ?? [])]).toEqual([1, 2, 3, 4]);
});

test("formats without pixels decode to nothing", () => {
  expect(decodeFrame(frame({ type: "signal", value: { scalar: 1 } }, [0, 0], []))).toBeNull();
});
