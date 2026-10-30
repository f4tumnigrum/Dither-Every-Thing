import type { EnumOption } from "@dither/protocol";
import { ChevronRight } from "lucide-react";
import { useEffect, useState } from "react";
import { cn } from "../../lib/utils";
import { familyOf, familyOrder, type Family } from "../algorithms";
import { materialSwatch, specimenMask } from "../specimen";
import { useStudioText } from "../text";
import { en } from "../text/en";

/** A method's specimen, in the color of the text around it. */
export function Specimen({
  algorithm,
  width,
  height,
  className,
}: {
  readonly algorithm: string;
  readonly width: number;
  readonly height: number;
  readonly className?: string;
}) {
  const [mask, setMask] = useState<string | null>(null);
  useEffect(() => {
    setMask(specimenMask(algorithm, width, height));
  }, [algorithm, width, height]);
  return (
    <span
      aria-hidden
      className={cn("block bg-current [image-rendering:pixelated]", className)}
      style={
        mask === null
          ? { opacity: 0.15 }
          : {
              maskImage: `url(${mask})`,
              maskSize: "100% 100%",
              WebkitMaskImage: `url(${mask})`,
              WebkitMaskSize: "100% 100%",
            }
      }
    />
  );
}

/** A palette as a material: its colors as a dithered ramp. */
export function Material({ colors, className }: { readonly colors: readonly string[]; readonly className?: string }) {
  const [swatch, setSwatch] = useState<string | null>(null);
  const key = colors.join(",");
  useEffect(() => {
    setSwatch(materialSwatch(key.split(","), 64, 12));
  }, [key]);
  return (
    <span
      aria-hidden
      className={cn("block bg-foreground/10 bg-size-[100%_100%] [image-rendering:pixelated]", className)}
      style={swatch === null ? undefined : { backgroundImage: `url(${swatch})` }}
    />
  );
}

/**
 * The methods as a sheet of specimens, one family open at a time: the one in use, or the one
 * last opened. Each tile shows the method's texture over a ramp from ink to paper.
 */
export function MethodPicker({
  label,
  value,
  options,
  onChange,
}: {
  readonly label: string;
  readonly value: string;
  readonly options: readonly EnumOption[];
  readonly onChange: (value: string) => void;
}) {
  const text = useStudioText();
  const current = familyOf(value);
  const [opened, setOpened] = useState<Family>(current);
  const groups = familyOrder
    .map((family) => ({ family, methods: options.filter((option) => familyOf(option.value) === family) }))
    .filter((group) => group.methods.length > 0);
  const note = text.methods[value] ?? text.familyNotes[current];
  return (
    <div className="flex min-w-0 flex-col gap-1 px-1.5 pb-1.5" role="group" aria-label={label}>
      {groups.map(({ family, methods }) => {
        const open = opened === family;
        return (
          <div key={family} className="flex min-w-0 flex-col">
            <button
              type="button"
              aria-expanded={open}
              onClick={() => {
                setOpened(open ? current : family);
              }}
              className="flex h-7 items-center gap-1.5 rounded-md px-1 text-left text-ui-micro font-medium text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/60"
            >
              <ChevronRight className={cn("size-3.5 transition-transform", open && "rotate-90")} aria-hidden />
              <span className="flex-1">{text.families[family]}</span>
              {family === current ? <span className="size-1.5 rounded-[1px] bg-highlight" aria-hidden /> : null}
              <span className="tabular-nums">{methods.length}</span>
            </button>
            {open ? (
              <div className="grid grid-cols-3 gap-1 pt-0.5 pb-1">
                {methods.map((method) => {
                  const selected = method.value === value;
                  return (
                    <button
                      key={method.value}
                      type="button"
                      aria-pressed={selected}
                      title={method.label}
                      onClick={() => {
                        onChange(method.value);
                      }}
                      className={cn(
                        "flex min-w-0 flex-col gap-1 rounded-lg bg-(--control) p-1.5 text-left text-foreground/75 outline-none transition-colors hover:bg-(--control-hover) hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/60",
                        selected &&
                          "bg-background text-foreground ring-2 ring-highlight hover:bg-background dark:bg-foreground/10",
                      )}
                    >
                      <Specimen
                        algorithm={method.value}
                        width={48}
                        height={16}
                        className={cn("h-4 w-full rounded-[2px]", selected && "text-highlight")}
                      />
                      <span className="truncate text-ui-micro">
                        {text.methodNames[method.value] ?? en.methodNames[method.value] ?? method.label}
                      </span>
                    </button>
                  );
                })}
              </div>
            ) : null}
          </div>
        );
      })}
      <p className="px-1 pt-0.5 text-ui-micro text-pretty text-muted-foreground">{note}</p>
    </div>
  );
}
