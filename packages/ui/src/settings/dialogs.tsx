import type { LucideIcon } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "../components/alert-dialog";
import { Button } from "../components/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "../components/dialog";
import { cn } from "../lib/utils";
import { headerCaption, headerIcon, headerRow, headerTitle } from "./controls";

const panel =
  "gap-0 rounded-xl bg-popover p-[3px] text-foreground shadow-xl ring-1 ring-foreground/10 forced-colors:border forced-colors:border-[CanvasText]";
const captionText = cn(headerCaption, "[overflow-wrap:anywhere]");
const footer = "flex min-w-0 flex-wrap items-center justify-end gap-1.5 px-2.5 pt-2 pb-2.5";

export function SettingsDialog({
  open,
  icon: Icon,
  title,
  description,
  actions,
  width = "md",
  children,
  onOpenChange,
}: {
  readonly open: boolean;
  readonly icon: LucideIcon;
  readonly title: string;
  readonly description?: string;
  readonly actions: ReactNode;
  readonly width?: "md" | "lg";
  readonly children: ReactNode;
  readonly onOpenChange: (open: boolean) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent showCloseButton={false} className={cn(panel, width === "lg" ? "sm:max-w-lg" : "sm:max-w-md")}>
        <div className={headerRow}>
          <span className={cn(headerIcon, "text-foreground/50")} aria-hidden>
            <Icon />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle className={headerTitle}>{title}</DialogTitle>
            {description === undefined ? null : (
              <DialogDescription className={captionText}>{description}</DialogDescription>
            )}
          </div>
        </div>
        <div className="flex min-w-0 flex-col gap-px">{children}</div>
        <div className={footer}>{actions}</div>
      </DialogContent>
    </Dialog>
  );
}

export function ConfirmDialog({
  open,
  icon: Icon,
  title,
  description,
  cancel,
  confirm,
  busy = false,
  onConfirm,
  onOpenChange,
}: {
  readonly open: boolean;
  readonly icon: LucideIcon;
  readonly title: string;
  readonly description: string;
  readonly cancel: string;
  readonly confirm: string;
  readonly busy?: boolean;
  readonly onConfirm: () => void;
  readonly onOpenChange: (open: boolean) => void;
}) {
  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent className={cn(panel, "max-w-[calc(100%-2rem)] sm:max-w-sm")}>
        <div className={headerRow}>
          <span className={cn(headerIcon, "text-destructive/80")} aria-hidden>
            <Icon />
          </span>
          <div className="min-w-0 flex-1">
            <AlertDialogTitle className={headerTitle}>{title}</AlertDialogTitle>
            <AlertDialogDescription className={cn(captionText, "text-pretty")}>{description}</AlertDialogDescription>
          </div>
        </div>
        <div className={footer}>
          <AlertDialogCancel variant="secondary" size="sm" disabled={busy}>
            {cancel}
          </AlertDialogCancel>
          <AlertDialogAction variant="destructive" size="sm" disabled={busy} onClick={onConfirm}>
            {confirm}
          </AlertDialogAction>
        </div>
      </AlertDialogContent>
    </AlertDialog>
  );
}

export function DialogButton({
  primary = false,
  ...props
}: Omit<ComponentProps<typeof Button>, "variant" | "size"> & { readonly primary?: boolean }) {
  return <Button variant={primary ? "default" : "secondary"} size="sm" {...props} />;
}
