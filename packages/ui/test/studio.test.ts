import type { NodeSchema, ParamSpec, PortType } from "@dither/protocol";
import type { Picture } from "@dither/render";
import { describe, expect, test } from "vitest";
import { bayerRank, familyOf, kernelOf, revealOf } from "../src/studio/algorithms";
import { biography } from "../src/studio/biography";
import {
  addStep,
  animateParam,
  build,
  composition,
  diff,
  moves,
  moveStep,
  setParam,
  sourceNode,
  timingOf,
  workingSize,
  type Recipe,
  type Registry,
} from "../src/studio/recipe";
import { fit, nearestStop, toScreen, toWorld, zoomAt } from "../src/studio/stage/camera";
import { specimen } from "../src/studio/specimen";
import { contrast, paletteColors, tintOf } from "../src/studio/tint";

const capabilities: NodeSchema["caps"] = {
  spatial: { type: "pointwise" },
  streamable: false,
  temporal: { type: "stateless" },
  determinism: "exact",
  progressive: false,
  display_stage: false,
  time_varying: false,
};

function param(id: string, value: ParamSpec["default"]): ParamSpec {
  const base = { id, label: id, default: value, animatable: false, affects_output: true };
  return typeof value === "boolean" ? { ...base, type: "bool" } : { ...base, type: "string", multiline: false };
}

function schema(kind: string, input: PortType | null, output: PortType, params: ParamSpec[] = []): NodeSchema {
  // Sources name their output after its type, as the engine's do.
  const out = input === null ? output : "out";
  return {
    kind,
    version: 1,
    label: kind,
    inputs: input === null ? [] : [{ id: "in", label: "In", type: input, optional: false }],
    outputs: [{ id: out, label: "Out", type: output, optional: false }],
    params,
    caps: capabilities,
    versions: [1],
  };
}

const registry: Registry = new Map(
  [
    schema("source.image", null, "image", [param("asset", null), param("fit", "contain")]),
    schema("source.video", null, "image", [param("asset", null), param("fit", "contain")]),
    schema("tone.brightness_contrast", "image", "image"),
    schema("halftone.dither", "image", "indexed", [param("algorithm", "floyd-steinberg"), param("serpentine", true)]),
    schema("text.ascii", "image", "char_grid"),
    schema("convert.indexed_to_image", "indexed", "image"),
    schema("convert.chargrid_to_image", "char_grid", "image"),
  ].map((node) => [node.kind, node]),
);

const source = { asset: "img-1", name: "photo.png", width: 3200, height: 1800, hash: "abc" };

function recipe(...kinds: string[]): Recipe {
  return kinds.reduce<Recipe>((r, kind) => addStep(r, kind, 1), { source, steps: [] });
}

describe("the recipe", () => {
  test("is computed at a working size that fits the long side", () => {
    expect(workingSize(source)).toEqual([1600, 900]);
    expect(workingSize({ ...source, width: 400, height: 300 })).toEqual([400, 300]);
  });

  test("builds a chain from the source, with the quantizer's input kept for the A side", () => {
    const built = build(recipe("tone.brightness_contrast", "halftone.dither"), registry);
    const comp = built.project.compositions?.[composition];
    expect(Object.keys(comp?.nodes ?? {})).toEqual([sourceNode, "s1", "s2"]);
    expect(comp?.nodes?.[sourceNode]?.params).toEqual({ asset: { const: "img-1" }, fit: { const: "stretch" } });
    expect(comp?.edges).toEqual([
      { from: { node: sourceNode, port: "image" }, to: { node: "s1", port: "in" } },
      { from: { node: "s1", port: "out" }, to: { node: "s2", port: "in" } },
    ]);
    expect(built.before).toEqual({ node: "s1", port: "out" });
    expect(built.quantizer).toBe("s2");
    expect(built.output).toEqual({ node: "s2", port: "out" });
    expect(built.outputType).toBe("indexed");
    expect([comp?.width, comp?.height]).toEqual([1600, 900]);
  });

  test("converts between port types where a step needs it, and for display", () => {
    const built = build(recipe("halftone.dither", "tone.brightness_contrast", "text.ascii"), registry);
    const nodes = built.project.compositions?.[composition]?.nodes ?? {};
    expect(nodes["c-s2"]?.kind).toBe("convert.indexed_to_image");
    expect(nodes["d-s3"]?.kind).toBe("convert.chargrid_to_image");
    expect(built.output).toEqual({ node: "d-s3", port: "out" });
    expect(built.targets.map((target) => target.step)).toEqual(["s1", "s2", "s3"]);
  });

  test("leaves out bypassed steps and steps it does not know", () => {
    const base = recipe("tone.brightness_contrast", "nothing.here", "halftone.dither");
    const bypassed = {
      ...base,
      steps: base.steps.map((step) => (step.id === "s1" ? { ...step, bypass: true } : step)),
    };
    const built = build(bypassed, registry);
    expect(built.broken).toEqual(["s2"]);
    expect(Object.keys(built.project.compositions?.[composition]?.nodes ?? {})).toEqual([sourceNode, "s3"]);
  });

  test("keeps only parameters away from their defaults", () => {
    const base = recipe("halftone.dither");
    const set = setParam(base, "s1", "algorithm", "atkinson", "floyd-steinberg");
    expect(set.steps[0]?.params).toEqual({ algorithm: "atkinson" });
    expect(setParam(set, "s1", "algorithm", "floyd-steinberg", "floyd-steinberg").steps[0]?.params).toEqual({});
  });

  test("moves steps within bounds", () => {
    const base = recipe("tone.brightness_contrast", "halftone.dither");
    expect(moveStep(base, "s2", -1).steps.map((step) => step.id)).toEqual(["s2", "s1"]);
    expect(moveStep(base, "s2", 1)).toBe(base);
  });

  test("changes as parameter edits when the graph keeps its shape, else as a whole composition", () => {
    const base = recipe("halftone.dither");
    const from = build(base, registry).project;
    const to = build(setParam(base, "s1", "algorithm", "atkinson", "floyd-steinberg"), registry).project;
    expect(diff(from, to)).toEqual([
      { op: "set_param", comp: composition, node: "s1", param: "algorithm", value: { const: "atkinson" } },
    ]);
    expect(diff(to, from)).toEqual([{ op: "reset_param", comp: composition, node: "s1", param: "algorithm" }]);
    const longer = build(addStep(base, "tone.brightness_contrast", 1, 0), registry).project;
    expect(diff(from, longer).map((op) => op.op)).toEqual(["upsert_composition"]);
    expect(diff(from, from)).toEqual([]);
  });
});

describe("a recipe that moves", () => {
  const sweep = {
    keyed: [
      { at: 0, value: 0.2 },
      { at: 0.5, value: 0.8 },
      { at: 1, value: 0.2 },
    ],
  };

  test("is still, and lasts no time, until something in it moves", () => {
    const base = recipe("halftone.dither");
    expect(moves(base)).toBe(false);
    expect(timingOf(base).duration).toEqual([0, 1]);
    expect(build(base, registry).project.compositions?.[composition]?.duration).toEqual([0, 1]);
  });

  test("plays a moving source as a video, at its own rate and length", () => {
    const moving = { ...recipe("halftone.dither"), source: { ...source, motion: { fps: [12, 1], duration: [3, 2] } } };
    const built = build(moving as Recipe, registry);
    const comp = built.project.compositions?.[composition];
    expect(comp?.nodes?.[sourceNode]?.kind).toBe("source.video");
    expect([comp?.fps, comp?.duration]).toEqual([
      [12, 1],
      [3, 2],
    ]);
    expect(built.project.assets?.["img-1"]?.kind).toBe("video");
  });

  test("keys an animated parameter across the loop, which still sources set the length of", () => {
    const animated = animateParam(recipe("halftone.dither"), "s1", "amount", sweep);
    expect(moves(animated)).toBe(true);
    const comp = build({ ...animated, loop: 2 }, registry).project.compositions?.[composition];
    expect(comp?.nodes?.[sourceNode]?.kind).toBe("source.image");
    expect(comp?.duration).toEqual([2000000, 1000000]);
    expect(comp?.nodes?.["s1"]?.params?.["amount"]).toEqual({
      keyed: [
        { time: [0, 1000000], value: 0.2 },
        { time: [1000000, 1000000], value: 0.8 },
        { time: [2000000, 1000000], value: 0.2 },
      ],
    });
    const written = animateParam(animated, "s1", "amount", { expr: "0.5 + 0.3 * sin(t * TAU)" });
    expect(build(written, registry).project.compositions?.[composition]?.nodes?.["s1"]?.params?.["amount"]).toEqual({
      expr: "0.5 + 0.3 * sin(t * TAU)",
    });
    const stopped = animateParam(written, "s1", "amount", null);
    expect(stopped.steps[0]).not.toHaveProperty("animated");
    expect(moves(stopped)).toBe(false);
  });

  test("a bypassed step's animation does not make the work move", () => {
    const animated = animateParam(recipe("halftone.dither"), "s1", "amount", sweep);
    const bypassed = { ...animated, steps: animated.steps.map((step) => ({ ...step, bypass: true })) };
    expect(moves(bypassed)).toBe(false);
  });
});

describe("the methods", () => {
  test("rank the 4×4 Bayer matrix the classic way", () => {
    const rows = [0, 1, 2, 3].map((y) => [0, 1, 2, 3].map((x) => bayerRank(2, x, y)));
    expect(rows).toEqual([
      [0, 8, 2, 10],
      [12, 4, 14, 6],
      [3, 11, 1, 9],
      [15, 7, 13, 5],
    ]);
    const eight = new Set(Array.from({ length: 64 }, (_, k) => bayerRank(3, k % 8, Math.floor(k / 8))));
    expect(eight.size).toBe(64);
  });

  test("know their families, kernels and how their results appear", () => {
    expect(familyOf("atkinson")).toBe("diffusion");
    expect(familyOf("bayer-8")).toBe("ordered");
    expect(familyOf("blue-noise")).toBe("noise");
    const fs = kernelOf("floyd-steinberg");
    expect(fs?.taps.reduce((sum, tap) => sum + tap.weight, 0)).toBe(fs?.divisor);
    expect(kernelOf("atkinson")?.taps.reduce((sum, tap) => sum + tap.weight, 0)).toBe(6);
    expect(revealOf("floyd-steinberg", true)).toBe("serpentine");
    expect(revealOf("floyd-steinberg", false)).toBe("rows");
    expect(revealOf("bayer-4", true)).toBe("dissolve");
  });

  test("lay down ink in proportion to the tone in their specimens", () => {
    for (const method of ["bayer-8", "floyd-steinberg", "dot-round", "ign", "blue-noise", "threshold"]) {
      const on = specimen(method, 64, 16);
      const left = on.filter((_, k) => k % 64 < 16).reduce((sum, v) => sum + v, 0);
      const right = on.filter((_, k) => k % 64 >= 48).reduce((sum, v) => sum + v, 0);
      expect(left, method).toBeGreaterThan(right);
    }
    const ordered = specimen("bayer-4", 64, 16);
    const half = ordered.filter((_, k) => k % 64 === 32).length;
    expect(half).toBe(16);
  });
});

function picture(width: number, height: number, rgba: number[], palette: string[] | null, scale = 1): Picture {
  return {
    header: {} as Picture["header"],
    width,
    height,
    scale,
    rgba: new Uint8ClampedArray(rgba),
    indices:
      palette === null
        ? null
        : Uint8Array.from({ length: width * height }, (_, k) => ((rgba[k * 4] ?? 0) > 127 ? 1 : 0)),
    palette,
  };
}

describe("the pixel biography", () => {
  const output = picture(2, 1, [0, 0, 0, 255, 255, 255, 255, 255], ["#000000", "#ffffff"], 2);
  // The quantizer's input is the composition: twice as wide and high as the output.
  const before = picture(
    4,
    2,
    Array.from({ length: 8 }, (_, k) => (k % 4 < 2 ? [64, 64, 64, 255] : [200, 200, 200, 255])).flat(),
    null,
  );

  test("tells the light, where it landed and the error", () => {
    const life = biography(output, before, 0, 0, { algorithm: "floyd-steinberg", serpentine: true, space: "srgb" });
    expect(life.light).toEqual([64, 64, 64]);
    expect(life.index).toBe(0);
    expect(life.color).toBe("#000000");
    expect(life.nearest).toBe(0);
    expect(life.error?.[0]).toBeCloseTo(64 / 255);
    expect(life.kernel?.divisor).toBe(16);
    expect(life.threshold).toBeNull();
  });

  test("gives ordered methods the cell's rank in the matrix", () => {
    const life = biography(output, before, 1, 0, { algorithm: "bayer-4", serpentine: false, space: "srgb" });
    expect(life.threshold).toEqual({ rank: 8, of: 16 });
    expect(life.family).toBe("ordered");
    expect(life.kernel).toBeNull();
  });
});

describe("the stage camera", () => {
  const viewport = { width: 800, height: 600 };

  test("fits a box and maps between screen and composition", () => {
    const camera = fit({ x0: 0, y0: 0, x1: 400, y1: 300 }, viewport, 0);
    expect(camera).toEqual({ s: 2, cx: 200, cy: 150 });
    expect(toScreen(camera, viewport, 0, 0)).toEqual([0, 0]);
    expect(toWorld(camera, viewport, 800, 600)).toEqual([400, 300]);
  });

  test("zooms about the pointer, which stays over the same point", () => {
    const camera = { s: 1, cx: 400, cy: 300 };
    const zoomed = zoomAt(camera, viewport, 100, 100, 4, 0.1, 100);
    expect(zoomed.s).toBe(4);
    expect(toWorld(zoomed, viewport, 100, 100)).toEqual(toWorld(camera, viewport, 100, 100));
    expect(zoomAt(camera, viewport, 0, 0, 1000, 0.1, 10).s).toBe(10);
  });

  test("finds the nearest stop in ratio", () => {
    expect(nearestStop(3, [0.1, 1, 10, 100])).toBe(1);
    expect(nearestStop(4, [0.1, 1, 10, 100])).toBe(2);
  });
});

describe("the artwork tint", () => {
  test("takes the most vivid color as an accent that stands out in both schemes", () => {
    const tint = tintOf(["#0f380f", "#306230", "#8bac0f", "#9bbc0f"]);
    expect(tint.accent).not.toBeNull();
    const [light, dark] = tint.accent ?? ["#000000", "#000000"];
    const rgb = (hex: string) =>
      [1, 3, 5].map((k) => Number.parseInt(hex.slice(k, k + 2), 16)) as [number, number, number];
    expect(contrast(rgb(light), [250, 250, 250])).toBeGreaterThanOrEqual(3);
    expect(contrast(rgb(dark), [24, 24, 27])).toBeGreaterThanOrEqual(3);
  });

  test("lends no accent from a gray palette and no wash from a dim one", () => {
    expect(tintOf(["#000000", "#ffffff"]).accent).toBeNull();
    expect(tintOf(["#000000", "#ffffff"]).wash).toEqual(["#ffffff", "#000000"]);
    expect(tintOf(["#202040", "#402020", "#204020"]).wash).toBeNull();
  });

  test("reads built-in palettes by name and lists of colors as they are", () => {
    const palettes = [{ name: "gameboy", description: "", colors: ["#0f380f", "#9bbc0f"] }];
    expect(paletteColors("gameboy", palettes)).toEqual(["#0f380f", "#9bbc0f"]);
    expect(paletteColors(["#111111", "#eeeeee"], palettes)).toEqual(["#111111", "#eeeeee"]);
    expect(paletteColors("missing", palettes)).toBeNull();
    expect(paletteColors(null, palettes)).toBeNull();
  });
});
