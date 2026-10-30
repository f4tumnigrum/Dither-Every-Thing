import { parseHex, type Picture } from "@dither/render";
import { bayerOrder, bayerRank, familyOf, kernelOf, type Family, type Kernel } from "./algorithms";

export type Rgb = readonly [number, number, number];
export type Space = "srgb" | "linear" | "oklab";

function linear(v: number): number {
  const c = v / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function oklab([r, g, b]: Rgb): Rgb {
  const [lr, lg, lb] = [linear(r), linear(g), linear(b)];
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

/** The coordinates a color is compared in. */
export function coordinates(color: Rgb, space: Space): Rgb {
  switch (space) {
    case "srgb":
      return [color[0] / 255, color[1] / 255, color[2] / 255];
    case "linear":
      return [linear(color[0]), linear(color[1]), linear(color[2])];
    case "oklab":
      return oklab(color);
  }
}

/** Relative luminance, 0 to 1. */
export function luminance([r, g, b]: Rgb): number {
  return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
}

export function hexOf([r, g, b]: Rgb): string {
  return `#${((1 << 24) | (Math.round(r) << 16) | (Math.round(g) << 8) | Math.round(b)).toString(16).slice(1)}`;
}

/** The palette entry closest to `color`. */
export function nearest(palette: readonly string[], color: Rgb, space: Space): number {
  const target = coordinates(color, space);
  let best = 0;
  let distance = Infinity;
  palette.forEach((entry, k) => {
    const c = coordinates(parseHex(entry), space);
    const d = (c[0] - target[0]) ** 2 + (c[1] - target[1]) ** 2 + (c[2] - target[2]) ** 2;
    if (d < distance) {
      distance = d;
      best = k;
    }
  });
  return best;
}

/** The mean color of `picture` over composition rectangle [x0, x1) × [y0, y1). */
export function meanColor(picture: Picture, x0: number, y0: number, x1: number, y1: number): Rgb {
  const s = picture.scale;
  const px0 = Math.max(0, Math.floor(x0 / s));
  const py0 = Math.max(0, Math.floor(y0 / s));
  const px1 = Math.min(picture.width, Math.max(px0 + 1, Math.ceil(x1 / s)));
  const py1 = Math.min(picture.height, Math.max(py0 + 1, Math.ceil(y1 / s)));
  let r = 0;
  let g = 0;
  let b = 0;
  let n = 0;
  for (let y = py0; y < py1; y++) {
    for (let x = px0; x < px1; x++) {
      const o = (y * picture.width + x) * 4;
      r += picture.rgba[o] ?? 0;
      g += picture.rgba[o + 1] ?? 0;
      b += picture.rgba[o + 2] ?? 0;
      n++;
    }
  }
  return n === 0 ? [0, 0, 0] : [r / n, g / n, b / n];
}

export interface Biography {
  readonly x: number;
  readonly y: number;
  /** The light that reached the quantizer here, when its input is on screen. */
  readonly light: Rgb | null;
  readonly index: number | null;
  readonly color: string;
  /** The palette entry nearest the light, when there is a palette and light to compare. */
  readonly nearest: number | null;
  /** Light minus landed color, per channel, from -1 to 1. */
  readonly error: Rgb | null;
  readonly family: Family | null;
  /** For Bayer methods, the cell's rank in the matrix and the matrix's cell count. */
  readonly threshold: { readonly rank: number; readonly of: number } | null;
  readonly kernel: Kernel | null;
  /** The way the row ran: right on even rows, left on odd ones when serpentine. */
  readonly direction: 1 | -1;
}

export interface Method {
  readonly algorithm: string | null;
  readonly serpentine: boolean;
  readonly space: Space;
}

/** What is known about output pixel (`x`, `y`) from the pictures on screen. */
export function biography(output: Picture, before: Picture | null, x: number, y: number, method: Method): Biography {
  const o = (y * output.width + x) * 4;
  const landed: Rgb = [output.rgba[o] ?? 0, output.rgba[o + 1] ?? 0, output.rgba[o + 2] ?? 0];
  const s = output.scale;
  const light = before === null ? null : meanColor(before, x * s, y * s, (x + 1) * s, (y + 1) * s);
  const index = output.indices === null ? null : (output.indices[y * output.width + x] ?? 0);
  const palette = output.palette;
  const algorithm = method.algorithm;
  const order = algorithm === null ? null : bayerOrder(algorithm);
  const direction = method.serpentine && y % 2 === 1 ? -1 : 1;
  return {
    x,
    y,
    light,
    index,
    color: palette !== null && index !== null ? (palette[index] ?? hexOf(landed)) : hexOf(landed),
    nearest: palette === null || light === null ? null : nearest(palette, light, method.space),
    error:
      light === null
        ? null
        : [(light[0] - landed[0]) / 255, (light[1] - landed[1]) / 255, (light[2] - landed[2]) / 255],
    family: algorithm === null ? null : familyOf(algorithm),
    threshold: order === null ? null : { rank: bayerRank(order, x, y), of: 1 << (2 * order) },
    kernel: algorithm === null ? null : kernelOf(algorithm),
    direction,
  };
}
