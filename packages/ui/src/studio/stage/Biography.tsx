import type { Picture } from "@dither/render";
import { useMemo, type ReactNode } from "react";
import { useReadable } from "../../hooks/use-readable";
import { cn } from "../../lib/utils";
import { isVariable } from "../algorithms";
import { biography, hexOf, luminance, type Space } from "../biography";
import { stepMethod } from "../describe";
import { paramValue, type Registry } from "../recipe";
import type { OpenWork } from "../studio";
import { useStudioText } from "../text";
import type { StageController } from "./controller";

const spaces: readonly Space[] = ["srgb", "linear", "oklab"];

function Swatch({ color }: { readonly color: string }) {
  return (
    <span
      className="inline-block size-3.5 flex-none rounded-[3px] ring-1 ring-foreground/20"
      style={{ backgroundColor: color }}
      aria-hidden
    />
  );
}

function Row({ label, children }: { readonly label: string; readonly children: ReactNode }) {
  return (
    <div className="grid min-h-6 grid-cols-[4.5rem_minmax(0,1fr)] items-center gap-2 px-2">
      <dt className="text-ui-micro text-muted-foreground">{label}</dt>
      <dd className="flex min-w-0 items-center gap-1.5 text-ui-caption text-foreground/85">{children}</dd>
    </div>
  );
}

function signed(value: number): string {
  const text = Math.abs(value).toFixed(2);
  return value > 0.005 ? `+${text}` : value < -0.005 ? `−${text}` : ` ${text}`;
}

/** The error a pixel carried, per channel: a bar left of the middle for too dark, right for too light. */
function ErrorBars({ error }: { readonly error: readonly [number, number, number] }) {
  const names = ["R", "G", "B"] as const;
  return (
    <span className="flex min-w-0 flex-1 flex-col gap-0.5 py-0.5">
      {error.map((value, k) => (
        <span key={names[k]} className="flex items-center gap-1.5 font-mono text-ui-nano text-muted-foreground">
          <span className="w-2">{names[k]}</span>
          <span className="relative h-1.5 flex-1 rounded-full bg-foreground/8">
            <span
              className="absolute top-0 h-full rounded-full bg-highlight"
              style={{
                left: `${String(50 + Math.min(0, value) * 50)}%`,
                width: `${String(Math.abs(value) * 50)}%`,
              }}
            />
            <span className="absolute top-[-2px] left-1/2 h-[10px] w-px bg-foreground/25" />
          </span>
          <span className="w-9 text-right tabular-nums">{signed(value)}</span>
        </span>
      ))}
    </span>
  );
}

/**
 * The biography of one pixel: the light that reached the quantizer there, the color it landed on,
 * the nearest color it could have been and what pushed it off, the threshold it met or the error it
 * passed on. Everything here is read from the frames on screen and the method's own numbers.
 */
export function BiographyCard({
  controller,
  open,
  output,
  before,
  registry,
}: {
  readonly controller: StageController;
  readonly open: OpenWork;
  readonly output: Picture | null;
  readonly before: Picture | null;
  readonly registry: Registry | null;
}) {
  const text = useStudioText();
  const t = text.biography;
  const state = useReadable(controller.state);
  const subject = state.pin ?? state.hover;
  const shown = output !== null && subject !== null && (state.pin !== null || state.stop >= 3);
  const quantizer = open.recipe.steps.find((step) => step.id === open.built?.quantizer);
  const schema = quantizer === undefined ? undefined : registry?.get(quantizer.kind);
  const method = quantizer === undefined ? null : stepMethod(quantizer, schema);
  const space = quantizer === undefined ? "srgb" : paramValue(quantizer, schema, "space");
  const serpentine = quantizer !== undefined && paramValue(quantizer, schema, "serpentine") === true;
  const x = subject?.x ?? 0;
  const y = subject?.y ?? 0;
  const life = useMemo(
    () =>
      shown
        ? biography(output, before, x, y, {
            algorithm: method,
            serpentine,
            space: spaces.find((candidate) => candidate === space) ?? "srgb",
          })
        : null,
    [shown, output, before, x, y, method, serpentine, space],
  );
  if (life === null || output === null) {
    return null;
  }
  const palette = output.palette;
  const nearest = life.nearest === null || palette === null ? null : (palette[life.nearest] ?? null);
  return (
    <aside
      aria-label={`${t.pixel} ${String(life.x)}, ${String(life.y)}`}
      className="glass absolute bottom-3 left-3 w-76 max-w-[calc(100%-1.5rem)] rounded-xl p-1 pb-1.5"
    >
      <div className="flex items-center gap-2 px-2 pt-1 pb-1">
        <span className="text-ui-nano font-medium tracking-wider text-muted-foreground uppercase">{t.pixel}</span>
        <span className="font-mono text-ui-caption text-foreground/90 tabular-nums">
          {life.x}, {life.y}
        </span>
        {life.family === null ? null : (
          <span className="ml-auto rounded-md bg-(--control) px-1.5 py-0.5 text-ui-nano text-muted-foreground">
            {text.families[life.family]}
          </span>
        )}
      </div>
      <dl className="flex flex-col">
        {life.light === null ? null : (
          <Row label={t.light}>
            <Swatch color={hexOf(life.light)} />
            <span className="truncate">{t.brightness(Math.round(luminance(life.light) * 100))}</span>
          </Row>
        )}
        <Row label={t.landed}>
          <Swatch color={life.color} />
          <span className="truncate font-mono text-ui-micro">
            {life.index === null ? life.color : `${t.index(life.index)} · ${life.color}`}
          </span>
        </Row>
        {nearest === null || life.nearest === null ? null : (
          <Row label={t.nearest}>
            <Swatch color={nearest} />
            <span className={cn("text-pretty", life.nearest !== life.index && "text-foreground")}>
              {life.nearest === life.index ? t.same : t.pushed}
            </span>
          </Row>
        )}
        {life.error === null ? null : (
          <Row label={t.error}>
            <ErrorBars error={life.error} />
          </Row>
        )}
        {life.threshold === null ? null : (
          <Row label={t.threshold}>
            <span className="relative h-1.5 w-16 flex-none rounded-full bg-foreground/8">
              <span
                className="absolute inset-y-0 left-0 rounded-full bg-highlight"
                style={{ width: `${String(((life.threshold.rank + 0.5) / life.threshold.of) * 100)}%` }}
              />
            </span>
            <span className="truncate">{t.rank(life.threshold.rank, life.threshold.of)}</span>
          </Row>
        )}
        {life.kernel === null && (method === null || !isVariable(method)) ? null : (
          <Row label={t.passes}>
            <span className="text-pretty">
              {life.kernel === null ? t.variable : t.taps(life.kernel.taps.length)}
              {life.direction === -1 ? ` · ${t.serpentineLeft}` : ""}
            </span>
          </Row>
        )}
      </dl>
      {life.family === null ? null : (
        <p className="px-2 pt-1 text-ui-micro text-pretty text-muted-foreground">{text.familyNotes[life.family]}</p>
      )}
    </aside>
  );
}
