import type { JsonValue, ParamSpec } from "@dither/protocol";
import { Activity, Dices, RotateCcw, SquareFunction } from "lucide-react";
import { useRef, useState, type PointerEvent, type ReactNode } from "react";
import { Button } from "../../components/button";
import { Slider } from "../../components/slider";
import { Switch } from "../../components/switch";
import { ChoiceSelect, CodeField, Segmented, TextField } from "../../settings/controls";
import { cn } from "../../lib/utils";
import type { Animated } from "../recipe";
import { useStudioText } from "../text";

/** How a parameter changes: `commit` once a gesture ends, otherwise a preview while it goes on. */
export type Change = (value: JsonValue, commit: boolean) => void;

export interface ParamProps {
  readonly spec: ParamSpec;
  readonly label: string;
  readonly value: JsonValue;
  readonly onChange: Change;
  /** How the parameter changes over time, if it does. */
  readonly animated?: Animated | undefined;
  /** Sets how it changes over time, or with `null` makes it constant; numbers only. */
  readonly onAnimate?: ((animated: Animated | null, commit: boolean) => void) | undefined;
}

const units: Readonly<Record<string, string>> = { pixels: " px", percent: "%", degrees: "°", millimeters: " mm" };

function decimals(step: number): number {
  return step >= 1 ? 0 : Math.min(4, Math.max(0, Math.ceil(-Math.log10(step))));
}

function same(a: JsonValue, b: JsonValue): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

function asNumber(value: JsonValue, fallback: number): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

function first(value: number | readonly number[]): number {
  return typeof value === "number" ? value : (value[0] ?? 0);
}

/** A parameter's row: its name, then whatever sets it, beside or beneath. */
export function ParamRow({
  label,
  description,
  changed,
  onReset,
  inline,
  children,
}: {
  readonly label: string;
  readonly description?: string | undefined;
  readonly changed: boolean;
  readonly onReset: () => void;
  readonly inline?: ReactNode;
  readonly children?: ReactNode;
}) {
  const t = useStudioText().inspector;
  return (
    <div className="flex min-w-0 flex-col gap-1 rounded-lg px-2.5 py-1.5" data-slot="param-row">
      <div className="flex min-h-6 min-w-0 items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-ui-label text-foreground/85" title={description}>
          {label}
        </span>
        {changed ? (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={`${t.reset}: ${label}`}
            title={t.reset}
            className="text-muted-foreground hover:text-foreground"
            onClick={onReset}
          >
            <RotateCcw />
          </Button>
        ) : null}
        {inline}
      </div>
      {children}
    </div>
  );
}

/** A number's slider, its value beside its name. */
function NumberSlider({
  spec,
  label,
  value,
  onChange,
}: {
  readonly spec: ParamSpec & { type: "int" | "float" };
  readonly label: string;
  readonly value: number;
  readonly onChange: (value: number, commit: boolean) => void;
}) {
  const step = spec.type === "int" ? 1 : spec.step > 0 ? spec.step : (spec.max - spec.min) / 100;
  const log = spec.type === "float" && spec.log && spec.min > 0;
  // Logarithmic parameters move evenly in ratio: the slider runs over their logarithm.
  const toSlider = (v: number): number => (log ? Math.log(v) : v);
  const fromSlider = (p: number): number => {
    const raw = log ? Math.exp(p) : p;
    return snap(spec, raw);
  };
  return (
    <Slider
      value={[toSlider(value)]}
      min={toSlider(spec.min)}
      max={toSlider(spec.max)}
      step={log ? (toSlider(spec.max) - toSlider(spec.min)) / 400 : step}
      label={label}
      onValueChange={(next) => {
        onChange(fromSlider(first(next)), false);
      }}
      onValueCommitted={(next) => {
        onChange(fromSlider(first(next)), true);
      }}
    />
  );
}

function stepOf(spec: ParamSpec & { type: "int" | "float" }): number {
  return spec.type === "int" ? 1 : spec.step > 0 ? spec.step : (spec.max - spec.min) / 100;
}

/** `value` on the parameter's steps, within its range. */
function snap(spec: ParamSpec & { type: "int" | "float" }, value: number): number {
  const step = stepOf(spec);
  const snapped = Math.round(value / step) * step;
  return Number(Math.min(spec.max, Math.max(spec.min, snapped)).toFixed(decimals(step)));
}

/** There and back over the loop: `from` at its start and end, `to` halfway. */
export function sweep(from: number, to: number): Animated {
  return {
    keyed: [
      { at: 0, value: from },
      { at: 0.5, value: to },
      { at: 1, value: from },
    ],
  };
}

function keyedValue(animated: Animated, at: number, fallback: number): number {
  if (!("keyed" in animated)) {
    return fallback;
  }
  const key = animated.keyed.find((candidate) => candidate.at === at) ?? animated.keyed[0];
  return asNumber(key?.value ?? null, fallback);
}

function ExpressionField({
  value,
  label,
  onCommit,
}: {
  readonly value: string;
  readonly label: string;
  readonly onCommit: (value: string) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = (): void => {
    if (draft !== null && draft.trim() !== "" && draft !== value) {
      onCommit(draft.trim());
    }
    setDraft(null);
  };
  return (
    <TextField
      aria-label={label}
      className="font-mono"
      spellCheck={false}
      value={draft ?? value}
      onChange={(event) => {
        setDraft(event.target.value);
      }}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          commit();
        } else if (event.key === "Escape") {
          setDraft(null);
        }
      }}
    />
  );
}

function NumberRow({
  spec,
  label,
  value,
  description,
  onChange,
  animated,
  onAnimate,
}: ParamProps & { readonly spec: ParamSpec & { type: "int" | "float" }; readonly description?: string | undefined }) {
  const t = useStudioText().inspector;
  const [draft, setDraft] = useState<number | null>(null);
  const [draftTo, setDraftTo] = useState<number | null>(null);
  const step = stepOf(spec);
  const fallback = asNumber(spec.default, spec.min);
  const current = Math.min(spec.max, Math.max(spec.min, asNumber(value, fallback)));
  const unit = spec.unit === undefined ? "" : (units[spec.unit] ?? "");
  const format = (v: number): string => `${v.toFixed(decimals(step))}${unit}`;
  const canAnimate = onAnimate !== undefined && spec.animatable;
  const from = animated === undefined ? current : keyedValue(animated, 0, current);
  const to = animated === undefined ? current : keyedValue(animated, 0.5, current);
  const shownFrom = draft ?? from;
  const shownTo = draftTo ?? to;
  const expression = animated !== undefined && "expr" in animated ? animated.expr : null;

  const animate = canAnimate ? (
    <>
      {animated === undefined ? null : (
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label={expression === null ? t.asExpression : t.asSweep}
          title={expression === null ? t.asExpression : t.asSweep}
          className={cn("text-muted-foreground hover:text-foreground", expression !== null && "text-highlight")}
          onClick={() => {
            // The same swing as the sweep, once a second, as a start to write from.
            const digits = decimals(step) + 1;
            const middle = ((from + to) / 2).toFixed(digits);
            const swing = ((to - from) / 2).toFixed(digits);
            onAnimate(expression === null ? { expr: `${middle} + ${swing} * sin(t * TAU)` } : sweep(from, to), true);
          }}
        >
          <SquareFunction />
        </Button>
      )}
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={`${animated === undefined ? t.animate : t.still}: ${label}`}
        aria-pressed={animated !== undefined}
        title={animated === undefined ? t.animate : t.still}
        className={cn("text-muted-foreground hover:text-foreground", animated !== undefined && "text-highlight")}
        onClick={() => {
          if (animated !== undefined) {
            onAnimate(null, true);
            return;
          }
          // Towards whichever end is further, by half the range.
          const half = (spec.max - spec.min) / 2;
          const target = current <= spec.min + half ? current + half : current - half;
          onAnimate(sweep(current, snap(spec, target)), true);
        }}
      >
        <Activity />
      </Button>
    </>
  ) : null;

  return (
    <ParamRow
      label={label}
      description={description}
      changed={animated !== undefined || !same(value, spec.default)}
      onReset={() => {
        if (animated !== undefined) {
          onAnimate?.(null, true);
        }
        onChange(spec.default, true);
      }}
      inline={
        <>
          {expression === null ? (
            <output className="inline-flex h-5 min-w-10 items-center justify-end font-mono text-ui-micro text-muted-foreground tabular-nums">
              {animated === undefined ? format(shownFrom) : `${format(shownFrom)} ↔ ${format(shownTo)}`}
            </output>
          ) : null}
          {animate}
        </>
      }
    >
      {expression !== null ? (
        <ExpressionField
          label={label}
          value={expression}
          onCommit={(next) => {
            onAnimate?.({ expr: next }, true);
          }}
        />
      ) : (
        <>
          <NumberSlider
            spec={spec}
            label={animated === undefined ? label : `${label} · ${t.from}`}
            value={shownFrom}
            onChange={(v, commit) => {
              setDraft(commit ? null : v);
              if (animated === undefined) {
                onChange(v, commit);
              } else {
                onAnimate?.(sweep(v, to), commit);
              }
            }}
          />
          {animated === undefined ? null : (
            <NumberSlider
              spec={spec}
              label={`${label} · ${t.to}`}
              value={shownTo}
              onChange={(v, commit) => {
                setDraftTo(commit ? null : v);
                onAnimate?.(sweep(from, v), commit);
              }}
            />
          )}
        </>
      )}
    </ParamRow>
  );
}

function ColorControl({ label, value, onChange }: ParamProps) {
  const color = typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value) ? value : "#000000";
  return (
    <label className="relative flex h-6 items-center gap-1.5 rounded-md bg-(--control) pr-2 pl-1 hover:bg-(--control-hover) has-[input:focus-visible]:ring-2 has-[input:focus-visible]:ring-ring/50">
      <span className="size-4 rounded-[4px] ring-1 ring-foreground/15" style={{ backgroundColor: color }} aria-hidden />
      <span className="font-mono text-ui-micro text-muted-foreground uppercase">{color}</span>
      <input
        type="color"
        aria-label={label}
        value={color}
        className="absolute inset-0 cursor-pointer opacity-0"
        onChange={(event) => {
          onChange(event.target.value, true);
        }}
      />
    </label>
  );
}

function SeedControl({ label, value, onChange }: ParamProps) {
  const t = useStudioText().inspector;
  const seed = asNumber(value, 0);
  return (
    <>
      <span className="font-mono text-ui-micro text-muted-foreground tabular-nums">{seed}</span>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={`${t.random}: ${label}`}
        title={t.random}
        onClick={() => {
          onChange(Math.floor(Math.random() * 2 ** 31), true);
        }}
      >
        <Dices />
      </Button>
    </>
  );
}

function TextControl({ spec, label, value, onChange }: ParamProps & { readonly spec: ParamSpec & { type: "string" } }) {
  const [draft, setDraft] = useState<string | null>(null);
  const text = draft ?? (typeof value === "string" ? value : "");
  const done = (): void => {
    if (draft !== null) {
      onChange(draft, true);
      setDraft(null);
    }
  };
  const props = {
    "aria-label": label,
    value: text,
    onBlur: done,
  };
  return spec.multiline || spec.hint === "code" ? (
    <CodeField
      {...props}
      rows={3}
      onChange={(event) => {
        setDraft(event.target.value);
      }}
    />
  ) : (
    <TextField
      {...props}
      onChange={(event) => {
        setDraft(event.target.value);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          done();
        }
      }}
    />
  );
}

function Vec2Control({ spec, label, value, onChange }: ParamProps & { readonly spec: ParamSpec & { type: "vec2" } }) {
  const pair = Array.isArray(value) ? value : [0, 0];
  const [x, y] = [asNumber(pair[0] ?? 0, 0), asNumber(pair[1] ?? 0, 0)];
  const field = (axis: 0 | 1, current: number) => (
    <TextField
      type="number"
      aria-label={`${label} ${axis === 0 ? "x" : "y"}`}
      value={String(current)}
      min={spec.min}
      max={spec.max}
      step="any"
      className="w-full font-mono tabular-nums"
      onChange={(event) => {
        const next = Number(event.target.value);
        if (Number.isFinite(next)) {
          onChange(axis === 0 ? [next, y] : [x, next], true);
        }
      }}
    />
  );
  return (
    <div className="grid grid-cols-2 gap-1.5">
      {field(0, x)}
      {field(1, y)}
    </div>
  );
}

type Point = readonly [number, number];

function points(value: JsonValue): Point[] {
  if (!Array.isArray(value)) {
    return [
      [0, 0],
      [1, 1],
    ];
  }
  return value
    .filter((p): p is [number, number] => Array.isArray(p) && typeof p[0] === "number" && typeof p[1] === "number")
    .map(([px, py]) => [Math.min(1, Math.max(0, px)), Math.min(1, Math.max(0, py))] as const)
    .sort((a, b) => a[0] - b[0]);
}

/**
 * A tone curve: drag a point to bend it, click the line to add one, double-click a point to take it
 * away. The ends stay at the edges, so the curve always spans the whole range.
 */
function CurveControl({ label, value, onChange }: ParamProps) {
  const box = useRef<SVGSVGElement>(null);
  const [draft, setDraft] = useState<Point[] | null>(null);
  const [dragging, setDragging] = useState<number | null>(null);
  const curve = draft ?? points(value);
  const size = 100;
  const at = (event: PointerEvent): Point => {
    const rect = box.current?.getBoundingClientRect();
    if (rect === undefined) {
      return [0, 0];
    }
    return [
      Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width)),
      Math.min(1, Math.max(0, 1 - (event.clientY - rect.top) / rect.height)),
    ];
  };
  const move = (index: number, point: Point): Point[] => {
    const next = [...curve];
    const left = next[index - 1]?.[0] ?? 0;
    const right = next[index + 1]?.[0] ?? 1;
    const ends = index === 0 || index === next.length - 1;
    const x = ends ? (index === 0 ? 0 : 1) : Math.min(right - 0.01, Math.max(left + 0.01, point[0]));
    next[index] = [Number(x.toFixed(3)), Number(point[1].toFixed(3))];
    return next;
  };
  const path = curve
    .map(([px, py], k) => `${k === 0 ? "M" : "L"}${String(px * size)} ${String((1 - py) * size)}`)
    .join(" ");
  return (
    <svg
      ref={box}
      viewBox={`0 0 ${String(size)} ${String(size)}`}
      role="img"
      aria-label={label}
      className="aspect-square w-full touch-none rounded-md bg-(--control) text-foreground/80"
      onPointerDown={(event) => {
        if (event.target !== event.currentTarget) {
          return;
        }
        const point = at(event);
        const next = [...curve, point].sort((a, b) => a[0] - b[0]);
        setDraft(next);
        setDragging(next.indexOf(point));
        event.currentTarget.setPointerCapture(event.pointerId);
      }}
      onPointerMove={(event) => {
        if (dragging !== null) {
          const next = move(dragging, at(event));
          setDraft(next);
          onChange(
            next.map(([px, py]) => [px, py]),
            false,
          );
        }
      }}
      onPointerUp={() => {
        if (dragging !== null && draft !== null) {
          onChange(
            draft.map(([px, py]) => [px, py]),
            true,
          );
        }
        setDragging(null);
        setDraft(null);
      }}
    >
      {[0.25, 0.5, 0.75].map((g) => (
        <g key={g} className="text-foreground/10">
          <line x1={g * size} y1={0} x2={g * size} y2={size} stroke="currentColor" strokeWidth={0.5} />
          <line x1={0} y1={g * size} x2={size} y2={g * size} stroke="currentColor" strokeWidth={0.5} />
        </g>
      ))}
      <line x1={0} y1={size} x2={size} y2={0} stroke="currentColor" strokeOpacity={0.15} strokeWidth={0.5} />
      <path d={path} fill="none" stroke="var(--highlight)" strokeWidth={1.5} pointerEvents="none" />
      {curve.map(([px, py], k) => (
        <rect
          key={`${String(k)}-${String(px)}`}
          x={px * size - 3}
          y={(1 - py) * size - 3}
          width={6}
          height={6}
          className="cursor-grab fill-background stroke-current"
          strokeWidth={1.2}
          onPointerDown={(event) => {
            event.stopPropagation();
            event.currentTarget.ownerSVGElement?.setPointerCapture(event.pointerId);
            setDraft(curve);
            setDragging(k);
          }}
          onDoubleClick={() => {
            if (k > 0 && k < curve.length - 1) {
              const next = curve.filter((_, j) => j !== k);
              onChange(
                next.map(([x, y]) => [x, y]),
                true,
              );
            }
          }}
        />
      ))}
    </svg>
  );
}

function GradientControl({ label, value, onChange }: ParamProps) {
  const stops = Array.isArray(value)
    ? value.filter(
        (stop): stop is [number, string] =>
          Array.isArray(stop) && typeof stop[0] === "number" && typeof stop[1] === "string",
      )
    : [];
  const css = stops.map(([at, color]) => `${color} ${String(at * 100)}%`).join(", ");
  return (
    <div className="flex flex-col gap-1.5">
      <div
        className="h-4 rounded-md ring-1 ring-foreground/10"
        style={{ backgroundImage: stops.length > 1 ? `linear-gradient(to right, ${css})` : undefined }}
        aria-hidden
      />
      <div className="flex flex-wrap gap-1">
        {stops.map(([at, color], k) => (
          <label
            key={`${String(k)}-${String(at)}`}
            className="relative size-5 rounded-[5px] ring-1 ring-foreground/15 has-[input:focus-visible]:ring-2 has-[input:focus-visible]:ring-ring"
            style={{ backgroundColor: color }}
          >
            <input
              type="color"
              aria-label={`${label} ${String(Math.round(at * 100))}%`}
              value={color}
              className="absolute inset-0 cursor-pointer opacity-0"
              onChange={(event) => {
                onChange(
                  stops.map(([a, c], j) => [a, j === k ? event.target.value : c]),
                  true,
                );
              }}
            />
          </label>
        ))}
      </div>
    </div>
  );
}

function EnumControl({ spec, label, value, onChange }: ParamProps & { readonly spec: ParamSpec & { type: "enum" } }) {
  const current = typeof value === "string" ? value : typeof spec.default === "string" ? spec.default : "";
  const options = spec.options.map((option) => ({ value: option.value, label: option.label }));
  const short = options.length <= 3 && options.every((option) => option.label.length <= 9);
  return short ? (
    <Segmented
      label={label}
      value={current}
      options={options}
      onValueChange={(next) => {
        onChange(next, true);
      }}
    />
  ) : (
    <ChoiceSelect
      label={label}
      value={current}
      options={options}
      className="min-w-32"
      onValueChange={(next) => {
        onChange(next, true);
      }}
    />
  );
}

/** A generated control for one parameter, in a row with its name and a way back to the default. */
export function ParamControl(props: ParamProps & { readonly description?: string | undefined }) {
  const { spec, label, value, onChange, description } = props;
  const changed = !same(value, spec.default);
  const reset = (): void => {
    onChange(spec.default, true);
  };
  const row = (inline: ReactNode, block?: ReactNode) => (
    <ParamRow label={label} description={description} changed={changed} onReset={reset} inline={inline}>
      {block}
    </ParamRow>
  );
  switch (spec.type) {
    case "bool":
      return row(
        <Switch
          size="sm"
          aria-label={label}
          checked={value === true}
          onCheckedChange={(checked) => {
            onChange(checked, true);
          }}
        />,
      );
    case "int":
    case "float":
      return <NumberRow {...props} spec={spec} />;
    case "enum":
      return row(<EnumControl {...props} spec={spec} />);
    case "color":
      return row(<ColorControl {...props} />);
    case "seed":
      return row(<SeedControl {...props} />);
    case "string":
      return row(null, <TextControl {...props} spec={spec} />);
    case "vec2":
      return row(null, <Vec2Control {...props} spec={spec} />);
    case "curve":
      return row(null, <CurveControl {...props} />);
    case "gradient":
      return row(null, <GradientControl {...props} />);
    case "palette":
    case "asset":
      return null;
  }
}
