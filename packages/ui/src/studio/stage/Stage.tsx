import type { Picture } from "@dither/render";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { useMediaQuery } from "../../frame/media";
import { useReadable } from "../../hooks/use-readable";
import { cn } from "../../lib/utils";
import { kernelOf } from "../algorithms";
import { useStudio } from "../context";
import { nodeLabel, recipeCaption, stepDetail, stepMethod } from "../describe";
import { paramValue, sourceNode, type Registry } from "../recipe";
import type { OpenWork, Print, RevealCue } from "../studio";
import { useStudioText, type StudioText } from "../text";
import { useColorRefresh } from "../use-color-refresh";
import { BiographyCard } from "./Biography";
import { StageController, type StageCard, type StageModel } from "./controller";
import { Ladder } from "./Ladder";
import { Transport } from "./Transport";

interface Inputs {
  readonly open: OpenWork;
  readonly output: Picture | null;
  readonly before: Picture | null;
  readonly steps: ReadonlyMap<string, Picture>;
  readonly failures: ReadonlyMap<string, string>;
  readonly prints: readonly Print[];
  readonly reveal: RevealCue | null;
  readonly pending: boolean;
  readonly registry: Registry | null;
  readonly text: StudioText;
}

function stageModel({
  open,
  output,
  before,
  steps,
  failures,
  prints,
  reveal,
  pending,
  registry,
  text,
}: Inputs): StageModel {
  const targets = open.built?.targets ?? [];
  const byId = new Map(open.recipe.steps.map((step) => [step.id, step]));
  const { width, height } = open.recipe.source;
  const cards: StageCard[] = [
    {
      id: sourceNode,
      title: text.stage.source,
      detail: text.inspector.pixels(width, height),
      picture: steps.get(sourceNode) ?? null,
      selected: open.selected === null,
      failed: false,
    },
    ...targets.slice(0, -1).flatMap((target): StageCard[] => {
      const step = byId.get(target.step);
      return step === undefined
        ? []
        : [
            {
              id: step.id,
              title: nodeLabel(step.kind, registry, text),
              detail: stepDetail(step, registry, text),
              picture: steps.get(step.id) ?? null,
              selected: open.selected === step.id,
              failed: failures.has(step.id),
            },
          ];
    }),
  ];
  const quantizer = byId.get(open.built?.quantizer ?? "");
  const schema = quantizer === undefined ? undefined : registry?.get(quantizer.kind);
  const method = quantizer === undefined ? null : stepMethod(quantizer, schema);
  const last = byId.get(targets.at(-1)?.step ?? "");
  return {
    output,
    before,
    cards,
    prints,
    printLabel: (print) => recipeCaption(print.recipe, registry, text),
    title: last === undefined ? text.stage.source : nodeLabel(last.kind, registry, text),
    kernel: method === null ? null : kernelOf(method),
    serpentine: quantizer !== undefined && paramValue(quantizer, schema, "serpentine") === true,
    reveal,
    pending,
  };
}

/** Keys the stage answers while it has focus. */
function stageKey(controller: StageController, event: KeyboardEvent): boolean {
  if (event.metaKey || event.ctrlKey || event.altKey) {
    return false;
  }
  const stop = "12345".indexOf(event.key);
  if (stop >= 0) {
    controller.goTo(stop);
    return true;
  }
  const step = event.shiftKey ? 8 : 1;
  switch (event.key) {
    case "+":
    case "=":
      controller.zoom(1.6);
      return true;
    case "-":
    case "_":
      controller.zoom(1 / 1.6);
      return true;
    case "0":
      controller.goTo(2);
      return true;
    case "ArrowLeft":
      controller.nudge(-step, 0);
      return true;
    case "ArrowRight":
      controller.nudge(step, 0);
      return true;
    case "ArrowUp":
      controller.nudge(0, -step);
      return true;
    case "ArrowDown":
      controller.nudge(0, step);
      return true;
    case "Escape":
      controller.unpin();
      return true;
    default:
      return false;
  }
}

/** Reads the theme's colors again whenever the root's look changes, and once more after it settles. */
export function Stage({
  open,
  onController,
}: {
  readonly open: OpenWork;
  readonly onController: (controller: StageController | null) => void;
}) {
  const studio = useStudio();
  const text = useStudioText();
  const output = useReadable(studio.output);
  const before = useReadable(studio.before);
  const steps = useReadable(studio.steps);
  const failures = useReadable(studio.failures);
  const prints = useReadable(studio.prints);
  const reveal = useReadable(studio.reveal);
  const pending = useReadable(studio.pending);
  const clock = useReadable(studio.clock);
  const catalog = useReadable(studio.session.catalog);
  const registry = catalog?.nodes ?? null;
  const canvas = useRef<HTMLCanvasElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const [controller, setController] = useState<StageController | null>(null);
  const [touched, setTouched] = useState(false);

  const labels = useMemo(
    () => ({
      continuous: text.stage.continuous,
      discrete: text.stage.discrete,
      history: text.stage.history,
      historyEmpty: text.stage.historyEmpty,
    }),
    [text],
  );
  const labelsRef = useRef(labels);
  useEffect(() => {
    labelsRef.current = labels;
  }, [labels]);

  useEffect(() => {
    const element = canvas.current;
    if (element === null) {
      return;
    }
    const made = new StageController(element, labelsRef.current, {
      select: (id) => {
        studio.select(id === sourceNode ? null : id);
      },
      restore: (print) => {
        studio.restore(print);
      },
    });
    setController(made);
    onController(made);
    return () => {
      made.destroy();
      setController(null);
      onController(null);
    };
  }, [studio, onController]);

  useEffect(() => {
    controller?.setLabels(labels);
  }, [controller, labels]);

  useEffect(() => {
    const element = box.current;
    if (element === null || controller === null) {
      return;
    }
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect !== undefined) {
        controller.resize(rect.width, rect.height, window.devicePixelRatio || 1);
      }
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  }, [controller]);

  useColorRefresh(controller);

  // The ladder stands over the right of the stage where the window is wide enough to show it.
  const ladder = useMediaQuery("(min-width: 768px)");
  useEffect(() => {
    controller?.setInset(ladder ? 184 : 0);
  }, [controller, ladder]);

  const model = useMemo(
    () => stageModel({ open, output, before, steps, failures, prints, reveal, pending, registry, text }),
    [open, output, before, steps, failures, prints, reveal, pending, registry, text],
  );

  useEffect(() => {
    controller?.setModel(model);
  }, [controller, model]);

  useEffect(() => {
    if (controller === null) {
      return;
    }
    const update = (): void => {
      studio.watchSteps(controller.state.get().far);
    };
    update();
    const stop = controller.state.subscribe(update);
    return () => {
      stop();
      studio.watchSteps(false);
    };
  }, [controller, studio]);

  const failure = failures.get("*") ?? failures.get(open.built?.targets.at(-1)?.step ?? "") ?? null;

  return (
    <div
      ref={box}
      className="stage relative min-h-0 min-w-0 flex-1 overflow-hidden outline-none focus-visible:ring-1 focus-visible:ring-ring/40 focus-visible:ring-inset"
      tabIndex={0}
      aria-label={open.work.name}
      aria-roledescription={text.stage.ladder}
      onPointerDown={() => {
        setTouched(true);
      }}
      onWheel={() => {
        setTouched(true);
      }}
      onKeyDown={(event) => {
        if (controller !== null && stageKey(controller, event)) {
          event.preventDefault();
          setTouched(true);
        }
      }}
    >
      <canvas
        ref={canvas}
        className="absolute inset-0 size-full cursor-crosshair touch-none select-none data-[drag=bar]:cursor-ew-resize data-[drag=pan]:cursor-grabbing data-[over=bar]:cursor-ew-resize data-[over=card]:cursor-pointer"
      />
      {controller === null ? null : <Ladder controller={controller} />}
      {controller === null ? null : (
        <BiographyCard controller={controller} open={open} output={output} before={before} registry={registry} />
      )}
      {output === null && failure === null ? (
        <div className="pointer-events-none absolute inset-0 grid place-items-center">
          <p className="developing text-ui-caption font-medium tracking-wide text-muted-foreground uppercase">
            {text.stage.developing}
          </p>
        </div>
      ) : null}
      {failure === null || failure === "broken" ? null : (
        <p
          role="alert"
          className="glass absolute top-3 left-1/2 max-w-[min(32rem,80%)] -translate-x-1/2 rounded-lg px-3 py-1.5 text-ui-caption text-destructive"
        >
          {text.stage.failed}: {failure}
        </p>
      )}
      {/* The time takes the hint's place, for a work that moves. */}
      {clock.frames > 1 ? (
        <Transport open={open} />
      ) : (
        <p
          className={cn(
            "glass pointer-events-none absolute bottom-3 left-1/2 hidden -translate-x-1/2 rounded-full px-3 py-1 text-ui-micro whitespace-nowrap text-muted-foreground transition-opacity duration-500 md:block",
            touched && "opacity-0",
          )}
        >
          {text.stage.hint}
        </p>
      )}
    </div>
  );
}
