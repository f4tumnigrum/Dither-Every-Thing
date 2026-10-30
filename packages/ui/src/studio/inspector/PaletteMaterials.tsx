import type { JsonValue, PaletteInfo } from "@dither/protocol";
import { Minus, Plus } from "lucide-react";
import { useState } from "react";
import { Button } from "../../components/button";
import { cn } from "../../lib/utils";
import { paletteColors } from "../tint";
import { useStudioText } from "../text";
import { Material } from "./MethodPicker";

const shownAtFirst = 8;
const maxCustom = 32;

function CustomColors({
  colors,
  label,
  onChange,
}: {
  readonly colors: readonly string[];
  readonly label: string;
  readonly onChange: (colors: readonly string[]) => void;
}) {
  const t = useStudioText().inspector;
  return (
    <div className="flex flex-wrap items-center gap-1 px-1">
      {colors.map((color, k) => (
        <label
          key={`${String(k)}-${color}`}
          className="relative size-6 rounded-[5px] ring-1 ring-foreground/15 has-[input:focus-visible]:ring-2 has-[input:focus-visible]:ring-ring"
          style={{ backgroundColor: color }}
        >
          <input
            type="color"
            aria-label={`${label} ${String(k + 1)}`}
            value={color}
            className="absolute inset-0 cursor-pointer opacity-0"
            onChange={(event) => {
              onChange(colors.map((c, j) => (j === k ? event.target.value : c)));
            }}
          />
        </label>
      ))}
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={t.addColor}
        title={t.addColor}
        disabled={colors.length >= maxCustom}
        onClick={() => {
          onChange([...colors, colors.at(-1) ?? "#808080"]);
        }}
      >
        <Plus />
      </Button>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={t.removeColor}
        title={t.removeColor}
        disabled={colors.length <= 2}
        onClick={() => {
          onChange(colors.slice(0, -1));
        }}
      >
        <Minus />
      </Button>
    </div>
  );
}

/**
 * Palettes as materials: every built-in palette as its own grain, then the colors the step lists
 * itself. Choosing one re-dithers the work, and with the artwork setting on, the interface too.
 */
export function PaletteMaterials({
  label,
  value,
  palettes,
  onChange,
}: {
  readonly label: string;
  readonly value: JsonValue;
  readonly palettes: readonly PaletteInfo[];
  readonly onChange: (value: JsonValue) => void;
}) {
  const t = useStudioText().inspector;
  const [all, setAll] = useState(false);
  const custom = Array.isArray(value) ? (paletteColors(value, palettes) ?? []) : null;
  const current = typeof value === "string" ? value : null;
  const index = palettes.findIndex((palette) => palette.name === current);
  const shown = all || index >= shownAtFirst ? palettes : palettes.slice(0, shownAtFirst);
  const fromCurrent = paletteColors(value, palettes) ?? ["#000000", "#ffffff"];
  return (
    <div className="flex min-w-0 flex-col gap-1.5 px-1.5 pb-1.5" role="group" aria-label={label}>
      <div className="grid grid-cols-2 gap-1">
        {shown.map((palette) => {
          const selected = palette.name === current;
          return (
            <button
              key={palette.name}
              type="button"
              aria-pressed={selected}
              title={palette.description}
              onClick={() => {
                onChange(palette.name);
              }}
              className={cn(
                "flex min-w-0 flex-col gap-1 rounded-lg bg-(--control) p-1.5 text-left outline-none transition-colors hover:bg-(--control-hover) focus-visible:ring-2 focus-visible:ring-ring/60",
                selected && "bg-background ring-2 ring-highlight hover:bg-background dark:bg-foreground/10",
              )}
            >
              <Material colors={palette.colors} className="h-3 w-full rounded-[2px]" />
              <span className="flex min-w-0 items-baseline gap-1">
                <span className="truncate text-ui-micro font-medium text-foreground/85">{palette.name}</span>
                <span className="ml-auto flex-none text-ui-nano text-muted-foreground tabular-nums">
                  {palette.colors.length}
                </span>
              </span>
            </button>
          );
        })}
        <button
          type="button"
          aria-pressed={custom !== null}
          onClick={() => {
            if (custom === null) {
              onChange([...fromCurrent].slice(0, maxCustom));
            }
          }}
          className={cn(
            "flex min-w-0 flex-col gap-1 rounded-lg bg-(--control) p-1.5 text-left outline-none transition-colors hover:bg-(--control-hover) focus-visible:ring-2 focus-visible:ring-ring/60",
            custom !== null && "bg-background ring-2 ring-highlight hover:bg-background dark:bg-foreground/10",
          )}
        >
          <Material colors={custom ?? fromCurrent} className="h-3 w-full rounded-[2px]" />
          <span className="truncate text-ui-micro font-medium text-foreground/85">{t.custom}</span>
        </button>
      </div>
      {palettes.length > shownAtFirst && !all && index < shownAtFirst ? (
        <button
          type="button"
          className="self-start rounded-md px-1 text-ui-micro text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/60"
          onClick={() => {
            setAll(true);
          }}
        >
          {t.more(palettes.length - shownAtFirst)}
        </button>
      ) : null}
      {custom === null ? null : (
        <CustomColors
          colors={custom}
          label={t.custom}
          onChange={(colors) => {
            onChange([...colors]);
          }}
        />
      )}
      <p className="px-1 text-ui-micro text-muted-foreground">{t.paletteHint}</p>
    </div>
  );
}
