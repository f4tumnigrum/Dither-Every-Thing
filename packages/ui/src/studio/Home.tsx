import { ImagePlus, LoaderCircle, Waves } from "lucide-react";
import { useEffect, useRef, useState, type DragEvent, type RefObject } from "react";
import { Button } from "../components/button";
import { navigate } from "../frame/route";
import { useReadable } from "../hooks/use-readable";
import { useStudio } from "./context";
import { isVideo, prepare } from "./motion/media";
import { Ocean } from "./sea/ocean";
import { useStudioText } from "./text";
import { useColorRefresh } from "./use-color-refresh";

function hasFiles(event: DragEvent): boolean {
  return event.dataTransfer.types.includes("Files");
}

/** The sea on its canvas, with `title` lettered into it, for as long as the canvas is there. */
function useOcean(canvas: RefObject<HTMLCanvasElement | null>, title: RefObject<HTMLElement | null>): Ocean | null {
  const [ocean, setOcean] = useState<Ocean | null>(null);
  useEffect(() => {
    const element = canvas.current;
    if (element === null) {
      return;
    }
    const made = new Ocean(element, title.current);
    setOcean(made);
    return () => {
      made.destroy();
      setOcean(null);
    };
  }, [canvas, title]);
  useColorRefresh(ocean);
  return ocean;
}

/**
 * Where a work begins: a sea of characters, schools of fish and the sharks that hunt them, after
 * ascii-sharks, with the name lettered into the clear water in the middle, in blocks of characters as
 * the sharks are; the heading on the page only holds its place. The water is the theme's background.
 * An image, an animation or a video dropped in, or a few seconds of the sea, becomes a work; the
 * workbench comes with it.
 */

/** The sea a work begins from: a few seconds of it, small enough to dither at a glance. */
const seaSeconds = 4;
const seaFps = 15;
const seaSide = 800;
export function Home() {
  const studio = useStudio();
  const text = useStudioText();
  const status = useReadable(studio.session.status);
  const [dropping, setDropping] = useState(false);
  const [busy, setBusy] = useState(false);
  /** How far a video or the sea has been brought in, from nought to one, while it is. */
  const [progress, setProgress] = useState<number | null>(null);
  const [failed, setFailed] = useState(false);
  const canvas = useRef<HTMLCanvasElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const depth = useRef(0);
  const ocean = useOcean(canvas, title);
  const unavailable = status.kind === "unavailable";

  /** Makes a work of what `made` gives, showing how far it has got. */
  const begin = async (
    made: (progress: (done: number, total: number) => void) => Promise<Blob | null>,
    name: string,
  ) => {
    setBusy(true);
    setFailed(false);
    try {
      const file = await made((done, total) => {
        setProgress(done / total);
      });
      setProgress(null);
      if (file !== null) {
        navigate({ kind: "work", id: await studio.create(file, name) });
      }
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
      setProgress(null);
    }
  };

  const take = (files: readonly File[]): void => {
    const file = files.find((candidate) => candidate.type.startsWith("image/") || isVideo(candidate)) ?? files[0];
    if (file !== undefined && !unavailable && !busy) {
      void begin((report) => prepare(file, report), file.name);
    }
  };

  return (
    <section
      aria-labelledby="home-title"
      className="@container relative min-h-0 flex-1 overflow-hidden bg-background select-none"
      onDragEnter={(event) => {
        if (hasFiles(event)) {
          event.preventDefault();
          depth.current += 1;
          setDropping(true);
        }
      }}
      onDragOver={(event) => {
        if (hasFiles(event)) {
          event.preventDefault();
          event.dataTransfer.dropEffect = unavailable || busy ? "none" : "copy";
        }
      }}
      onDragLeave={(event) => {
        if (hasFiles(event)) {
          depth.current = Math.max(0, depth.current - 1);
          setDropping(depth.current > 0);
        }
      }}
      onDrop={(event) => {
        event.preventDefault();
        depth.current = 0;
        setDropping(false);
        const box = event.currentTarget.getBoundingClientRect();
        ocean?.splash(event.clientX - box.left, event.clientY - box.top);
        take([...event.dataTransfer.files]);
      }}
    >
      <canvas ref={canvas} aria-hidden className="absolute inset-0 size-full touch-pan-y font-mono" />

      {/* In the clear water the sharks keep away from. */}
      <div className="pointer-events-none absolute inset-0 grid place-items-center px-6">
        <div className="pointer-events-auto flex flex-col items-center gap-5 text-center">
          {/* Big enough for each stroke to be a couple of cells wide, and on two lines. */}
          <h1
            ref={title}
            id="home-title"
            className="max-w-[6.4em] text-[clamp(64px,10cqw,160px)] leading-[0.95] font-extrabold tracking-tight text-balance text-transparent"
          >
            {text.wordmark}
          </h1>
          <div className="flex flex-wrap justify-center gap-2">
            <Button
              disabled={unavailable || busy}
              onClick={() => {
                input.current?.click();
              }}
            >
              {busy ? <LoaderCircle className="animate-spin" /> : <ImagePlus />}
              {text.home.open}
            </Button>
            <Button
              variant="outline"
              disabled={unavailable || busy || ocean === null}
              onClick={() => {
                if (ocean !== null) {
                  void begin(
                    (report) => ocean.record(seaSeconds, seaFps, seaSide, report),
                    `${text.home.sampleName}.png`,
                  );
                }
              }}
            >
              <Waves />
              {text.home.sample}
            </Button>
          </div>
          <p className="font-mono text-ui-caption text-muted-foreground">
            {unavailable ? text.engine.unavailable : text.home.hint}
          </p>
          <p role="status" className="text-ui-caption font-medium text-destructive empty:hidden">
            {failed ? text.home.failed : ""}
          </p>
        </div>
      </div>

      {busy ? (
        <p className="glass absolute top-3 right-3 flex items-center gap-1.5 rounded-full px-3 py-1.5 text-ui-caption font-medium text-foreground tabular-nums">
          <LoaderCircle className="size-3.5 animate-spin" aria-hidden />
          {progress === null ? text.stage.developing : text.home.bringing(Math.round(progress * 100))}
        </p>
      ) : null}

      {dropping ? (
        <div className="pointer-events-none absolute inset-3 grid place-items-center rounded-xl ring-2 ring-highlight ring-inset">
          <div className="glass flex flex-col items-center gap-1.5 rounded-2xl px-6 py-4 text-center">
            <ImagePlus className="size-5 text-foreground/70" aria-hidden />
            <p className="text-ui-title font-semibold text-foreground">{text.home.dropActive}</p>
            <p className="text-ui-caption text-muted-foreground">{text.home.formats}</p>
          </div>
        </div>
      ) : null}

      <input
        ref={input}
        type="file"
        accept="image/*,video/*"
        aria-label={text.home.open}
        className="hidden"
        tabIndex={-1}
        onChange={(event) => {
          take([...(event.target.files ?? [])]);
          event.target.value = "";
        }}
      />
    </section>
  );
}
