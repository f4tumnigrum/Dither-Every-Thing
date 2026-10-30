import type { Picture } from "@dither/render";
import { Download } from "lucide-react";
import { useRef, useState } from "react";
import { useReadable } from "../hooks/use-readable";
import { ControlRow, Segmented } from "../settings/controls";
import { DialogButton, SettingsDialog } from "../settings/dialogs";
import { useStudio } from "./context";
import { ApngWriter } from "./motion/apng";
import { GifWriter } from "./motion/gif";
import { seconds } from "./motion/time";
import { pictureCanvas } from "./surface";
import { useStudioText } from "./text";

/** Canvases above this many pixels on a side fail in Chromium. */
const maxSide = 16384;
const scales = ["1", "2", "3", "4", "6", "8"] as const;
type Scale = (typeof scales)[number];
type Kind = "gif" | "apng" | "png";

function enlarged(picture: Picture, scale: number): HTMLCanvasElement | null {
  const canvas = document.createElement("canvas");
  canvas.width = picture.width * scale;
  canvas.height = picture.height * scale;
  const g = canvas.getContext("2d", { willReadFrequently: true });
  if (g === null) {
    return null;
  }
  g.imageSmoothingEnabled = false;
  g.drawImage(pictureCanvas(picture), 0, 0, canvas.width, canvas.height);
  return canvas;
}

/** A picture's palette indices, each pixel made `scale` pixels square. */
function enlargedIndices(picture: Picture, indices: Uint8Array, scale: number): Uint8Array {
  if (scale === 1) {
    return indices;
  }
  const width = picture.width * scale;
  const out = new Uint8Array(width * picture.height * scale);
  for (let y = 0; y < picture.height; y++) {
    const row = out.subarray(y * scale * width, (y * scale + 1) * width);
    for (let x = 0; x < picture.width; x++) {
      row.fill(indices[y * picture.width + x] ?? 0, x * scale, (x + 1) * scale);
    }
    for (let k = 1; k < scale; k++) {
      out.copyWithin((y * scale + k) * width, y * scale * width, (y * scale + 1) * width);
    }
  }
  return out;
}

function png(canvas: HTMLCanvasElement): Promise<Blob | null> {
  return new Promise((resolve) => {
    canvas.toBlob(resolve, "image/png");
  });
}

function fileName(name: string, extension: string): string {
  return `${name.replace(/[\\/:*?"<>|]+/g, " ").trim() || "dither"}.${extension}`;
}

/**
 * The result as a file, every pixel enlarged by a whole number so the grain stays sharp: a PNG, or
 * for a work that moves, every frame of its loop as a GIF (when it is in a palette) or an APNG.
 */
export function ExportDialog({
  open,
  name,
  picture,
  onOpenChange,
}: {
  readonly open: boolean;
  readonly name: string;
  readonly picture: Picture | null;
  readonly onOpenChange: (open: boolean) => void;
}) {
  const studio = useStudio();
  const t = useStudioText().export;
  const clock = useReadable(studio.clock);
  const [scale, setScale] = useState<Scale | null>(null);
  const [kind, setKind] = useState<Kind | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const running = useRef<AbortController | null>(null);
  const moving = clock.frames > 1;
  const paletted = picture?.indices != null && picture.palette != null && picture.palette.length <= 256;
  const kinds: readonly Kind[] = moving ? (paletted ? ["gif", "apng", "png"] : ["apng", "png"]) : ["png"];
  const format: Kind = kind !== null && kinds.includes(kind) ? kind : (kinds[0] ?? "png");
  const fitting = scales.filter(
    (candidate) => picture === null || Math.max(picture.width, picture.height) * Number(candidate) <= maxSide,
  );
  // The work's own pixel scale first, so the export matches the size the work is computed at.
  const natural = String(picture?.scale ?? 1);
  const chosen: Scale = scale ?? fitting.find((candidate) => candidate === natural) ?? fitting.at(-1) ?? "1";
  const factor = Number(chosen);
  const width = (picture?.width ?? 0) * factor;
  const height = (picture?.height ?? 0) * factor;

  /** Every frame of the loop, into a GIF or an APNG. */
  const animation = async (signal: AbortSignal): Promise<Blob | null> => {
    const held = 1 / seconds(clock.fps);
    // Made with the first frame, which tells the size and palette.
    const made: { gif: GifWriter | null; apng: ApngWriter | null } = { gif: null, apng: null };
    await studio.renderFrames(async (frame, index) => {
      setNote(t.rendering(index + 1, clock.frames));
      if (format === "gif" && frame.indices !== null && frame.palette !== null) {
        made.gif ??= new GifWriter(frame.width * factor, frame.height * factor, frame.palette);
        made.gif.add(enlargedIndices(frame, frame.indices, factor), frame.palette, held);
        // Lets the note paint between frames.
        await new Promise((resolve) => setTimeout(resolve, 0));
        return;
      }
      const canvas = enlarged(frame, factor);
      const g = canvas?.getContext("2d") ?? null;
      if (canvas === null || g === null) {
        throw new Error("too large");
      }
      made.apng ??= new ApngWriter(canvas.width, canvas.height, clock.frames);
      await made.apng.add(g.getImageData(0, 0, canvas.width, canvas.height).data, held);
    }, signal);
    return (made.gif ?? made.apng)?.finish() ?? null;
  };

  const run = async (action: (blob: Blob) => Promise<void>): Promise<void> => {
    if (picture === null) {
      return;
    }
    const controller = new AbortController();
    running.current = controller;
    setBusy(true);
    setNote(t.printing);
    try {
      let blob: Blob | null;
      if (format === "png") {
        const canvas = enlarged(picture, factor);
        blob = canvas === null ? null : await png(canvas);
      } else {
        studio.pause();
        blob = await animation(controller.signal);
      }
      if (blob === null) {
        setNote(t.tooLarge);
        return;
      }
      await action(blob);
    } catch (error) {
      setNote(error instanceof DOMException && error.name === "AbortError" ? "" : t.failed);
    } finally {
      running.current = null;
      setBusy(false);
    }
  };

  return (
    <SettingsDialog
      open={open}
      icon={Download}
      title={t.title}
      description={moving ? t.descriptionMoving : t.description}
      onOpenChange={(next) => {
        if (!next) {
          running.current?.abort();
        }
        setNote("");
        onOpenChange(next);
      }}
      actions={
        <>
          <span role="status" className="mr-auto px-1 text-ui-caption text-muted-foreground tabular-nums">
            {note}
          </span>
          <DialogButton
            disabled={busy || picture === null || format !== "png" || typeof ClipboardItem === "undefined"}
            onClick={() => {
              void run(async (blob) => {
                try {
                  await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
                  setNote(t.copied);
                } catch {
                  setNote("");
                }
              });
            }}
          >
            {t.copy}
          </DialogButton>
          <DialogButton
            primary
            disabled={busy || picture === null}
            onClick={() => {
              void run((blob) => {
                const url = URL.createObjectURL(blob);
                const link = document.createElement("a");
                link.href = url;
                link.download = fileName(name, format === "gif" ? "gif" : "png");
                link.click();
                setTimeout(() => {
                  URL.revokeObjectURL(url);
                }, 30_000);
                setNote("");
                onOpenChange(false);
                return Promise.resolve();
              });
            }}
          >
            {t.save(format)}
          </DialogButton>
        </>
      }
    >
      {moving ? (
        <ControlRow
          title={t.format}
          description={t.formatHint(format, clock.frames)}
          control={
            <Segmented
              label={t.format}
              value={format}
              disabled={busy}
              options={kinds.map((value) => ({ value, label: t.kinds[value] }))}
              onValueChange={setKind}
            />
          }
        />
      ) : null}
      <ControlRow
        title={t.scale}
        description={t.size(width, height)}
        control={
          <Segmented
            label={t.scale}
            value={chosen}
            disabled={busy}
            options={fitting.map((value) => ({ value, label: `${value}×` }))}
            onValueChange={setScale}
          />
        }
      />
    </SettingsDialog>
  );
}
