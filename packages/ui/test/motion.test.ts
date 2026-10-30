import { describe, expect, test } from "vitest";
import { ApngWriter } from "../src/studio/motion/apng";
import { GifWriter, lzw } from "../src/studio/motion/gif";
import { framesIn, rational, sameTime, timeOf, wrap } from "../src/studio/motion/time";

/** Undoes `lzw`: the codes out of their sub-blocks, then the table built back up as a decoder does. */
function unlzw(blocks: readonly number[], minCodeSize: number): number[] {
  const bytes: number[] = [];
  for (let at = 0; (blocks[at] ?? 0) > 0; at += (blocks[at] ?? 0) + 1) {
    bytes.push(...blocks.slice(at + 1, at + 1 + (blocks[at] ?? 0)));
  }
  const clear = 1 << minCodeSize;
  const end = clear + 1;
  let size = minCodeSize + 1;
  let table: number[][] = [];
  const reset = (): void => {
    table = Array.from({ length: end + 1 }, (_, k) => [k]);
    size = minCodeSize + 1;
  };
  reset();
  const out: number[] = [];
  let previous: number[] | null = null;
  let buffer = 0;
  let filled = 0;
  let at = 0;
  for (;;) {
    while (filled < size && at < bytes.length) {
      buffer |= (bytes[at++] ?? 0) << filled;
      filled += 8;
    }
    if (filled < size) {
      break;
    }
    const code = buffer & ((1 << size) - 1);
    buffer >>>= size;
    filled -= size;
    if (code === clear) {
      reset();
      previous = null;
      continue;
    }
    if (code === end) {
      break;
    }
    const entry: number[] = table[code] ?? (previous === null ? [] : [...previous, previous[0] ?? 0]);
    out.push(...entry);
    if (previous !== null && table.length < 4096) {
      table.push([...previous, entry[0] ?? 0]);
    }
    if (table.length === 1 << size && size < 12) {
      size++;
    }
    previous = entry;
  }
  return out;
}

async function bytesOf(blob: Blob): Promise<Uint8Array> {
  return new Uint8Array(await blob.arrayBuffer());
}

function inflate(data: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([data.slice()]).stream().pipeThrough(new DecompressionStream("deflate"));
  return new Response(stream).arrayBuffer().then((buffer) => new Uint8Array(buffer));
}

describe("time", () => {
  test("frames start at whole steps of the rate, kept reduced", () => {
    expect(timeOf(3, [30, 1])).toEqual([1, 10]);
    expect(timeOf(0, [24000, 1001])).toEqual([0, 1]);
    expect(rational(4, -6)).toEqual([-2, 3]);
    expect(framesIn([2, 5], [10, 1])).toBe(4);
    expect(framesIn([0, 1], [30, 1])).toBe(1);
    expect(sameTime([1, 2], [2, 4])).toBe(true);
    expect(wrap(-1, 4)).toBe(3);
    expect(wrap(9, 4)).toBe(1);
  });
});

describe("the GIF writer", () => {
  test("codes come back as they went, through table resets", () => {
    const noise = Array.from({ length: 20000 }, (_, k) => (k * 7919 + (k >> 3)) % 16);
    for (const [indices, minCodeSize] of [
      [[0, 1, 0, 1, 1, 1, 0, 0], 2],
      [noise, 4],
      [Array.from({ length: 5000 }, () => 3), 2],
      [[], 2],
    ] as const) {
      expect(unlzw(lzw(indices, minCodeSize), minCodeSize)).toEqual([...indices]);
    }
  });

  test("frames share the global palette or bring their own, and the delays keep time", async () => {
    const writer = new GifWriter(3, 2, ["#000000", "#ffffff"]);
    writer.add([0, 1, 0, 1, 0, 1], ["#000000", "#ffffff"], 1 / 30);
    writer.add([1, 1, 1, 0, 0, 2], ["#ff0000", "#00ff00", "#0000ff"], 1 / 30);
    writer.add([0, 0, 0, 0, 0, 0], ["#000000", "#ffffff"], 1 / 30);
    const gif = await bytesOf(writer.finish());
    expect(String.fromCharCode(...gif.subarray(0, 6))).toBe("GIF89a");
    expect(gif.at(-1)).toBe(0x3b);
    const view = new DataView(gif.buffer);
    expect(view.getUint16(6, true)).toBe(3);
    // Global table of two colors.
    expect((gif[10] ?? 0) & 0x87).toBe(0x80);
    const delays: number[] = [];
    const frames: { local: boolean; indices: number[] }[] = [];
    let at = 13 + 6 + 19;
    while (gif[at] !== 0x3b) {
      if (gif[at] === 0x21 && gif[at + 1] === 0xf9) {
        delays.push(view.getUint16(at + 4, true));
        at += 8;
      } else if (gif[at] === 0x2c) {
        const packed = gif[at + 9] ?? 0;
        const local = (packed & 0x80) !== 0;
        at += 10 + (local ? 3 << ((packed & 7) + 1) : 0);
        const minCodeSize = gif[at] ?? 2;
        at++;
        const start = at;
        while ((gif[at] ?? 0) > 0) {
          at += (gif[at] ?? 0) + 1;
        }
        at++;
        frames.push({ local, indices: unlzw([...gif.subarray(start, at)], minCodeSize) });
      } else {
        throw new Error(`unexpected byte ${String(gif[at])} at ${String(at)}`);
      }
    }
    expect(frames.map((frame) => frame.local)).toEqual([false, true, false]);
    expect(frames.map((frame) => frame.indices)).toEqual([
      [0, 1, 0, 1, 0, 1],
      [1, 1, 1, 0, 0, 2],
      [0, 0, 0, 0, 0, 0],
    ]);
    // A thirtieth of a second is 3⅓ hundredths; rounded with what is owed carried, three make ten.
    expect(delays).toEqual([3, 4, 3]);
  });
});

describe("the APNG writer", () => {
  test("writes the animation chunks in order, and frames that inflate back to their pixels", async () => {
    const width = 3;
    const height = 2;
    const frames = [0, 1, 2].map((n) =>
      Uint8ClampedArray.from({ length: width * height * 4 }, (_, k) => (k % 4 === 3 ? 255 : (k * 37 + n * 50) % 256)),
    );
    const writer = new ApngWriter(width, height, frames.length);
    for (const frame of frames) {
      await writer.add(frame, 0.1);
    }
    const png = await bytesOf(writer.finish());
    expect([...png.subarray(0, 8)]).toEqual([137, 80, 78, 71, 13, 10, 26, 10]);
    const view = new DataView(png.buffer);
    const chunks: { type: string; data: Uint8Array }[] = [];
    for (let at = 8; at < png.length;) {
      const length = view.getUint32(at);
      chunks.push({
        type: String.fromCharCode(...png.subarray(at + 4, at + 8)),
        data: png.subarray(at + 8, at + 8 + length),
      });
      at += 12 + length;
    }
    expect(chunks.map((c) => c.type)).toEqual(["IHDR", "acTL", "fcTL", "IDAT", "fcTL", "fdAT", "fcTL", "fdAT", "IEND"]);
    const inflated = await Promise.all(
      chunks
        .filter((c) => c.type === "IDAT" || c.type === "fdAT")
        .map((c) => inflate(c.type === "IDAT" ? c.data : c.data.subarray(4))),
    );
    const pixels = inflated.map((raw) => {
      const out: number[] = [];
      let previous = new Array<number>(width * 3).fill(0);
      for (let y = 0; y < height; y++) {
        const filter = raw[y * (width * 3 + 1)] ?? 0;
        const row: number[] = [];
        for (let i = 0; i < width * 3; i++) {
          const residue = raw[y * (width * 3 + 1) + 1 + i] ?? 0;
          const left = i >= 3 ? (row[i - 3] ?? 0) : 0;
          const up = previous[i] ?? 0;
          const corner = i >= 3 ? (previous[i - 3] ?? 0) : 0;
          const p = left + up - corner;
          const paeth =
            Math.abs(p - left) <= Math.abs(p - up) && Math.abs(p - left) <= Math.abs(p - corner)
              ? left
              : Math.abs(p - up) <= Math.abs(p - corner)
                ? up
                : corner;
          const predicted = [0, left, up, 0, paeth][filter] ?? 0;
          row.push((residue + predicted) & 0xff);
        }
        out.push(...row);
        previous = row;
      }
      return out;
    });
    expect(pixels).toEqual(frames.map((frame) => [...frame].filter((_, k) => k % 4 !== 3)));
    const sequence = chunks
      .filter((c) => c.type === "fcTL" || c.type === "fdAT")
      .map((c) => new DataView(c.data.buffer, c.data.byteOffset).getUint32(0));
    expect(sequence).toEqual([0, 1, 2, 3, 4]);
  });
});
