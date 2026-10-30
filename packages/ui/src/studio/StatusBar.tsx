import { useReadable } from "../hooks/use-readable";
import { cn } from "../lib/utils";
import { useStudio } from "./context";
import type { EngineStatus } from "./session";
import type { StageController } from "./stage/controller";
import { useStudioText, type StudioText } from "./text";

function statusLabel(status: EngineStatus, text: StudioText): string {
  switch (status.kind) {
    case "unavailable":
      return text.engine.unavailable;
    case "connecting":
      return text.engine.connecting;
    case "offline":
      return text.engine.offline;
    case "ready":
      return text.engine.ready(status.version, status.threads);
  }
}

function Zoom({ controller }: { readonly controller: StageController }) {
  const text = useStudioText();
  const state = useReadable(controller.state);
  return <span className="tabular-nums">{text.status.zoom(Math.round(state.pixel * 100))}</span>;
}

/** The foot of the content card: whether the engine is there, how close the stage is, how long it took. */
export function StatusBar({ controller }: { readonly controller: StageController | null }) {
  const studio = useStudio();
  const text = useStudioText();
  const status = useReadable(studio.session.status);
  const rejected = useReadable(studio.session.rejected);
  const timings = useReadable(studio.timings);
  const computed = timings.filter((timing) => !timing.cached);
  const ms = computed.reduce((total, timing) => total + timing.ms, 0);
  return (
    <footer
      className="flex h-(--row) shrink-0 items-center gap-3 border-t px-3 text-ui-caption text-muted-foreground"
      data-testid="status"
    >
      <span className="flex min-w-0 items-center gap-1.5">
        <span
          className={cn(
            "size-1.5 flex-none rounded-[1px] bg-muted-foreground/50",
            status.kind === "ready" && "bg-highlight",
            status.kind === "offline" && "bg-destructive",
            status.kind === "connecting" && "animate-pulse",
          )}
          aria-hidden
        />
        <span className="truncate">{statusLabel(status, text)}</span>
      </span>
      {rejected === null ? null : <span className="truncate text-destructive">{text.engine.rejected(rejected)}</span>}
      <span className="flex-1" />
      {controller === null || timings.length === 0 ? null : (
        <span className="tabular-nums">{computed.length === 0 ? text.status.cached : text.status.took(ms)}</span>
      )}
      {controller === null ? null : <Zoom controller={controller} />}
    </footer>
  );
}
