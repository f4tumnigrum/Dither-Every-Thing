import type { FrameHeader, FrameMessage } from "@dither/protocol";

/**
 * A frame ready to draw: straight-alpha sRGB pixels at the frame's own resolution. Frames that
 * hold palette indices keep them, with the palette, so the display can name every pixel's color
 * and change colors without the engine.
 */
export interface Picture {
  readonly header: FrameHeader;
  readonly width: number;
  readonly height: number;
  /** Composition pixels per picture pixel. */
  readonly scale: number;
  readonly rgba: Uint8ClampedArray<ArrayBuffer>;
  /** One palette index per pixel, for indexed and bitmap frames. */
  readonly indices: Uint8Array | null;
  /** `#rrggbb` per palette entry, for indexed and bitmap frames. */
  readonly palette: readonly string[] | null;
}

function hex(r: number, g: number, b: number): string {
  return `#${((1 << 24) | (r << 16) | (g << 8) | b).toString(16).slice(1)}`;
}

export function parseHex(color: string): readonly [number, number, number] {
  const value = Number.parseInt(color.slice(1, 7), 16);
  return [(value >> 16) & 255, (value >> 8) & 255, value & 255];
}

/** Colors `indices` through `bytes`, three per entry, into `rgba`. */
export function paintIndices(indices: Uint8Array, bytes: Uint8Array, rgba: Uint8ClampedArray): void {
  const entries = bytes.length / 3;
  for (let i = 0, o = 0; i < indices.length; i++, o += 4) {
    const k = indices[i] ?? 0;
    const at = (k < entries ? k : 0) * 3;
    rgba[o] = bytes[at] ?? 0;
    rgba[o + 1] = bytes[at + 1] ?? 0;
    rgba[o + 2] = bytes[at + 2] ?? 0;
    rgba[o + 3] = 255;
  }
}

/** The palette of a picture as bytes, three per entry. */
export function paletteBytes(palette: readonly string[]): Uint8Array {
  const bytes = new Uint8Array(palette.length * 3);
  palette.forEach((color, k) => {
    bytes.set(parseHex(color), k * 3);
  });
  return bytes;
}

/**
 * Decodes the pixel formats. Character grids, vectors and signals have no pixels of their own:
 * the app shows them through a conversion node instead, and gets null here.
 */
export function decodeFrame(frame: FrameMessage): Picture | null {
  const { header, payload } = frame;
  const [width, height] = header.size;
  const pixels = width * height;
  const base = { header, width, height, scale: Math.max(1, header.scale) };
  const format = header.format;
  switch (format.type) {
    case "indexed8": {
      const bytes = payload.subarray(0, format.colors * 3);
      const indices = payload.slice(format.colors * 3);
      const palette = Array.from({ length: format.colors }, (_, k) =>
        hex(bytes[k * 3] ?? 0, bytes[k * 3 + 1] ?? 0, bytes[k * 3 + 2] ?? 0),
      );
      const rgba = new Uint8ClampedArray(pixels * 4);
      paintIndices(indices, bytes, rgba);
      return { ...base, rgba, indices, palette };
    }
    case "bitmap1": {
      const indices = new Uint8Array(pixels);
      for (let y = 0; y < height; y++) {
        for (let x = 0; x < width; x++) {
          const byte = payload[y * format.stride + (x >> 3)] ?? 0;
          indices[y * width + x] = (byte >> (7 - (x & 7))) & 1;
        }
      }
      const palette = [...format.colors];
      const rgba = new Uint8ClampedArray(pixels * 4);
      paintIndices(indices, paletteBytes(palette), rgba);
      return { ...base, rgba, indices, palette };
    }
    case "gray8": {
      const rgba = new Uint8ClampedArray(pixels * 4);
      for (let i = 0, o = 0; i < pixels; i++, o += 4) {
        const v = payload[i] ?? 0;
        rgba[o] = v;
        rgba[o + 1] = v;
        rgba[o + 2] = v;
        rgba[o + 3] = 255;
      }
      return { ...base, rgba, indices: null, palette: null };
    }
    case "rgba8":
      return { ...base, rgba: new Uint8ClampedArray(payload), indices: null, palette: null };
    case "char_grid":
    case "vector":
    case "signal":
      return null;
  }
}

/** The color of picture pixel (`x`, `y`), as `[r, g, b]`. */
export function pixelAt(picture: Picture, x: number, y: number): readonly [number, number, number] {
  const o = (y * picture.width + x) * 4;
  return [picture.rgba[o] ?? 0, picture.rgba[o + 1] ?? 0, picture.rgba[o + 2] ?? 0];
}
