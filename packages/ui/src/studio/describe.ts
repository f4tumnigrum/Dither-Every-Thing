import type { JsonValue, NodeSchema, ParamSpec } from "@dither/protocol";
import { methodOf, methodParams } from "./algorithms";
import { paramValue, type Recipe, type Registry, type Step } from "./recipe";
import type { StudioText } from "./text";
import { en } from "./text/en";

/** A node kind's name in the interface's language, else the engine's. */
export function nodeLabel(kind: string, registry: Registry | null, text: StudioText): string {
  return text.nodes[kind] ?? registry?.get(kind)?.label ?? kind;
}

export function paramLabel(spec: ParamSpec, text: StudioText): string {
  return text.params[spec.id] ?? spec.label;
}

/** The parameter that picks a step's method, when it has one. */
export function methodParam(schema: NodeSchema | undefined): (ParamSpec & { type: "enum" }) | null {
  const id = schema === undefined ? undefined : methodParams[schema.kind];
  const spec = schema?.params.find((param) => param.id === id);
  return spec?.type === "enum" ? spec : null;
}

/** The method a step runs, by id, or null for steps that are not one of the classic methods. */
export function stepMethod(step: Step, schema: NodeSchema | undefined): string | null {
  const fallback = methodParam(schema)?.default;
  return methodOf(step.kind, step.params, fallback);
}

/** The engine's own words for a method, which describe it at length. */
export function methodDescription(method: string, schema: NodeSchema | undefined): string {
  return methodParam(schema)?.options.find((option) => option.value === method)?.label ?? method;
}

/** A method's short name, such as `Floyd–Steinberg`: the interface's, else the engine's. */
export function methodLabel(method: string, schema: NodeSchema | undefined, text: StudioText): string {
  return text.methodNames[method] ?? en.methodNames[method] ?? methodDescription(method, schema);
}

/** The palette a step names, in words: a built-in name, or how many colors it lists. */
export function paletteLabel(value: JsonValue, text: StudioText): string | null {
  if (typeof value === "string") {
    return value;
  }
  if (Array.isArray(value)) {
    return text.inspector.colors(value.length);
  }
  return null;
}

/** What a step does, in a few words: its method and palette, else its family. */
export function stepDetail(step: Step, registry: Registry | null, text: StudioText): string {
  const schema = registry?.get(step.kind);
  const method = stepMethod(step, schema);
  const palette =
    schema?.params.some((param) => param.id === "palette") === true ? paramValue(step, schema, "palette") : null;
  const parts = [
    method === null ? null : methodLabel(method, schema, text),
    palette === null ? null : paletteLabel(palette, text),
  ].filter((part): part is string => part !== null);
  if (parts.length > 0) {
    return parts.join(" · ");
  }
  const family = step.kind.split(".")[0] ?? "";
  return text.nodeFamilies[family] ?? family;
}

/** A print's caption on the contact sheet: what its last step was doing. */
export function recipeCaption(recipe: Recipe, registry: Registry | null, text: StudioText): string {
  const steps = recipe.steps.filter((step) => !step.bypass);
  const last = steps.at(-1);
  if (last === undefined) {
    return text.stage.source;
  }
  return stepDetail(last, registry, text);
}
