import type { LucideIcon } from "lucide-react";
import { cn } from "../lib/utils";

export interface SidebarRowProps {
  readonly icon: LucideIcon;
  readonly label: string;
  readonly href?: string;
  readonly selected?: boolean;
  /** A keyboard shortcut for the same thing, shown at the end of the row. */
  readonly shortcut?: string | null;
  readonly onSelect: () => void;
}

export function SidebarRow({ icon: Icon, label, href, selected = false, shortcut = null, onSelect }: SidebarRowProps) {
  const className = cn(
    "flex h-(--row) w-full items-center gap-2 rounded-md px-2 text-left text-ui-body outline-none select-none",
    "hover:bg-foreground/5 focus-visible:ring-2 focus-visible:ring-ring/60",
    selected && "bg-foreground/8 font-medium hover:bg-foreground/8 dark:bg-foreground/10",
  );
  const content = (
    <>
      <Icon className={cn("size-4 shrink-0 text-foreground/55", selected && "text-highlight")} aria-hidden />
      <span className="truncate">{label}</span>
      {shortcut === null ? null : (
        <span className="ml-auto pl-2 font-mono text-ui-micro text-muted-foreground/80" aria-hidden>
          {shortcut}
        </span>
      )}
    </>
  );
  if (href === undefined) {
    return (
      <button type="button" className={className} onClick={onSelect}>
        {content}
      </button>
    );
  }
  return (
    <a
      href={href}
      aria-current={selected ? "page" : undefined}
      className={className}
      onClick={(event) => {
        event.preventDefault();
        onSelect();
      }}
    >
      {content}
    </a>
  );
}
