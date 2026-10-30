import type { JsonValue, NodeSchema, ParamSpec } from "@dither/protocol";
import {
  ArrowDown,
  ArrowUp,
  Ellipsis,
  Eye,
  EyeOff,
  Image as ImageIcon,
  Layers,
  Plus,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";
import { Fragment } from "react";
import { Button } from "../../components/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "../../components/dropdown-menu";
import { useReadable } from "../../hooks/use-readable";
import { cn } from "../../lib/utils";
import { Section } from "../../settings/controls";
import { useStudio } from "../context";
import { methodParam, nodeLabel, paramLabel, stepDetail, stepMethod } from "../describe";
import { presets } from "../presets";
import {
  accepts,
  addStep,
  animateParam,
  chainable,
  moveStep,
  paramValue,
  removeStep,
  setParam,
  updateStep,
  workingSize,
  type Animated,
  type Registry,
  type Step,
} from "../recipe";
import type { OpenWork } from "../studio";
import { useStudioText, type StudioText } from "../text";
import { Material, MethodPicker, Specimen } from "./MethodPicker";
import { PaletteMaterials } from "./PaletteMaterials";
import { ParamControl } from "./ParamControl";

/** Families of steps offered in the add menu, in the order a recipe usually runs. */
const familyOrder = [
  "tone",
  "filter",
  "edge",
  "geom",
  "resize",
  "palette",
  "halftone",
  "print",
  "text",
  "vector",
  "fx",
  "composite",
  "mask",
  "analysis",
];

function visible(spec: ParamSpec, step: Step, schema: NodeSchema): boolean {
  if (spec.hint === "hidden" || spec.type === "asset") {
    return false;
  }
  const when = spec.visible_when;
  if (when === undefined || when === null) {
    return true;
  }
  const [param, values] = when;
  const current = paramValue(step, schema, param);
  return values.some((value) => JSON.stringify(value) === JSON.stringify(current));
}

function StepGlyph({ step, schema }: { readonly step: Step; readonly schema: NodeSchema | undefined }) {
  const method = stepMethod(step, schema);
  if (method !== null) {
    return <Specimen algorithm={method} width={20} height={14} className="h-3.5 w-5 rounded-[2px]" />;
  }
  return <SlidersHorizontal className="size-3.5" aria-hidden />;
}

function AddStep({
  open,
  registry,
  text,
}: {
  readonly open: OpenWork;
  readonly registry: Registry;
  readonly text: StudioText;
}) {
  const studio = useStudio();
  const t = text.inspector;
  const at = open.selected === null ? 0 : open.recipe.steps.findIndex((step) => step.id === open.selected) + 1;
  const before = at === 0 ? null : open.recipe.steps[at - 1];
  const type =
    before === undefined || before === null ? "image" : (registry.get(before.kind)?.outputs[0]?.type ?? "image");
  const byFamily = new Map<string, NodeSchema[]>();
  for (const schema of registry.values()) {
    const family = schema.kind.split(".")[0] ?? "";
    if (familyOrder.includes(family) && chainable(schema)) {
      byFamily.set(family, [...(byFamily.get(family) ?? []), schema]);
    }
  }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            variant="ghost"
            size="xs"
            className="text-muted-foreground hover:text-foreground"
            aria-label={t.addStep}
          />
        }
      >
        <Plus />
        {t.addStep}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-48">
        {familyOrder.flatMap((family) => {
          const schemas = byFamily.get(family);
          if (schemas === undefined) {
            return [];
          }
          return [
            <DropdownMenuSub key={family}>
              <DropdownMenuSubTrigger>{text.nodeFamilies[family] ?? family}</DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="max-h-[min(28rem,70vh)] min-w-52 overflow-y-auto">
                {schemas
                  .map((schema) => ({ schema, label: nodeLabel(schema.kind, registry, text) }))
                  .sort((a, b) => a.label.localeCompare(b.label))
                  .map(({ schema, label }) => {
                    const fits = accepts(schema, type);
                    return (
                      <DropdownMenuItem
                        key={schema.kind}
                        disabled={!fits}
                        title={fits ? schema.description : t.cannotFollow}
                        onClick={() => {
                          const recipe = addStep(open.recipe, schema.kind, schema.version, at);
                          const added = recipe.steps[at];
                          studio.commit(recipe, { reveal: true, select: added?.id ?? null });
                        }}
                      >
                        {label}
                      </DropdownMenuItem>
                    );
                  })}
              </DropdownMenuSubContent>
            </DropdownMenuSub>,
          ];
        })}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function StepRow({
  open,
  step,
  index,
  registry,
  failure,
}: {
  readonly open: OpenWork;
  readonly step: Step;
  readonly index: number;
  readonly registry: Registry | null;
  readonly failure: string | null;
}) {
  const studio = useStudio();
  const text = useStudioText();
  const t = text.inspector;
  const schema = registry?.get(step.kind);
  const selected = open.selected === step.id;
  const label = nodeLabel(step.kind, registry, text);
  const last = open.recipe.steps.length - 1;
  return (
    <div
      role="listitem"
      className={cn(
        "group/step flex min-h-10 min-w-0 items-center gap-1 rounded-lg pr-1 transition-colors",
        selected ? "bg-(--row-selected)" : "hover:bg-(--row-hover)",
        step.bypass && "opacity-55",
      )}
    >
      <button
        type="button"
        aria-pressed={selected}
        onClick={() => {
          studio.select(step.id);
        }}
        className="flex min-w-0 flex-1 items-center gap-2.5 self-stretch rounded-lg px-2.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
      >
        <span
          className={cn("grid w-5 flex-none place-items-center text-foreground/60", selected && "text-highlight")}
          aria-hidden
        >
          <StepGlyph step={step} schema={schema} />
        </span>
        <span className="flex min-w-0 flex-col py-1">
          <span className={cn("truncate text-ui-body text-foreground/88", selected && "font-medium")}>{label}</span>
          <span className="truncate text-ui-micro text-muted-foreground">{stepDetail(step, registry, text)}</span>
        </span>
      </button>
      {failure === null ? null : (
        <span className="text-destructive" title={failure === "broken" ? t.broken : `${t.failed}: ${failure}`}>
          <TriangleAlert className="size-3.5" aria-label={failure === "broken" ? t.broken : t.failed} />
        </span>
      )}
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={`${step.bypass ? t.restore : t.bypass}: ${label}`}
        title={step.bypass ? t.restore : t.bypass}
        className="text-muted-foreground opacity-0 group-focus-within/step:opacity-100 group-hover/step:opacity-100 data-[bypass=true]:opacity-100"
        data-bypass={step.bypass}
        onClick={() => {
          studio.commit(
            updateStep(open.recipe, step.id, (s) => ({ ...s, bypass: !s.bypass })),
            { reveal: true },
          );
        }}
      >
        {step.bypass ? <EyeOff /> : <Eye />}
      </Button>
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              variant="ghost"
              size="icon-xs"
              aria-label={`${t.stepActions}: ${label}`}
              className="text-muted-foreground opacity-0 group-focus-within/step:opacity-100 group-hover/step:opacity-100 data-popup-open:opacity-100"
            />
          }
        >
          <Ellipsis />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="min-w-40">
          <DropdownMenuItem
            disabled={index === 0}
            onClick={() => {
              studio.commit(moveStep(open.recipe, step.id, -1), { reveal: true });
            }}
          >
            <ArrowUp />
            {t.moveUp}
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={index === last}
            onClick={() => {
              studio.commit(moveStep(open.recipe, step.id, 1), { reveal: true });
            }}
          >
            <ArrowDown />
            {t.moveDown}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            variant="destructive"
            onClick={() => {
              studio.commit(removeStep(open.recipe, step.id), { reveal: true });
            }}
          >
            <Trash2 />
            {t.remove}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

function RecipeSection({ open, registry }: { readonly open: OpenWork; readonly registry: Registry | null }) {
  const studio = useStudio();
  const text = useStudioText();
  const failures = useReadable(studio.failures);
  const t = text.inspector;
  const { source } = open.recipe;
  return (
    <Section
      icon={Layers}
      title={t.recipe}
      description={t.recipeHint}
      action={registry === null ? undefined : <AddStep open={open} registry={registry} text={text} />}
    >
      <div role="list" className="flex min-w-0 flex-col gap-px">
        <div
          role="listitem"
          className={cn("rounded-lg", open.selected === null ? "bg-(--row-selected)" : "hover:bg-(--row-hover)")}
        >
          <button
            type="button"
            aria-pressed={open.selected === null}
            onClick={() => {
              studio.select(null);
            }}
            className="flex min-h-10 w-full min-w-0 items-center gap-2.5 rounded-lg px-2.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
          >
            <span
              className={cn(
                "grid w-5 flex-none place-items-center text-foreground/60",
                open.selected === null && "text-highlight",
              )}
              aria-hidden
            >
              <ImageIcon className="size-3.5" />
            </span>
            <span className="flex min-w-0 flex-col py-1">
              <span className={cn("truncate text-ui-body text-foreground/88", open.selected === null && "font-medium")}>
                {source.name}
              </span>
              <span className="truncate text-ui-micro text-muted-foreground">
                {t.pixels(source.width, source.height)}
              </span>
            </span>
          </button>
        </div>
        {open.recipe.steps.map((step, index) => (
          <StepRow
            key={step.id}
            open={open}
            step={step}
            index={index}
            registry={registry}
            failure={failures.get(step.id) ?? null}
          />
        ))}
      </div>
    </Section>
  );
}

function SourceSection({ open }: { readonly open: OpenWork }) {
  const t = useStudioText().inspector;
  const { source } = open.recipe;
  const [width, height] = workingSize(source);
  return (
    <Section icon={ImageIcon} title={t.source} description={source.name}>
      <p className="px-2.5 pb-2 text-ui-caption text-muted-foreground">
        {t.pixels(source.width, source.height)}
        {width === source.width ? "" : ` · ${t.working(width, height)}`}
      </p>
    </Section>
  );
}

function StepSection({
  open,
  step,
  registry,
}: {
  readonly open: OpenWork;
  readonly step: Step;
  readonly registry: Registry;
}) {
  const studio = useStudio();
  const text = useStudioText();
  const catalog = useReadable(studio.session.catalog);
  const failures = useReadable(studio.failures);
  const t = text.inspector;
  const schema = registry.get(step.kind);
  if (schema === undefined) {
    return null;
  }
  const failure = failures.get(step.id) ?? null;
  const method = methodParam(schema);
  const change = (spec: ParamSpec, value: JsonValue, commit: boolean, reveal = false): void => {
    const next = setParam(open.recipe, step.id, spec.id, value, spec.default);
    if (commit) {
      studio.commit(next, { reveal });
    } else {
      studio.preview(next);
    }
  };
  const animate = (spec: ParamSpec, animated: Animated | null, commit: boolean): void => {
    const next = animateParam(open.recipe, step.id, spec.id, animated);
    if (commit) {
      studio.commit(next);
    } else {
      studio.preview(next);
    }
  };
  const specs = schema.params.filter((spec) => visible(spec, step, schema));
  const rest = specs.filter((spec) => spec.id !== method?.id && spec.type !== "palette");
  const palettes = specs.filter((spec) => spec.type === "palette");
  const groups: { name: string | null; specs: ParamSpec[] }[] = [];
  for (const spec of rest) {
    const name = spec.group ?? null;
    const last = groups.at(-1);
    if (last !== undefined && last.name === name) {
      last.specs.push(spec);
    } else {
      groups.push({ name, specs: [spec] });
    }
  }
  return (
    <>
      {failure === null ? null : (
        <p className="flex items-start gap-2 rounded-xl bg-destructive/8 px-3 py-2 text-ui-caption text-destructive ring-1 ring-destructive/20">
          <TriangleAlert className="mt-px size-3.5 flex-none" aria-hidden />
          {failure === "broken" ? t.broken : `${t.failed}: ${failure}`}
        </p>
      )}
      {method === null ? null : (
        <Section icon={Sparkles} title={t.method} description={nodeLabel(step.kind, registry, text)}>
          <MethodPicker
            label={t.method}
            value={stepMethod(step, schema) ?? ""}
            options={method.options}
            onChange={(value) => {
              change(method, value, true, true);
            }}
          />
        </Section>
      )}
      {palettes.map((spec) => (
        <Section key={spec.id} icon={Layers} title={paramLabel(spec, text)} description={spec.description}>
          <PaletteMaterials
            label={paramLabel(spec, text)}
            value={paramValue(step, schema, spec.id)}
            palettes={catalog?.palettes ?? []}
            onChange={(value) => {
              change(spec, value, true, true);
            }}
          />
        </Section>
      ))}
      <Section
        icon={SlidersHorizontal}
        title={method === null ? nodeLabel(step.kind, registry, text) : t.parameters}
        description={method === null ? schema.description : undefined}
      >
        {rest.length === 0 ? (
          <p className="px-2.5 pb-2 text-ui-caption text-muted-foreground">{t.noParameters}</p>
        ) : null}
        {groups.map((group, k) => (
          <Fragment key={`${group.name ?? ""}-${String(k)}`}>
            {group.name === null ? null : (
              <p className="px-2.5 pt-2 pb-0.5 text-ui-nano font-medium tracking-wider text-muted-foreground uppercase">
                {text.groups[group.name] ?? group.name}
              </p>
            )}
            {group.specs.map((spec) => (
              <ParamControl
                key={spec.id}
                spec={spec}
                label={paramLabel(spec, text)}
                description={spec.description}
                value={paramValue(step, schema, spec.id)}
                onChange={(value, commit) => {
                  change(spec, value, commit, spec.type === "enum" || spec.type === "bool");
                }}
                animated={step.animated?.[spec.id]}
                onAnimate={(animated, commit) => {
                  animate(spec, animated, commit);
                }}
              />
            ))}
          </Fragment>
        ))}
      </Section>
    </>
  );
}

function PresetSection({ registry }: { readonly registry: Registry | null }) {
  const studio = useStudio();
  const text = useStudioText();
  const t = text.inspector;
  return (
    <Section icon={Sparkles} title={t.presets} description={t.presetsHint}>
      <div className="grid grid-cols-2 gap-1 px-1.5 pb-1.5">
        {presets.map((preset) => (
          <button
            key={preset.id}
            type="button"
            disabled={registry === null || preset.steps.some((step) => !registry.has(step.kind))}
            title={text.presetNotes[preset.id]}
            onClick={() => {
              studio.applyPreset(preset.id);
            }}
            className="flex min-w-0 flex-col gap-1 rounded-lg bg-(--control) p-1.5 text-left outline-none transition-colors hover:bg-(--control-hover) focus-visible:ring-2 focus-visible:ring-ring/60 disabled:opacity-45"
          >
            <Material colors={preset.colors} className="h-3 w-full rounded-[2px]" />
            <span className="truncate text-ui-micro font-medium text-foreground/85">{text.presets[preset.id]}</span>
          </button>
        ))}
      </div>
    </Section>
  );
}

/** The panel beside the stage: the recipe, the step in hand, and presets to start again from. */
export function Inspector({
  open,
  floating,
  onClose,
}: {
  readonly open: OpenWork;
  readonly floating: boolean;
  readonly onClose: () => void;
}) {
  const studio = useStudio();
  const text = useStudioText();
  const catalog = useReadable(studio.session.catalog);
  const registry = catalog?.nodes ?? null;
  const step = open.recipe.steps.find((candidate) => candidate.id === open.selected) ?? null;
  return (
    <aside
      aria-label={text.inspector.recipe}
      className={cn(
        "flex w-[22rem] min-w-0 flex-none flex-col overflow-y-auto border-l bg-(--canvas)",
        floating && "glass absolute inset-y-2 right-2 z-20 w-[min(22rem,calc(100%-1rem))] rounded-xl border-l-0",
      )}
    >
      {floating ? (
        <div className="flex justify-end px-2 pt-2">
          <Button variant="ghost" size="icon-xs" aria-label={text.toolbar.inspector} onClick={onClose}>
            <X />
          </Button>
        </div>
      ) : null}
      <div className="flex min-w-0 flex-col gap-2.5 p-2.5">
        <RecipeSection open={open} registry={registry} />
        {step === null ? <SourceSection open={open} /> : null}
        {step === null || registry === null ? null : (
          <StepSection key={step.id} open={open} step={step} registry={registry} />
        )}
        <PresetSection registry={registry} />
      </div>
    </aside>
  );
}
