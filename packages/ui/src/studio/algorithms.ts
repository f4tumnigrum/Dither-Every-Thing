/**
 * What the interface knows about the classic methods: the family each belongs to, how its result
 * appears on screen, and the numbers it is made of, which the sigils and the pixel biography draw.
 * Kernel taps and the Bayer matrix mirror crates/dither-algo-halftone (kernel.rs, map.rs).
 */

export type Family = "threshold" | "ordered" | "noise" | "diffusion" | "search";

/** How a new result replaces the old one: row by row as a print head, or level by level. */
export type Reveal = "rows" | "serpentine" | "dissolve";

export interface Tap {
  readonly dx: number;
  readonly dy: number;
  readonly weight: number;
}

export interface Kernel {
  readonly taps: readonly Tap[];
  readonly divisor: number;
}

function kernel(divisor: number, ...taps: readonly (readonly [number, number, number])[]): Kernel {
  return { divisor, taps: taps.map(([dx, dy, weight]) => ({ dx, dy, weight })) };
}

export const kernels: Readonly<Record<string, Kernel>> = {
  "floyd-steinberg": kernel(16, [1, 0, 7], [-1, 1, 3], [0, 1, 5], [1, 1, 1]),
  "false-floyd-steinberg": kernel(8, [1, 0, 3], [0, 1, 3], [1, 1, 2]),
  "jarvis-judice-ninke": kernel(
    48,
    [1, 0, 7],
    [2, 0, 5],
    [-2, 1, 3],
    [-1, 1, 5],
    [0, 1, 7],
    [1, 1, 5],
    [2, 1, 3],
    [-2, 2, 1],
    [-1, 2, 3],
    [0, 2, 5],
    [1, 2, 3],
    [2, 2, 1],
  ),
  stucki: kernel(
    42,
    [1, 0, 8],
    [2, 0, 4],
    [-2, 1, 2],
    [-1, 1, 4],
    [0, 1, 8],
    [1, 1, 4],
    [2, 1, 2],
    [-2, 2, 1],
    [-1, 2, 2],
    [0, 2, 4],
    [1, 2, 2],
    [2, 2, 1],
  ),
  burkes: kernel(32, [1, 0, 8], [2, 0, 4], [-2, 1, 2], [-1, 1, 4], [0, 1, 8], [1, 1, 4], [2, 1, 2]),
  sierra: kernel(
    32,
    [1, 0, 5],
    [2, 0, 3],
    [-2, 1, 2],
    [-1, 1, 4],
    [0, 1, 5],
    [1, 1, 4],
    [2, 1, 2],
    [-1, 2, 2],
    [0, 2, 3],
    [1, 2, 2],
  ),
  "sierra-2": kernel(16, [1, 0, 4], [2, 0, 3], [-2, 1, 1], [-1, 1, 2], [0, 1, 3], [1, 1, 2], [2, 1, 1]),
  "sierra-lite": kernel(4, [1, 0, 2], [-1, 1, 1], [0, 1, 1]),
  atkinson: kernel(8, [1, 0, 1], [2, 0, 1], [-1, 1, 1], [0, 1, 1], [1, 1, 1], [0, 2, 1]),
  fan: kernel(16, [1, 0, 7], [-2, 1, 1], [-1, 1, 3], [0, 1, 5]),
  "stevenson-arce": kernel(
    200,
    [2, 0, 32],
    [-3, 1, 12],
    [-1, 1, 26],
    [1, 1, 30],
    [3, 1, 16],
    [-2, 2, 12],
    [0, 2, 26],
    [2, 2, 12],
    [-3, 3, 5],
    [-1, 3, 12],
    [1, 3, 12],
    [3, 3, 5],
  ),
  "shiau-fan": kernel(8, [1, 0, 4], [-2, 1, 1], [-1, 1, 1], [0, 1, 2]),
  "shiau-fan-2": kernel(16, [1, 0, 8], [-3, 1, 1], [-2, 1, 1], [-1, 1, 2], [0, 1, 4]),
};

/** Variable-coefficient diffusion: three neighbours, weights that change with the tone. */
const variable = new Set(["ostromoukhov", "zhou-fang"]);

const families: Readonly<Record<Family, readonly string[]>> = {
  threshold: ["nearest", "threshold", "adaptive-mean", "sauvola", "bradley", "otsu"],
  ordered: [
    "bayer-2",
    "bayer-4",
    "bayer-8",
    "bayer-16",
    "dot-round",
    "dot-diamond",
    "dot-square",
    "dot-line",
    "line-screen",
    "yliluoma-1",
    "yliluoma-2",
    "knoll",
  ],
  noise: ["blue-noise", "white-noise", "ign", "tpdf", "r2", "stbn"],
  diffusion: [...Object.keys(kernels), "ostromoukhov", "zhou-fang", "riemersma"],
  search: ["dot-diffusion", "dbs"],
};

export const familyOrder: readonly Family[] = ["diffusion", "ordered", "noise", "threshold", "search"];

export function familyOf(algorithm: string): Family {
  for (const family of familyOrder) {
    if (families[family].includes(algorithm)) {
      return family;
    }
  }
  return "search";
}

/** The kernel an algorithm diffuses error with, when it has a fixed one. */
export function kernelOf(algorithm: string): Kernel | null {
  return kernels[algorithm] ?? null;
}

export function isVariable(algorithm: string): boolean {
  return variable.has(algorithm);
}

export function revealOf(algorithm: string, serpentine: boolean): Reveal {
  if (familyOf(algorithm) === "diffusion" && algorithm !== "riemersma") {
    return serpentine ? "serpentine" : "rows";
  }
  return "dissolve";
}

/** The order of a Bayer matrix of `size` (a power of two), or null. */
export function bayerOrder(algorithm: string): number | null {
  const match = /^bayer-(\d+)$/.exec(algorithm);
  if (match === null) {
    return null;
  }
  const size = Number(match[1]);
  return Math.round(Math.log2(size));
}

/**
 * The rank of cell (`x`, `y`) in the Bayer matrix of `order` (size `2^order`): the engine's
 * recursion, where bit `b` of x and y picks a digit of [[0, 2], [3, 1]] and low bits weigh most.
 */
export function bayerRank(order: number, x: number, y: number): number {
  const size = 1 << order;
  const cx = ((x % size) + size) % size;
  const cy = ((y % size) + size) % size;
  let rank = 0;
  for (let bit = 0; bit < order; bit++) {
    const xb = (cx >> bit) & 1;
    const yb = (cy >> bit) & 1;
    const digit = ((xb ^ yb) << 1) | yb;
    rank |= digit << (2 * (order - 1 - bit));
  }
  return rank;
}

/** The node kinds whose `algorithm` (or `kernel`, `pattern`) parameter names one of these methods. */
export const methodParams: Readonly<Record<string, string>> = {
  "halftone.dither": "algorithm",
  "halftone.diffusion": "kernel",
  "halftone.ordered": "pattern",
  "halftone.duotone": "algorithm",
};

/** The method a step uses, when it is one of the classic ones. */
export function methodOf(kind: string, params: Readonly<Record<string, unknown>>, fallback: unknown): string | null {
  const param = methodParams[kind];
  if (param === undefined) {
    if (kind === "halftone.dot_diffusion") {
      return "dot-diffusion";
    }
    if (kind === "halftone.dbs") {
      return "dbs";
    }
    return null;
  }
  const value = params[param] ?? fallback;
  return typeof value === "string" ? value : null;
}
