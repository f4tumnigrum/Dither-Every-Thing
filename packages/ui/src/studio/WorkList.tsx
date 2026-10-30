import { Ellipsis, Images, PenLine, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button } from "../components/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../components/dropdown-menu";
import { navigate, pathOf, type Route } from "../frame/route";
import { useObjectUrl } from "../hooks/use-object-url";
import { useReadable } from "../hooks/use-readable";
import { cn } from "../lib/utils";
import { ControlRow, TextField } from "../settings/controls";
import { ConfirmDialog, DialogButton, SettingsDialog } from "../settings/dialogs";
import { useStudio } from "./context";
import type { Work } from "./library";
import { useStudioText, type StudioText } from "./text";

/** How long ago `time` was, in words. */
export function ago(time: number, now: number, text: StudioText): string {
  const minutes = Math.floor((now - time) / 60_000);
  if (minutes < 1) {
    return text.ago.now;
  }
  if (minutes < 60) {
    return text.ago.minutes(minutes);
  }
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? text.ago.hours(hours) : text.ago.days(Math.floor(hours / 24));
}

/** A work's latest result, small and with its pixels kept square. */
export function WorkThumb({ work, className }: { readonly work: Work; readonly className?: string }) {
  const url = useObjectUrl(work.thumb);
  return (
    <span className={cn("block overflow-hidden bg-(--control) ring-1 ring-foreground/10", className)} aria-hidden>
      {url === null ? null : (
        <img src={url} alt="" draggable={false} className="block size-full object-cover [image-rendering:pixelated]" />
      )}
    </span>
  );
}

function RenameDialog({ work, onClose }: { readonly work: Work | null; readonly onClose: () => void }) {
  const studio = useStudio();
  const t = useStudioText().works;
  const [name, setName] = useState("");
  const [shown, setShown] = useState<Work | null>(null);
  if (work !== shown) {
    setShown(work);
    setName(work?.name ?? "");
  }
  const save = (): void => {
    if (work !== null) {
      void studio.renameWork(work.id, name);
    }
    onClose();
  };
  return (
    <SettingsDialog
      open={work !== null}
      icon={PenLine}
      title={t.rename}
      onOpenChange={(open) => {
        if (!open) {
          onClose();
        }
      }}
      actions={
        <>
          <DialogButton onClick={onClose}>{t.cancel}</DialogButton>
          <DialogButton primary disabled={name.trim() === ""} onClick={save}>
            {t.save}
          </DialogButton>
        </>
      }
    >
      <ControlRow
        title={t.name}
        control={
          <TextField
            aria-label={t.name}
            value={name}
            maxLength={80}
            autoFocus
            className="w-56"
            onChange={(event) => {
              setName(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && name.trim() !== "") {
                save();
              }
            }}
          />
        }
      />
    </SettingsDialog>
  );
}

function WorkRow({
  work,
  selected,
  now,
  onRename,
  onRemove,
}: {
  readonly work: Work;
  readonly selected: boolean;
  readonly now: number;
  readonly onRename: () => void;
  readonly onRemove: () => void;
}) {
  const text = useStudioText();
  const route: Route = { kind: "work", id: work.id };
  return (
    <div className="group/work relative">
      <a
        href={pathOf(route)}
        aria-current={selected ? "page" : undefined}
        onClick={(event) => {
          event.preventDefault();
          navigate(route);
        }}
        className={cn(
          "flex h-11 w-full items-center gap-2.5 rounded-md px-2 pr-8 text-left outline-none select-none",
          "hover:bg-foreground/5 focus-visible:ring-2 focus-visible:ring-ring/60",
          selected && "bg-foreground/8 hover:bg-foreground/8 dark:bg-foreground/10",
        )}
      >
        <WorkThumb work={work} className={cn("size-7 flex-none rounded-[5px]", selected && "ring-highlight/60")} />
        <span className="flex min-w-0 flex-col">
          <span className={cn("truncate text-ui-body", selected && "font-medium")}>{work.name}</span>
          <span className="truncate text-ui-micro text-muted-foreground">
            {text.works.edited(ago(work.updated, now, text))}
          </span>
        </span>
      </a>
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              variant="ghost"
              size="icon-xs"
              aria-label={text.works.actions}
              className="absolute top-1/2 right-1.5 -translate-y-1/2 text-foreground/60 opacity-0 group-focus-within/work:opacity-100 group-hover/work:opacity-100 data-popup-open:opacity-100"
            />
          }
        >
          <Ellipsis />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="min-w-40">
          <DropdownMenuItem onClick={onRename}>
            <PenLine />
            {text.works.rename}
          </DropdownMenuItem>
          <DropdownMenuItem variant="destructive" onClick={onRemove}>
            <Trash2 />
            {text.works.remove}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

/** The works in the library, newest first, in the sidebar where sessions used to be. */
export function WorkList({ route }: { readonly route: Route }) {
  const studio = useStudio();
  const text = useStudioText();
  const works = useReadable(studio.works);
  const [renaming, setRenaming] = useState<Work | null>(null);
  const [removing, setRemoving] = useState<Work | null>(null);
  const [now] = useState(() => Date.now());
  if (works === null) {
    return null;
  }
  if (works.length === 0) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-0.5 px-4 pb-10 text-center">
        <Images className="mb-2 size-5 text-foreground/35" aria-hidden />
        <p className="text-ui-body font-medium text-foreground/70">{text.works.empty}</p>
        <p className="text-ui-caption text-muted-foreground">{text.works.emptyHint}</p>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-px">
      <p className="mt-1 mb-1 px-2 text-ui-micro font-medium text-muted-foreground">{text.works.title}</p>
      {works.map((work) => (
        <WorkRow
          key={work.id}
          work={work}
          now={now}
          selected={route.kind === "work" && route.id === work.id}
          onRename={() => {
            setRenaming(work);
          }}
          onRemove={() => {
            setRemoving(work);
          }}
        />
      ))}
      <RenameDialog
        work={renaming}
        onClose={() => {
          setRenaming(null);
        }}
      />
      <ConfirmDialog
        open={removing !== null}
        icon={Trash2}
        title={text.works.removeTitle(removing?.name ?? "")}
        description={text.works.removeBody}
        cancel={text.works.cancel}
        confirm={text.works.remove}
        onOpenChange={(open) => {
          if (!open) {
            setRemoving(null);
          }
        }}
        onConfirm={() => {
          const work = removing;
          setRemoving(null);
          if (work === null) {
            return;
          }
          if (route.kind === "work" && route.id === work.id) {
            navigate({ kind: "home" });
          }
          void studio.removeWork(work.id);
        }}
      />
    </div>
  );
}
