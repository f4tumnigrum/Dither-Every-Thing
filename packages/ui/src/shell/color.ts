const number = String.raw`[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?`;
const component = new RegExp(`^(?:${number}(?:%|deg|rad|grad|turn)?|none)$`, "i");
const hex = /^#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
const functional = /^([a-z][a-z-]*)\(([^()]*)\)$/i;
const colorFunctions = new Set(["rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch"]);
const colorSpaces = new Set([
  "srgb",
  "srgb-linear",
  "display-p3",
  "a98-rgb",
  "prophoto-rgb",
  "rec2020",
  "xyz",
  "xyz-d50",
  "xyz-d65",
]);
const namedColors: Readonly<Record<string, string>> = { white: "#ffffff", black: "#000000", transparent: "#000000" };

function tidy(value: string): string {
  return value.trim().replace(/\s+/g, " ");
}

function parts(inner: string): string[] {
  return inner
    .trim()
    .split(/[\s,/]+/)
    .filter((part) => part !== "");
}

export function cssColor(value: string): string | null {
  const text = tidy(value);
  const lower = text.toLowerCase();
  if (hex.test(lower) || lower in namedColors) {
    return lower;
  }
  const match = functional.exec(lower);
  if (match === null) {
    return null;
  }
  const name = match[1] ?? "";
  let args = parts(match[2] ?? "");
  if (name === "color") {
    const [space, ...rest] = args;
    if (space === undefined || !colorSpaces.has(space)) {
      return null;
    }
    args = rest;
  } else if (!colorFunctions.has(name)) {
    return null;
  }
  return args.length >= 3 && args.length <= 4 && args.every((part) => component.test(part)) ? text : null;
}

function unit(part: string | undefined, scale: number): number {
  if (part === undefined || part === "none") {
    return 0;
  }
  const value = Number.parseFloat(part);
  return part.endsWith("%") ? (value / 100) * scale : value;
}

function degrees(part: string): number {
  const value = Number.parseFloat(part);
  if (part.endsWith("grad")) {
    return value * 0.9;
  }
  if (part.endsWith("rad")) {
    return (value * 180) / Math.PI;
  }
  if (part.endsWith("turn")) {
    return value * 360;
  }
  return value;
}

function hue(part: string | undefined): number {
  if (part === undefined || part === "none") {
    return 0;
  }
  return ((degrees(part) % 360) + 360) % 360;
}

type Rgb = readonly [number, number, number];

function fromHsl(h: number, s: number, l: number): Rgb {
  const k = (n: number): number => (n + h / 30) % 12;
  const a = s * Math.min(l, 1 - l);
  const f = (n: number): number => l - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1));
  return [f(0), f(8), f(4)];
}

function gamma(linear: number): number {
  return linear <= 0.0031308 ? 12.92 * linear : 1.055 * Math.pow(linear, 1 / 2.4) - 0.055;
}

function fromOklab(l: number, a: number, b: number): Rgb {
  const l1 = Math.pow(l + 0.3963377774 * a + 0.2158037573 * b, 3);
  const m1 = Math.pow(l - 0.1055613458 * a - 0.0638541728 * b, 3);
  const s1 = Math.pow(l - 0.0894841775 * a - 1.291485548 * b, 3);
  return [
    gamma(4.0767416621 * l1 - 3.3077115913 * m1 + 0.2309699292 * s1),
    gamma(-1.2684380046 * l1 + 2.6097574011 * m1 - 0.3413193965 * s1),
    gamma(-0.0041960863 * l1 - 0.7034186147 * m1 + 1.707614701 * s1),
  ];
}

function channels(name: string, args: readonly string[]): Rgb | null {
  switch (name) {
    case "rgb":
    case "rgba":
      return [unit(args[0], 255) / 255, unit(args[1], 255) / 255, unit(args[2], 255) / 255];
    case "hsl":
    case "hsla":
      return fromHsl(hue(args[0]), unit(args[1], 100) / 100, unit(args[2], 100) / 100);
    case "oklab":
      return fromOklab(unit(args[0], 1), unit(args[1], 0.4), unit(args[2], 0.4));
    case "oklch": {
      const chroma = unit(args[1], 0.4);
      const angle = (hue(args[2]) * Math.PI) / 180;
      return fromOklab(unit(args[0], 1), chroma * Math.cos(angle), chroma * Math.sin(angle));
    }
    default:
      return null;
  }
}

function byte(value: number): string {
  return Math.round(Math.min(1, Math.max(0, value)) * 255)
    .toString(16)
    .padStart(2, "0");
}

export function srgbHex(value: string): string | null {
  const color = cssColor(value);
  if (color === null) {
    return null;
  }
  const lower = color.toLowerCase();
  const named = namedColors[lower];
  if (named !== undefined) {
    return named;
  }
  if (hex.test(lower)) {
    const digits = lower.slice(1);
    const full = digits.length <= 4 ? digits.replace(/[0-9a-f]/g, (digit) => digit + digit) : digits;
    return `#${full.slice(0, 6)}`;
  }
  const match = functional.exec(lower);
  const rgb = match === null ? null : channels(match[1] ?? "", parts(match[2] ?? ""));
  return rgb === null ? null : `#${rgb.map(byte).join("")}`;
}
