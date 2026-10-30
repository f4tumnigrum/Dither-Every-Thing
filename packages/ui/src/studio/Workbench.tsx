import { Columns2, Download, PanelRight, Redo2, ScanLine, Undo2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { useAppearance } from "../appearance/context";
import { Button } from "../components/button";
import { MainShell } from "../frame/Main";
import { useMediaQuery } from "../frame/media";
import { navigate } from "../frame/route";
import { TitleButton } from "../frame/TitleButton";
import { useReadable } from "../hooks/use-readable";
import { cn } from "../lib/utils";
import { shortcut, type Os } from "../shell";
import { useStudio } from "./context";
import { ExportDialog } from "./ExportDialog";
import { Inspector } from "./inspector/Inspector";
import { paramValue } from "./recipe";
import { Stage } from "./stage/Stage";
import type { StageController } from "./stage/controller";
import { StatusBar } from "./StatusBar";
import { useStudioText } from "./text";
import { applyTint, paletteColors, tintOf } from "./tint";

const inspectorKey = "dither.inspector";

function loadInspector(): boolean {
  try {
    return window.localStorage.getItem(inspectorKey) !== "closed";
  } catch {
    return true;
  }
}

function editable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || target.closest("input, textarea, select, [role='combobox'], [role='slider']") !== null)
  );
}

/** Lends the interface the palette of the work on screen, as the appearance settings allow. */
function useArtworkTint(): void {
  const studio = useStudio();
  const appearance = useAppearance();
  const { artwork } = useReadable(appearance);
  const output = useReadable(studio.output);
  const open = useReadable(studio.open);
  const catalog = useReadable(studio.session.catalog);
  const quantizer = open?.recipe.steps.find((step) => step.id === open.built?.quantizer);
  const schema = quantizer === undefined ? undefined : catalog?.nodes.get(quantizer.kind);
  const named =
    quantizer === undefined || schema?.params.some((param) => param.id === "palette") !== true
      ? undefined
      : paramValue(quantizer, schema, "palette");
  const colors = output?.palette ?? paletteColors(named, catalog?.palettes ?? []);
  const key = colors?.join(",") ?? "";
  const tint = useMemo(() => (key === "" ? null : tintOf(key.split(","))), [key]);
  useEffect(() => {
    applyTint(document.documentElement, artwork === "quiet" ? null : tint, artwork === "full");
  }, [tint, artwork]);
  useEffect(
    () => () => {
      applyTint(document.documentElement, null, false);
    },
    [],
  );
}

function keys(os: Os, accelerator: string): string {
  return shortcut(accelerator, os);
}

function WorkTitle({ name }: { readonly name: string }) {
  const studio = useStudio();
  const text = useStudioText();
  const [draft, setDraft] = useState<string | null>(null);
  if (draft === null) {
    return (
      <button
        type="button"
        title={text.works.rename}
        className="min-w-0 truncate rounded-md px-1 text-left outline-none hover:bg-foreground/5 focus-visible:ring-2 focus-visible:ring-ring/60"
        onDoubleClick={() => {
          setDraft(name);
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === "F2") {
            event.preventDefault();
            setDraft(name);
          }
        }}
      >
        {name}
      </button>
    );
  }
  const done = (save: boolean): void => {
    if (save) {
      studio.rename(draft);
    }
    setDraft(null);
  };
  return (
    <input
      aria-label={text.works.name}
      value={draft}
      maxLength={80}
      autoFocus
      className="h-6 w-64 min-w-0 rounded-md bg-(--control) px-1.5 text-ui-body font-semibold outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
      onChange={(event) => {
        setDraft(event.target.value);
      }}
      onBlur={() => {
        done(true);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          done(true);
        } else if (event.key === "Escape") {
          done(false);
        }
      }}
    />
  );
}

export interface WorkbenchProps {
  readonly id: string;
  readonly os: Os;
  readonly controls: ReactNode;
  readonly leading: boolean;
}

/** An open work: the stage that shows it, the inspector that changes it, and their tools. */
export function Workbench({ id, os, controls, leading }: WorkbenchProps) {
  const studio = useStudio();
  const text = useStudioText();
  const open = useReadable(studio.open);
  const output = useReadable(studio.output);
  const wide = useMediaQuery("(min-width: 960px)");
  const [missing, setMissing] = useState(false);
  const [inspector, setInspector] = useState(loadInspector);
  const [exporting, setExporting] = useState(false);
  const [controller, setController] = useState<StageController | null>(null);
  const shown = open?.work.id === id ? open : null;

  useEffect(() => {
    let live = true;
    setMissing(false);
    void studio.openWork(id).then((found) => {
      if (live && !found && studio.open.get()?.work.id !== id) {
        setMissing(true);
      }
    });
    return () => {
      live = false;
      studio.closeWork();
    };
  }, [studio, id]);

  useEffect(() => {
    if (shown !== null) {
      document.title = shown.work.name;
    }
  }, [shown]);

  useEffect(() => {
    try {
      window.localStorage.setItem(inspectorKey, inspector ? "open" : "closed");
    } catch {
      return;
    }
  }, [inspector]);

  useArtworkTint();

  useEffect(() => {
    const keydown = (event: KeyboardEvent): void => {
      if (editable(event.target) || event.altKey) {
        return;
      }
      const command = os === "mac" ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      const key = event.key.toLowerCase();
      if (command && key === "z") {
        event.preventDefault();
        if (event.shiftKey) {
          studio.redo();
        } else {
          studio.undo();
        }
      } else if (command && key === "y" && os !== "mac") {
        event.preventDefault();
        studio.redo();
      } else if (command && key === "e" && !event.shiftKey) {
        event.preventDefault();
        setExporting(true);
      } else if (key === " " && !command && !(event.target instanceof HTMLButtonElement)) {
        // Space plays and pauses a work that moves; on a button it presses the button.
        if (studio.clock.get().frames > 1) {
          event.preventDefault();
          studio.toggle();
        }
      } else if (!command && !event.metaKey && !event.ctrlKey && !event.shiftKey) {
        if (key === "," || key === ".") {
          studio.pause();
          studio.seek(studio.playhead.get() + (key === "," ? -1 : 1));
        } else if (key === "b") {
          controller?.toggleCompare();
        } else if (key === "s") {
          controller?.scan();
        } else if (key === "i") {
          setInspector((value) => !value);
        }
      }
    };
    window.addEventListener("keydown", keydown);
    return () => {
      window.removeEventListener("keydown", keydown);
    };
  }, [studio, os, controller]);

  const onController = useCallback((made: StageController | null) => {
    setController(made);
  }, []);

  const actions =
    shown === null ? null : (
      <div className="flex flex-none items-center gap-0.5">
        <TitleButton
          label={text.toolbar.undo}
          shortcut={keys(os, "Command+Z")}
          disabled={shown.past.length === 0}
          onClick={() => {
            studio.undo();
          }}
        >
          <Undo2 />
        </TitleButton>
        <TitleButton
          label={text.toolbar.redo}
          shortcut={keys(os, "Shift+Command+Z")}
          disabled={shown.future.length === 0}
          onClick={() => {
            studio.redo();
          }}
        >
          <Redo2 />
        </TitleButton>
        <span className="mx-1 h-4 w-px bg-foreground/10" aria-hidden />
        <TitleButton
          label={text.toolbar.compare}
          shortcut="B"
          onClick={() => {
            controller?.toggleCompare();
          }}
        >
          <Columns2 />
        </TitleButton>
        <TitleButton
          label={text.toolbar.scan}
          shortcut="S"
          onClick={() => {
            controller?.scan();
          }}
        >
          <ScanLine />
        </TitleButton>
        <TitleButton
          label={text.toolbar.export}
          shortcut={keys(os, "Command+E")}
          disabled={output === null}
          onClick={() => {
            setExporting(true);
          }}
        >
          <Download />
        </TitleButton>
        <TitleButton
          label={text.toolbar.inspector}
          shortcut="I"
          onClick={() => {
            setInspector((value) => !value);
          }}
        >
          <PanelRight className={cn(inspector && "text-foreground")} />
        </TitleButton>
      </div>
    );

  return (
    <MainShell
      controls={controls}
      leading={leading}
      title={shown === null ? "" : <WorkTitle key={shown.work.id} name={shown.work.name} />}
      actions={actions}
    >
      {shown === null ? (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
          {missing ? (
            <>
              <p className="text-ui-body text-muted-foreground">{text.works.missing}</p>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  navigate({ kind: "home" });
                }}
              >
                {text.works.home}
              </Button>
            </>
          ) : (
            <p className="developing text-ui-caption font-medium tracking-wide text-muted-foreground uppercase">
              {text.stage.developing}
            </p>
          )}
        </div>
      ) : (
        <div className="relative flex min-h-0 flex-1">
          <Stage open={shown} onController={onController} />
          {inspector ? (
            <Inspector
              open={shown}
              floating={!wide}
              onClose={() => {
                setInspector(false);
              }}
            />
          ) : null}
        </div>
      )}
      <StatusBar controller={shown === null ? null : controller} />
      <ExportDialog
        open={exporting && output !== null}
        name={shown?.work.name ?? ""}
        picture={output}
        onOpenChange={setExporting}
      />
    </MainShell>
  );
}
