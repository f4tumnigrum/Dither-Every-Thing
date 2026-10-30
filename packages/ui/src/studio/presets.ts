import type { JsonValue } from "@dither/protocol";
import type { Recipe, Registry, Source, Step } from "./recipe";

export const presetIds = [
  "gameboy",
  "macintosh",
  "newspaper",
  "pico",
  "cga",
  "riso",
  "spectrum",
  "crt",
  "ascii",
  "stipple",
] as const;

export type PresetId = (typeof presetIds)[number];

interface PresetStep {
  readonly kind: string;
  readonly params: Readonly<Record<string, JsonValue>>;
}

export interface Preset {
  readonly id: PresetId;
  readonly steps: readonly PresetStep[];
  /** The colors its swatch shows. */
  readonly colors: readonly string[];
}

const riso = ["#f2ede0", "#ff48b0", "#0078bf", "#3b2a85"];

export const presets: readonly Preset[] = [
  {
    id: "gameboy",
    colors: ["#0f380f", "#306230", "#8bac0f", "#9bbc0f"],
    steps: [{ kind: "halftone.dither", params: { algorithm: "floyd-steinberg", palette: "gameboy", scale: 3 } }],
  },
  {
    id: "macintosh",
    colors: ["#000000", "#ffffff"],
    steps: [
      { kind: "tone.brightness_contrast", params: { contrast: 18 } },
      { kind: "halftone.dither", params: { algorithm: "atkinson", palette: "1bit", scale: 2 } },
    ],
  },
  {
    id: "newspaper",
    colors: ["#1a1a1a", "#efe9dc"],
    steps: [
      {
        kind: "halftone.dither",
        params: { algorithm: "dot-round", palette: ["#1a1a1a", "#efe9dc"], dot_size: 7, mode: "tone" },
      },
    ],
  },
  {
    id: "pico",
    colors: ["#1d2b53", "#7e2553", "#ff004d", "#ffa300", "#ffec27", "#29adff"],
    steps: [{ kind: "halftone.dither", params: { algorithm: "blue-noise", palette: "pico-8", scale: 3 } }],
  },
  {
    id: "cga",
    colors: ["#000000", "#55ffff", "#ff55ff", "#ffffff"],
    steps: [{ kind: "halftone.dither", params: { algorithm: "bayer-4", palette: "cga-1-high", scale: 2 } }],
  },
  {
    id: "riso",
    colors: riso,
    steps: [
      {
        kind: "halftone.dither",
        params: { algorithm: "blue-noise", palette: riso, mode: "color", space: "oklab", scale: 2 },
      },
    ],
  },
  {
    id: "spectrum",
    colors: ["#000000", "#0000d7", "#d70000", "#00d700", "#d7d700", "#ffffff"],
    steps: [{ kind: "palette.hardware", params: { mode: "zx-spectrum", dither: "ordered", scale: 2 } }],
  },
  {
    id: "crt",
    colors: ["#000000", "#aa00aa", "#00aaaa", "#ffff55"],
    steps: [
      { kind: "halftone.dither", params: { algorithm: "bayer-8", palette: "cga-16", scale: 2 } },
      { kind: "fx.crt", params: {} },
    ],
  },
  {
    id: "ascii",
    colors: ["#000000", "#c0c0c0", "#ffffff"],
    steps: [{ kind: "text.ascii", params: { columns: 140, roles: "foreground" } }],
  },
  {
    id: "stipple",
    colors: ["#000000", "#ffffff"],
    steps: [{ kind: "vector.stipple", params: { count: 6000, dot: "density" } }],
  },
];

export const defaultPreset: PresetId = "gameboy";

export function presetOf(id: PresetId): Preset {
  return presets.find((preset) => preset.id === id) ?? (presets[0] as Preset);
}

/** Whether every node a preset needs is in `registry`. */
export function available(preset: Preset, registry: Registry): boolean {
  return preset.steps.every((step) => registry.has(step.kind));
}

/** A recipe that runs `source` through `preset`. */
export function recipeOf(source: Source, preset: Preset, registry: Registry): Recipe {
  const steps: Step[] = preset.steps.map((step, index) => ({
    id: `s${String(index + 1)}`,
    kind: step.kind,
    version: registry.get(step.kind)?.version ?? 1,
    params: step.params,
    bypass: false,
  }));
  return { source, steps };
}
