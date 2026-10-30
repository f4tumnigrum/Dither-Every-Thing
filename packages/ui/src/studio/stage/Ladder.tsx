import { useReadable } from "../../hooks/use-readable";
import { cn } from "../../lib/utils";
import { useStudioText } from "../text";
import { stopIds } from "./camera";
import type { StageController } from "./controller";

/**
 * The powers of ten: five distances to stand at, from the whole history down to one pixel. The
 * square beside each grows as the stage comes closer, a grain seen at that distance.
 */
export function Ladder({ controller }: { readonly controller: StageController }) {
  const text = useStudioText();
  const state = useReadable(controller.state);
  const current = stopIds[state.stop] ?? "work";
  return (
    <nav
      aria-label={text.stage.ladder}
      className="glass absolute top-3 right-3 flex w-40 flex-col gap-px rounded-xl p-1 max-md:hidden"
    >
      <p className="px-2 pt-1 pb-0.5 text-ui-nano font-medium tracking-wider text-muted-foreground uppercase">
        {text.stage.ladder}
      </p>
      {stopIds.map((id, k) => {
        const here = state.stop === k;
        return (
          <button
            key={id}
            type="button"
            aria-current={here ? "step" : undefined}
            title={text.stage.notes[id]}
            onClick={() => {
              controller.goTo(k);
            }}
            className={cn(
              "flex h-7 items-center gap-2 rounded-lg px-2 text-left text-ui-label text-foreground/70 outline-none hover:bg-(--row-hover) focus-visible:ring-2 focus-visible:ring-ring/60",
              here && "bg-(--row-selected) font-medium text-foreground",
            )}
          >
            <span className="grid size-4 flex-none place-items-center" aria-hidden>
              <span
                className={cn("rounded-[1px] bg-current opacity-45", here && "bg-highlight opacity-100")}
                style={{ width: 2 + k * 2.5, height: 2 + k * 2.5 }}
              />
            </span>
            <span className="min-w-0 flex-1 truncate">{text.stage.stops[id]}</span>
            <kbd className="font-mono text-ui-nano text-muted-foreground/70">{k + 1}</kbd>
          </button>
        );
      })}
      <p className="px-2 pt-1 pb-1.5 text-ui-micro text-pretty text-muted-foreground">{text.stage.notes[current]}</p>
    </nav>
  );
}
