import type {
  Composition,
  DocOp,
  Edge,
  JsonValue,
  NodeInstance,
  NodeSchema,
  ParamValue,
  PortRef,
  PortType,
  Project,
  Rational,
} from "@dither/protocol";

/**
 * A work's recipe: an image and the steps it goes through, in order. This is the restricted,
 * layer-like view of the node graph (§6.5): each step takes the one before it, and the graph the
 * engine sees is built from it, with conversions between port types added where they are needed.
 */
export interface Recipe {
  readonly source: Source;
  readonly steps: readonly Step[];
  /** How long a work loops, in seconds, when its source is still and something in it moves. */
  readonly loop?: number;
}

export interface Source {
  /** The engine asset id, which is also the key of its bytes in the library. */
  readonly asset: string;
  readonly name: string;
  readonly width: number;
  readonly height: number;
  /** BLAKE3 of the bytes, as `asset/put` answers. */
  readonly hash: string;
  /** For a source that moves, how it plays: an animated image, or a video brought in as one. */
  readonly motion?: SourceMotion;
}

export interface SourceMotion {
  readonly fps: Rational;
  readonly duration: Rational;
}

/** A parameter's value over time: keyframes, or a Rhai expression of `t`, `frame` and `fps`. */
export type Animated = { readonly keyed: readonly Keyframe[] } | { readonly expr: string };

export interface Keyframe {
  /** Where in the loop, from nought at its start to one at its end. */
  readonly at: number;
  readonly value: JsonValue;
}

export interface Step {
  readonly id: string;
  readonly kind: string;
  readonly version: number;
  /** Parameters set away from their defaults, as constants. */
  readonly params: Readonly<Record<string, JsonValue>>;
  /** Parameters that change over time, which take the place of their constants. */
  readonly animated?: Readonly<Record<string, Animated>>;
  /** Left out of the graph while true. */
  readonly bypass: boolean;
}

export type Registry = ReadonlyMap<string, NodeSchema>;

export const composition = "main";
export const sourceNode = "source";

/** The longest side the work is computed at; larger images are fitted into it. */
export const workingSide = 1600;

/** Node kinds that turn one port type into another, by `from>to`. */
const converters: Readonly<Record<string, string>> = {
  "indexed>image": "convert.indexed_to_image",
  "bitmap>image": "convert.bitmap_to_image",
  "mask>image": "convert.mask_to_image",
  "char_grid>image": "convert.chargrid_to_image",
  "paths>image": "convert.paths_to_image",
  "points>image": "convert.points_to_image",
  "image>mask": "convert.image_to_mask",
  "indexed>bitmap": "convert.indexed_to_bitmap",
};

/** Port types a frame shows as they are; the rest are shown through a conversion to an image. */
const shown: readonly PortType[] = ["image", "indexed", "bitmap", "mask"];

/** The types a step's input can be fed from: its own, and those a converter turns into it. */
export function feeds(to: PortType): readonly PortType[] {
  return [
    to,
    ...Object.keys(converters)
      .filter((key) => key.endsWith(`>${to}`))
      .map((key) => key.split(">")[0] as PortType),
  ];
}

/** The input a step is chained through: its first required one, or its first. */
export function mainInput(schema: NodeSchema): NodeSchema["inputs"][number] | undefined {
  return schema.inputs.find((port) => !port.optional) ?? schema.inputs[0];
}

/** Whether a node can be a step: it takes something on its main input and gives something back. */
export function chainable(schema: NodeSchema): boolean {
  const input = mainInput(schema);
  const output = schema.outputs[0];
  return (
    input !== undefined &&
    output !== undefined &&
    output.type !== "signal" &&
    schema.inputs.filter((port) => !port.optional).length <= 1 &&
    !schema.kind.startsWith("convert.")
  );
}

/** Whether `schema` can follow a step that gives `type`. */
export function accepts(schema: NodeSchema, type: PortType): boolean {
  const input = mainInput(schema);
  return input !== undefined && feeds(input.type).includes(type);
}

/** A step that turns an image into something else: what the A/B bar compares with its input. */
export function quantizes(schema: NodeSchema): boolean {
  const input = mainInput(schema);
  const output = schema.outputs[0];
  return input?.type === "image" && output !== undefined && output.type !== "image" && output.type !== "mask";
}

/** Where one step of the built graph can be seen. */
export interface StepTarget {
  readonly step: string;
  /** The port to view, converted to something with pixels when the step's output has none. */
  readonly view: PortRef;
  readonly type: PortType;
}

export interface Built {
  readonly project: Project;
  /** What the work shows. */
  readonly output: PortRef;
  readonly outputType: PortType;
  /** What the last quantizing step started from, for the A side of the A/B bar. */
  readonly before: PortRef;
  /** The node of the last quantizing step, whose kernel and palette the inspector explains. */
  readonly quantizer: string | null;
  readonly targets: readonly StepTarget[];
  /** Steps that cannot follow what comes before them, and are left out. */
  readonly broken: readonly string[];
}

function constants(params: Readonly<Record<string, JsonValue>>): Record<string, ParamValue> {
  return Object.fromEntries(Object.entries(params).map(([id, value]) => [id, { const: value }]));
}

/** `seconds` as a fraction of microseconds, as keyframe times are kept. */
function timeOf(seconds: number): Rational {
  return [Math.round(seconds * 1_000_000), 1_000_000];
}

/** A step's parameters as the engine reads them: constants, and those that change over `length`. */
function valuesOf(step: Step, length: number): Record<string, ParamValue> {
  const values = constants(step.params);
  for (const [id, animated] of Object.entries(step.animated ?? {})) {
    values[id] =
      "expr" in animated
        ? { expr: animated.expr }
        : { keyed: animated.keyed.map((key) => ({ time: timeOf(key.at * length), value: key.value })) };
  }
  return values;
}

/** Whether a work moves: its source does, or some step changes over time. */
export function moves(recipe: Recipe): boolean {
  return (
    recipe.source.motion !== undefined ||
    recipe.steps.some((step) => !step.bypass && Object.keys(step.animated ?? {}).length > 0)
  );
}

/** How long a work loops, in seconds, when nothing in it sets a length. */
export const defaultLoop = 4;
export const defaultFps: Rational = [24, 1];

/** How a work plays: the source's rate and length when it moves, else the loop's; still otherwise. */
export function timingOf(recipe: Recipe): { readonly fps: Rational; readonly duration: Rational } {
  const motion = recipe.source.motion;
  if (motion !== undefined) {
    return motion;
  }
  return { fps: defaultFps, duration: moves(recipe) ? timeOf(recipe.loop ?? defaultLoop) : [0, 1] };
}

/** The composition size: the image, fitted into `side` on its longer edge. */
export function workingSize(source: Source, side = workingSide): readonly [number, number] {
  const fit = Math.min(1, side / Math.max(source.width, source.height));
  return [Math.max(1, Math.round(source.width * fit)), Math.max(1, Math.round(source.height * fit))];
}

/** The node graph of `recipe`, as one composition of a whole project. */
export function build(recipe: Recipe, registry: Registry, side = workingSide): Built {
  const nodes: Record<string, NodeInstance> = {};
  const edges: Edge[] = [];
  const targets: StepTarget[] = [];
  const broken: string[] = [];
  const motion = recipe.source.motion;
  const timing = timingOf(recipe);
  const length = timing.duration[0] / timing.duration[1];
  // A source that moves plays as a video, looped over the composition.
  const sourceKind = motion === undefined ? "source.image" : "source.video";
  nodes[sourceNode] = {
    kind: sourceKind,
    version: registry.get(sourceKind)?.version ?? 1,
    params: constants({ asset: recipe.source.asset, fit: "stretch" }),
  };
  let at: PortRef = { node: sourceNode, port: "image" };
  let type: PortType = "image";
  let before: PortRef = at;
  let quantizer: string | null = null;
  const convert = (from: PortRef, fromType: PortType, to: PortType, id: string): PortRef | null => {
    if (fromType === to) {
      return from;
    }
    const kind = converters[`${fromType}>${to}`];
    const schema = kind === undefined ? undefined : registry.get(kind);
    if (kind === undefined || schema === undefined) {
      return null;
    }
    nodes[id] = { kind, version: schema.version };
    edges.push({ from, to: { node: id, port: schema.inputs[0]?.id ?? "" } });
    return { node: id, port: schema.outputs[0]?.id ?? "" };
  };
  for (const step of recipe.steps) {
    const schema = registry.get(step.kind);
    if (step.bypass) {
      continue;
    }
    const input = schema === undefined ? undefined : mainInput(schema);
    const output = schema?.outputs[0];
    if (schema === undefined || input === undefined || output === undefined || !accepts(schema, type)) {
      broken.push(step.id);
      continue;
    }
    const fed = convert(at, type, input.type, `c-${step.id}`);
    if (fed === null) {
      broken.push(step.id);
      continue;
    }
    if (quantizes(schema)) {
      before = fed;
      quantizer = step.id;
    }
    nodes[step.id] = { kind: step.kind, version: step.version, params: valuesOf(step, length) };
    edges.push({ from: fed, to: { node: step.id, port: input.id } });
    at = { node: step.id, port: output.id };
    type = output.type;
    const view = shown.includes(type) ? at : convert(at, type, "image", `d-${step.id}`);
    if (view !== null) {
      targets.push({ step: step.id, view, type: shown.includes(type) ? type : "image" });
    }
  }
  const output = targets.at(-1)?.view ?? at;
  const outputType = targets.at(-1)?.type ?? type;
  const [width, height] = workingSize(recipe.source, side);
  const comp: Composition = {
    name: recipe.source.name,
    width,
    height,
    fps: timing.fps,
    duration: timing.duration,
    background: "#000000",
    nodes,
    edges,
    outputs: [output],
  };
  const project: Project = {
    schema_version: 1,
    meta: { name: recipe.source.name },
    settings: { seed: 0 },
    assets: {
      [recipe.source.asset]: {
        kind: motion === undefined ? "image" : "video",
        name: recipe.source.name,
        hash: recipe.source.hash,
        source: { type: "embedded" },
      },
    },
    compositions: { [composition]: comp },
  };
  return { project, output, outputType, before, quantizer, targets, broken };
}

function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/**
 * The typed changes that turn `from` into `to`: parameter changes when only parameters changed,
 * otherwise the whole composition, so the engine never sees a graph half rewired.
 */
export function diff(from: Project, to: Project): DocOp[] {
  const ops: DocOp[] = [];
  const before = from.assets ?? {};
  const after = to.assets ?? {};
  for (const [id, asset] of Object.entries(after)) {
    if (!same(before[id], asset)) {
      ops.push({ op: "upsert_asset", id, asset });
    }
  }
  for (const [id, comp] of Object.entries(to.compositions ?? {})) {
    const old = from.compositions?.[id];
    const shape = (c: Composition): unknown => ({
      ...c,
      nodes: Object.fromEntries(Object.entries(c.nodes ?? {}).map(([n, node]) => [n, { ...node, params: {} }])),
    });
    if (old === undefined || !same(shape(old), shape(comp))) {
      ops.push({ op: "upsert_composition", comp: id, composition: comp });
      continue;
    }
    for (const [node, instance] of Object.entries(comp.nodes ?? {})) {
      const was = old.nodes?.[node]?.params ?? {};
      const now = instance.params ?? {};
      for (const [param, value] of Object.entries(now)) {
        if (!same(was[param], value)) {
          ops.push({ op: "set_param", comp: id, node, param, value });
        }
      }
      for (const param of Object.keys(was)) {
        if (!(param in now)) {
          ops.push({ op: "reset_param", comp: id, node, param });
        }
      }
    }
  }
  for (const id of Object.keys(from.compositions ?? {})) {
    if (to.compositions?.[id] === undefined) {
      ops.push({ op: "remove_composition", comp: id });
    }
  }
  for (const id of Object.keys(before)) {
    if (after[id] === undefined) {
      ops.push({ op: "remove_asset", id });
    }
  }
  return ops;
}

/** A step id not yet used in `recipe`. */
export function nextStepId(recipe: Recipe): string {
  const used = new Set(recipe.steps.map((step) => step.id));
  let n = recipe.steps.length + 1;
  while (used.has(`s${String(n)}`)) {
    n++;
  }
  return `s${String(n)}`;
}

/** Makes parameter `param` of step `id` change over time, or, with `null`, constant again. */
export function animateParam(recipe: Recipe, id: string, param: string, animated: Animated | null): Recipe {
  return updateStep(recipe, id, (step) => {
    const rest = Object.entries(step.animated ?? {}).filter(([key]) => key !== param);
    if (animated !== null) {
      rest.push([param, animated]);
    }
    const plain: Step = {
      id: step.id,
      kind: step.kind,
      version: step.version,
      params: step.params,
      bypass: step.bypass,
    };
    return rest.length === 0 ? plain : { ...plain, animated: Object.fromEntries(rest) };
  });
}

export function addStep(recipe: Recipe, kind: string, version: number, at = recipe.steps.length): Recipe {
  const step: Step = { id: nextStepId(recipe), kind, version, params: {}, bypass: false };
  const steps = [...recipe.steps];
  steps.splice(at, 0, step);
  return { ...recipe, steps };
}

export function updateStep(recipe: Recipe, id: string, change: (step: Step) => Step): Recipe {
  return { ...recipe, steps: recipe.steps.map((step) => (step.id === id ? change(step) : step)) };
}

/** Sets parameter `param` of step `id`, dropping it when it equals the default. */
export function setParam(recipe: Recipe, id: string, param: string, value: JsonValue, fallback?: JsonValue): Recipe {
  return updateStep(recipe, id, (step) => {
    const params = Object.entries(step.params).filter(([key]) => key !== param);
    if (fallback === undefined || !same(value, fallback)) {
      params.push([param, value]);
    }
    return { ...step, params: Object.fromEntries(params) };
  });
}

export function removeStep(recipe: Recipe, id: string): Recipe {
  return { ...recipe, steps: recipe.steps.filter((step) => step.id !== id) };
}

export function moveStep(recipe: Recipe, id: string, by: number): Recipe {
  const from = recipe.steps.findIndex((step) => step.id === id);
  const to = from + by;
  if (from < 0 || to < 0 || to >= recipe.steps.length) {
    return recipe;
  }
  const steps = [...recipe.steps];
  const [step] = steps.splice(from, 1);
  if (step !== undefined) {
    steps.splice(to, 0, step);
  }
  return { ...recipe, steps };
}

/** The value step `id` has for `param`: set, or the schema's default. */
export function paramValue(step: Step, schema: NodeSchema | undefined, param: string): JsonValue {
  if (param in step.params) {
    return step.params[param] ?? null;
  }
  return schema?.params.find((spec) => spec.id === param)?.default ?? null;
}
