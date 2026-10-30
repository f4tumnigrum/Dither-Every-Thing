import { parseHex } from "@dither/render";
import { bayerOrder, bayerRank, familyOf, kernelOf } from "./algorithms";
import { luminance } from "./biography";

/**
 * Specimens: a ramp of ink from full to none, dithered here in the browser the way each method
 * would, so a menu of methods reads as a sheet of their textures. They are illustrations, worked
 * from the same kernels and matrices as the engine but not by it.
 */

function fract(value: number): number {
  return value - Math.floor(value);
}

function hash(x: number, y: number): number {
  let h = (Math.imul(x, 0x27d4eb2d) ^ Math.imul(y, 0x165667b1)) >>> 0;
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b) >>> 0;
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35) >>> 0;
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
}

/** A clustered-dot matrix of `size`: the cell's pixels ranked by `metric`, centre first. */
function clustered(size: number, metric: (u: number, v: number) => number): Float32Array {
  const cells = Array.from({ length: size * size }, (_, k) => {
    const u = ((k % size) + 0.5) / size - 0.5;
    const v = (Math.floor(k / size) + 0.5) / size - 0.5;
    return { k, m: metric(u, v) };
  }).sort((a, b) => a.m - b.m || a.k - b.k);
  const ranks = new Float32Array(size * size);
  cells.forEach((cell, rank) => {
    ranks[cell.k] = (rank + 0.5) / (size * size);
  });
  return ranks;
}

type Threshold = (x: number, y: number) => number;

function tiled(size: number, ranks: Float32Array): Threshold {
  return (x, y) => ranks[(y % size) * size + (x % size)] ?? 0.5;
}

/** The threshold map of an ordered or noise method, 0 to 1 per pixel, or null for the others. */
function thresholdOf(algorithm: string): Threshold | null {
  const order = bayerOrder(algorithm);
  if (order !== null) {
    const of = 1 << (2 * order);
    return (x, y) => (bayerRank(order, x, y) + 0.5) / of;
  }
  switch (algorithm) {
    case "dot-round":
      return tiled(
        6,
        clustered(6, (u, v) => u * u + v * v),
      );
    case "dot-diamond":
      return tiled(
        6,
        clustered(6, (u, v) => Math.abs(u) + Math.abs(v)),
      );
    case "dot-square":
      return tiled(
        6,
        clustered(6, (u, v) => Math.max(Math.abs(u), Math.abs(v))),
      );
    case "dot-line":
      return tiled(
        4,
        clustered(4, (_u, v) => Math.abs(v)),
      );
    case "line-screen":
      return (x, y) => Math.abs(fract((x + y) / 5) - 0.5) * 2;
    case "yliluoma-1":
    case "yliluoma-2":
    case "knoll":
      return (x, y) => (bayerRank(3, x, y) + 0.5) / 64;
    case "white-noise":
      return hash;
    case "tpdf":
      return (x, y) => (hash(x, y) + hash(x + 911, y + 317)) / 2;
    case "ign":
      return (x, y) => fract(52.9829189 * fract(0.06711056 * x + 0.00583715 * y));
    case "r2":
      return (x, y) => fract(0.7548776662 * x + 0.56984029 * y);
    case "blue-noise":
    case "stbn":
      // White noise with its low frequencies taken out, ranked back to a flat spread.
      return (x, y) => {
        const high =
          4 * hash(x, y) -
          hash(x - 1, y) -
          hash(x + 1, y) -
          hash(x, y - 1) -
          hash(x, y + 1) +
          0.25 * hash(x + 2, y + 2);
        return Math.min(1, Math.max(0, high / 5 + 0.5));
      };
    default:
      return null;
  }
}

/** Ink coverage (0 to 1) per pixel of a ramp `width` × `height`, as `algorithm` lays it down. */
export function specimen(algorithm: string, width: number, height: number): Uint8Array {
  const on = new Uint8Array(width * height);
  const tone = (x: number): number => 1 - x / Math.max(1, width - 1);
  const threshold = thresholdOf(algorithm);
  if (threshold !== null) {
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        on[y * width + x] = tone(x) > threshold(x, y) ? 1 : 0;
      }
    }
    return on;
  }
  const family = familyOf(algorithm);
  if (family === "threshold") {
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        on[y * width + x] = tone(x) > 0.5 ? 1 : 0;
      }
    }
    return on;
  }
  const kernel = kernelOf(algorithm) ?? kernelOf("floyd-steinberg");
  const taps = kernel?.taps ?? [];
  const divisor = kernel?.divisor ?? 1;
  const value = Float32Array.from({ length: width * height }, (_, k) => tone(k % width));
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const k = y * width + x;
      const old = value[k] ?? 0;
      const ink = old > 0.5 ? 1 : 0;
      on[k] = ink;
      const error = old - ink;
      for (const tap of taps) {
        const tx = x + tap.dx;
        const ty = y + tap.dy;
        if (tx >= 0 && tx < width && ty < height) {
          const t = ty * width + tx;
          value[t] = (value[t] ?? 0) + (error * tap.weight) / divisor;
        }
      }
    }
  }
  return on;
}

const masks = new Map<string, string>();

/** A specimen as a data URL of white ink on nothing, to use as a CSS mask in any color. */
export function specimenMask(algorithm: string, width: number, height: number): string | null {
  const key = `${algorithm}:${String(width)}x${String(height)}`;
  const known = masks.get(key);
  if (known !== undefined) {
    return known;
  }
  if (typeof document === "undefined") {
    return null;
  }
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const g = canvas.getContext("2d");
  if (g === null) {
    return null;
  }
  const image = g.createImageData(width, height);
  specimen(algorithm, width, height).forEach((ink, k) => {
    image.data[k * 4] = 255;
    image.data[k * 4 + 1] = 255;
    image.data[k * 4 + 2] = 255;
    image.data[k * 4 + 3] = ink * 255;
  });
  g.putImageData(image, 0, 0);
  const url = canvas.toDataURL("image/png");
  masks.set(key, url);
  return url;
}

const materials = new Map<string, string>();

/**
 * A palette as a material: a ramp from its darkest color to its lightest, ordered-dithered
 * through the colors in between, so each palette shows its own grain.
 */
export function materialSwatch(colors: readonly string[], width: number, height: number): string | null {
  const key = `${colors.join(",")}:${String(width)}x${String(height)}`;
  const known = materials.get(key);
  if (known !== undefined) {
    return known;
  }
  if (typeof document === "undefined" || colors.length === 0) {
    return null;
  }
  const sorted = colors.map((color) => parseHex(color)).sort((a, b) => luminance(a) - luminance(b));
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const g = canvas.getContext("2d");
  if (g === null) {
    return null;
  }
  const image = g.createImageData(width, height);
  const last = sorted.length - 1;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const p = (x / Math.max(1, width - 1)) * last;
      const low = Math.floor(p);
      const pick = p - low > (bayerRank(2, x, y) + 0.5) / 16 ? Math.min(last, low + 1) : low;
      const [r, gr, b] = sorted[pick] ?? [0, 0, 0];
      const o = (y * width + x) * 4;
      image.data[o] = r;
      image.data[o + 1] = gr;
      image.data[o + 2] = b;
      image.data[o + 3] = 255;
    }
  }
  g.putImageData(image, 0, 0);
  const url = canvas.toDataURL("image/png");
  materials.set(key, url);
  return url;
}
