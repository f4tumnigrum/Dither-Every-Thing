import type { JsonValue, PaletteInfo } from "@dither/protocol";
import { parseHex } from "@dither/render";
import { coordinates, hexOf, luminance, type Rgb } from "./biography";

/**
 * Colors the interface takes from the work on screen. Each comes as a pair, for light and dark,
 * and only when it keeps its contrast: an accent that marks focus and selection, and a wash for
 * the surfaces. Null halves leave the theme's own colors in place.
 */
export interface Tint {
  readonly accent: readonly [string, string] | null;
  readonly wash: readonly [string, string] | null;
}

/** What the accent is measured against: a near-white and a near-black surface. */
const paperLight: Rgb = [250, 250, 250];
const paperDark: Rgb = [24, 24, 27];

/** Focus rings and marks need 3:1 (WCAG 1.4.11). */
const minContrast = 3;

/** The WCAG contrast ratio of two colors, 1 to 21. */
export function contrast(a: Rgb, b: Rgb): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

function rgbOf(hex: string): Rgb | null {
  if (!/^#[0-9a-f]{6}$/i.test(hex)) {
    return null;
  }
  return parseHex(hex);
}

function chroma(color: Rgb): number {
  const [, a, b] = coordinates(color, "oklab");
  return Math.hypot(a, b);
}

function lightness(color: Rgb): number {
  return coordinates(color, "oklab")[0];
}

/** `color` moved towards black or white in sRGB until it stands out from `paper`. */
function standOut(color: Rgb, paper: Rgb): Rgb | null {
  const towards: Rgb = luminance(paper) > 0.5 ? [0, 0, 0] : [255, 255, 255];
  for (let k = 0; k <= 0.7; k += 0.05) {
    const mixed: Rgb = [
      color[0] + (towards[0] - color[0]) * k,
      color[1] + (towards[1] - color[1]) * k,
      color[2] + (towards[2] - color[2]) * k,
    ];
    if (contrast(mixed, paper) >= minContrast) {
      return mixed;
    }
  }
  return null;
}

/** The colors `palette` lends the interface. Gray palettes lend no accent; dim ones no wash. */
export function tintOf(palette: readonly string[]): Tint {
  const colors = palette.map(rgbOf).filter((color): color is Rgb => color !== null);
  if (colors.length < 2) {
    return { accent: null, wash: null };
  }
  const vivid = [...colors].sort((a, b) => chroma(b) - chroma(a))[0] as Rgb;
  const gray = chroma(vivid) < 0.045;
  const light = gray ? null : standOut(vivid, paperLight);
  const dark = gray ? null : standOut(vivid, paperDark);
  const byLightness = [...colors].sort((a, b) => lightness(a) - lightness(b));
  const darkest = byLightness[0] as Rgb;
  const lightest = byLightness.at(-1) as Rgb;
  const wash =
    lightness(lightest) >= 0.72 && lightness(darkest) <= 0.42 && contrast(lightest, darkest) >= 4.5
      ? ([hexOf(lightest), hexOf(darkest)] as const)
      : null;
  return { accent: light === null || dark === null ? null : [hexOf(light), hexOf(dark)], wash };
}

/** The colors a palette parameter names: a built-in palette, a list of colors, or nothing known. */
export function paletteColors(
  value: JsonValue | undefined,
  palettes: readonly PaletteInfo[],
): readonly string[] | null {
  if (typeof value === "string") {
    return palettes.find((palette) => palette.name === value)?.colors ?? null;
  }
  if (Array.isArray(value) && value.every((color) => typeof color === "string")) {
    return value;
  }
  return null;
}

const properties = ["--art-accent-light", "--art-accent-dark", "--art-wash-light", "--art-wash-dark"] as const;

/** Puts `tint` on `root`, or takes it off for null. CSS decides where the colors go. */
export function applyTint(root: HTMLElement, tint: Tint | null, full: boolean): void {
  const accent = tint?.accent ?? null;
  const wash = full ? (tint?.wash ?? null) : null;
  const values: readonly (string | null)[] = [
    accent?.[0] ?? null,
    accent?.[1] ?? null,
    wash?.[0] ?? null,
    wash?.[1] ?? null,
  ];
  properties.forEach((name, k) => {
    const value = values[k] ?? null;
    if (value === null) {
      root.style.removeProperty(name);
    } else {
      root.style.setProperty(name, value);
    }
  });
  if (accent === null) {
    root.removeAttribute("data-art-accent");
  } else {
    root.setAttribute("data-art-accent", "");
  }
  if (wash === null) {
    root.removeAttribute("data-art-wash");
  } else {
    root.setAttribute("data-art-wash", "");
  }
}
