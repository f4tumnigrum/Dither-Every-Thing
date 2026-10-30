import { Image as ImageIcon, ImagePlus, LoaderCircle, Moon, Sun, SunMoon, Trash2 } from "lucide-react";
import { useRef, useState, type DragEvent } from "react";
import { Button } from "../../components/button";
import { Switch } from "../../components/switch";
import { Tooltip, TooltipContent, TooltipTrigger } from "../../components/tooltip";
import { useMediaQuery } from "../../frame/media";
import { cn } from "../../lib/utils";
import type { Imported, Wallpapers } from "../../platform";
import {
  fits,
  maxWallpapers,
  overlays,
  ranges,
  type AppearancePatch,
  type Scheme,
  type Wallpaper,
  type WallpaperImage,
  type WallpaperPatch,
} from "../../shell";
import { useText } from "../../text";
import { ControlRow, Disclosure, FocalPoint, RangeControl, Section, Segmented } from "../controls";
import { ConfirmDialog } from "../dialogs";

const percent = (value: number): string => `${String(Math.round(value * 100))}%`;
const pixels = (value: number): string => `${String(value)}px`;

function hasFiles(event: DragEvent): boolean {
  return event.dataTransfer.types.includes("Files");
}

function Thumbnail({
  image,
  url,
  selected,
  inLight,
  inDark,
  busy,
  onSelect,
  onRemove,
}: {
  readonly image: WallpaperImage;
  readonly url: string | null;
  readonly selected: boolean;
  readonly inLight: boolean;
  readonly inDark: boolean;
  readonly busy: boolean;
  readonly onSelect: () => void;
  readonly onRemove: () => void;
}) {
  const t = useText().look.wallpaper;
  return (
    <div className="group/thumb relative min-w-0" data-testid="wallpaper-thumbnail">
      <button
        type="button"
        aria-label={t.use(image.name)}
        aria-pressed={selected}
        disabled={busy}
        onClick={onSelect}
        className={cn(
          "relative block aspect-[16/10] w-full overflow-hidden rounded-lg bg-(--control) ring-1 ring-foreground/10 outline-none transition-shadow duration-150 focus-visible:ring-2 focus-visible:ring-ring",
          selected && "ring-2 ring-highlight focus-visible:ring-highlight",
        )}
      >
        {url === null ? null : (
          <img
            src={url}
            alt=""
            loading="lazy"
            decoding="async"
            draggable={false}
            className="block size-full object-cover transition-transform duration-200 group-hover/thumb:scale-[1.02]"
          />
        )}
        <span className="absolute bottom-1.5 left-1.5 flex gap-1">
          {inLight ? (
            <span
              className="grid size-5 place-items-center rounded-full bg-white/90 text-black/75 shadow-sm"
              title={t.inLight}
            >
              <Sun className="size-3" aria-label={t.inLight} />
            </span>
          ) : null}
          {inDark ? (
            <span
              className="grid size-5 place-items-center rounded-full bg-black/80 text-white/90 shadow-sm"
              title={t.inDark}
            >
              <Moon className="size-3" aria-label={t.inDark} />
            </span>
          ) : null}
        </span>
      </button>
      <span className="mx-1 mt-1 block truncate text-ui-micro text-muted-foreground" title={image.name}>
        {image.name}
      </span>
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              variant="secondary"
              size="icon-xs"
              aria-label={t.remove}
              disabled={busy}
              onClick={onRemove}
              className="absolute top-1.5 right-1.5 bg-popover/90 text-foreground/70 opacity-0 shadow-sm backdrop-blur-sm transition-opacity group-focus-within/thumb:opacity-100 group-hover/thumb:opacity-100 hover:text-destructive"
            />
          }
        >
          <Trash2 />
        </TooltipTrigger>
        <TooltipContent side="top">{t.remove}</TooltipContent>
      </Tooltip>
    </div>
  );
}

function Library({
  wallpaper,
  wallpapers,
  target,
  busy,
  onTarget,
  onAssign,
  onRemove,
  onClear,
}: {
  readonly wallpaper: Wallpaper;
  readonly wallpapers: Wallpapers;
  readonly target: Scheme;
  readonly busy: boolean;
  readonly onTarget: (target: Scheme) => void;
  readonly onAssign: (id: string | null) => void;
  readonly onRemove: (id: string) => void;
  readonly onClear: () => void;
}) {
  const t = useText().look.wallpaper;
  const assigned = target === "light" ? wallpaper.light : wallpaper.dark;
  const darkImage = wallpaper.dark ?? wallpaper.light;
  return (
    <div className="mx-[3px] min-w-0 rounded-lg bg-foreground/[0.025] p-1">
      <div className="flex min-w-0 items-center gap-2 p-1">
        <Segmented<Scheme>
          label={t.assignment}
          value={target}
          disabled={busy}
          options={[
            { value: "light", label: t.forLight },
            { value: "dark", label: t.forDark },
          ]}
          onValueChange={onTarget}
        />
        <span className="ms-auto text-ui-caption text-muted-foreground tabular-nums">
          {`${String(wallpaper.images.length)}/${String(maxWallpapers)}`}
        </span>
        <Button variant="ghost" size="xs" disabled={busy} onClick={onClear}>
          <Trash2 data-icon="inline-start" />
          {t.clear}
        </Button>
      </div>
      <div className="grid min-w-0 grid-cols-[repeat(auto-fill,minmax(118px,1fr))] gap-x-2.5 gap-y-2 p-1.5">
        {target === "dark" ? (
          <div className="min-w-0">
            <button
              type="button"
              aria-pressed={wallpaper.dark === null}
              disabled={busy}
              onClick={() => {
                onAssign(null);
              }}
              className={cn(
                "flex aspect-[16/10] w-full flex-col items-center justify-center gap-1.5 rounded-lg bg-(--control) text-ui-caption text-muted-foreground ring-1 ring-foreground/10 outline-none transition-[color,box-shadow] duration-150 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring",
                wallpaper.dark === null && "text-foreground ring-2 ring-highlight focus-visible:ring-highlight",
              )}
            >
              <SunMoon className="size-[18px]" aria-hidden />
              {t.sameAsLight}
            </button>
          </div>
        ) : null}
        {wallpaper.images.map((image) => (
          <Thumbnail
            key={image.id}
            image={image}
            url={wallpapers.url(image, "thumb")}
            selected={assigned === image.id}
            inLight={wallpaper.light === image.id}
            inDark={darkImage === image.id}
            busy={busy}
            onSelect={() => {
              onAssign(image.id);
            }}
            onRemove={() => {
              onRemove(image.id);
            }}
          />
        ))}
      </div>
    </div>
  );
}

export function WallpaperSection({
  wallpaper,
  wallpapers,
  preview,
  commit,
}: {
  readonly wallpaper: Wallpaper;
  readonly wallpapers: Wallpapers;
  readonly preview: (patch: AppearancePatch | null) => void;
  readonly commit: (patch: AppearancePatch) => void;
}) {
  const t = useText().look.wallpaper;
  const dark = useMediaQuery("(prefers-color-scheme: dark)");
  const contrast = useMediaQuery("(prefers-contrast: more), (forced-colors: active)", false);
  const [target, setTarget] = useState<Scheme>(dark ? "dark" : "light");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [removal, setRemoval] = useState<string | null>(null);
  const [dropping, setDropping] = useState(false);
  const depth = useRef(0);
  const images = wallpaper.images;
  const empty = images.length === 0;
  const full = images.length >= maxWallpapers;

  const change = (patch: WallpaperPatch): void => {
    commit({ wallpaper: patch });
  };
  const show = (patch: WallpaperPatch): void => {
    preview({ wallpaper: patch });
  };

  const bring = async (work: () => Promise<Imported>): Promise<void> => {
    setBusy(true);
    setStatus("");
    try {
      const result = await work();
      if (result.added + result.skipped > 0) {
        setStatus(t.imported(result.added, result.skipped));
      }
    } catch {
      setStatus(t.failed);
    } finally {
      setBusy(false);
    }
  };

  const choose = (): void => {
    void bring(wallpapers.choose);
  };

  const drop = (event: DragEvent<HTMLElement>): void => {
    if (!hasFiles(event)) {
      return;
    }
    event.preventDefault();
    depth.current = 0;
    setDropping(false);
    const files = [...event.dataTransfer.files];
    if (busy || files.length === 0) {
      return;
    }
    if (full) {
      setStatus(t.full(maxWallpapers));
      return;
    }
    void bring(() => wallpapers.add(files));
  };

  const confirm = async (): Promise<void> => {
    const chosen = removal;
    if (chosen === null) {
      return;
    }
    setBusy(true);
    setStatus("");
    try {
      await (chosen === "all" ? wallpapers.clear() : wallpapers.remove(chosen));
      setRemoval(null);
    } catch {
      setStatus(t.failed);
    } finally {
      setBusy(false);
    }
  };

  const removalName = images.find((image) => image.id === removal)?.name ?? "";
  const add = (
    <Button variant="secondary" size="xs" disabled={busy || full} aria-busy={busy || undefined} onClick={choose}>
      {busy ? (
        <LoaderCircle data-icon="inline-start" className="animate-spin" />
      ) : (
        <ImagePlus data-icon="inline-start" />
      )}
      {t.add}
    </Button>
  );

  return (
    <>
      <Section
        icon={ImageIcon}
        title={t.title}
        description={t.description}
        action={empty ? undefined : add}
        data-testid="wallpaper-section"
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
            event.dataTransfer.dropEffect = full || busy ? "none" : "copy";
          }
        }}
        onDragLeave={(event) => {
          if (hasFiles(event)) {
            depth.current = Math.max(0, depth.current - 1);
            setDropping(depth.current > 0);
          }
        }}
        onDrop={drop}
      >
        {empty ? (
          <div className="mx-[3px] grid min-h-20 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-3 rounded-lg border border-dashed border-foreground/15 p-3">
            <span
              className="grid size-9 place-items-center rounded-lg bg-(--control) text-muted-foreground"
              aria-hidden
            >
              <ImageIcon className="size-4" />
            </span>
            <div className="min-w-0">
              <strong className="block text-ui-body font-medium text-foreground/88">{t.emptyTitle}</strong>
              <span className="text-ui-caption text-muted-foreground">{t.emptyHint}</span>
            </div>
            {add}
          </div>
        ) : (
          <Library
            wallpaper={wallpaper}
            wallpapers={wallpapers}
            target={target}
            busy={busy}
            onTarget={setTarget}
            onAssign={(id) => {
              if (target === "dark") {
                change({ dark: id });
              } else if (id !== null) {
                change({ light: id });
              }
            }}
            onRemove={setRemoval}
            onClear={() => {
              setRemoval("all");
            }}
          />
        )}
        <p
          role="status"
          className={cn("px-2.5 text-ui-caption text-muted-foreground", status === "" ? "h-0" : "pt-1.5")}
        >
          {status}
        </p>
        {empty ? null : (
          <>
            <ControlRow
              title={t.show}
              description={contrast ? t.hidden : t.showHint}
              control={
                <Switch
                  size="sm"
                  checked={wallpaper.enabled}
                  aria-label={t.show}
                  onCheckedChange={(enabled) => {
                    change({ enabled });
                  }}
                />
              }
            />
            <ControlRow
              title={t.fit}
              description={t.fitHint}
              control={
                <Segmented
                  label={t.fit}
                  value={wallpaper.fit}
                  options={fits.map((fit) => ({ value: fit, label: t.fits[fit] }))}
                  onValueChange={(fit) => {
                    change({ fit });
                  }}
                />
              }
            />
            <ControlRow
              title={t.opacity}
              description={t.opacityHint}
              control={
                <RangeControl
                  value={wallpaper.opacity}
                  range={ranges.opacity}
                  label={t.opacity}
                  format={percent}
                  onPreview={(opacity) => {
                    show({ opacity });
                  }}
                  onCommit={(opacity) => {
                    change({ opacity });
                  }}
                />
              }
            />
            <Disclosure title={t.advanced} description={t.advancedHint}>
              <ControlRow
                title={t.focal}
                description={t.focalHint}
                muted={wallpaper.fit === "tile"}
                control={
                  <FocalPoint
                    x={wallpaper.x}
                    y={wallpaper.y}
                    disabled={wallpaper.fit === "tile"}
                    labels={{ group: t.focal, points: t.points }}
                    onChange={(x, y) => {
                      change({ x, y });
                    }}
                  />
                }
              />
              <ControlRow
                title={t.blur}
                description={t.blurHint}
                control={
                  <RangeControl
                    value={wallpaper.blur}
                    range={ranges.blur}
                    label={t.blur}
                    format={pixels}
                    onPreview={(blur) => {
                      show({ blur });
                    }}
                    onCommit={(blur) => {
                      change({ blur });
                    }}
                  />
                }
              />
              <ControlRow
                title={t.overlay}
                description={t.overlayHint}
                control={
                  <Segmented
                    label={t.overlay}
                    value={wallpaper.overlay}
                    options={overlays.map((overlay) => ({ value: overlay, label: t.overlays[overlay] }))}
                    onValueChange={(overlay) => {
                      change({ overlay });
                    }}
                  />
                }
              />
              <ControlRow
                title={t.tint}
                description={t.tintHint}
                muted={wallpaper.overlay === "none"}
                control={
                  <RangeControl
                    value={wallpaper.tint}
                    range={ranges.tint}
                    label={t.tint}
                    format={percent}
                    disabled={wallpaper.overlay === "none"}
                    onPreview={(tint) => {
                      show({ tint });
                    }}
                    onCommit={(tint) => {
                      change({ tint });
                    }}
                  />
                }
              />
            </Disclosure>
          </>
        )}
        {dropping ? (
          <div
            className="pointer-events-none absolute inset-0 z-10 grid place-items-center rounded-xl border-2 border-dashed border-highlight bg-background/85 backdrop-blur-[2px]"
            aria-hidden
          >
            <span className="flex items-center gap-2 text-ui-body font-medium text-foreground/85">
              <ImagePlus className="size-4" />
              {full ? t.full(maxWallpapers) : t.drop}
            </span>
          </div>
        ) : null}
      </Section>
      <ConfirmDialog
        open={removal !== null}
        icon={Trash2}
        title={removal === "all" ? t.clearTitle : t.removeTitle}
        description={removal === "all" ? t.clearHint(images.length) : t.removeHint(removalName)}
        cancel={t.cancel}
        confirm={removal === "all" ? t.clear : t.remove}
        busy={busy}
        onOpenChange={(open) => {
          if (!open && !busy) {
            setRemoval(null);
          }
        }}
        onConfirm={() => {
          void confirm();
        }}
      />
    </>
  );
}
