import { ChevronLeft, ImagePlus, Info, Settings, Settings2, SunMoon, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "../lib/utils";
import { WorkList } from "../studio/WorkList";
import { useText } from "../text";
import { pathOf, settingsPages, type Route, type SettingsPage } from "./route";
import { SidebarRow } from "./SidebarRow";

export interface SidebarProps {
  readonly id: string;
  readonly route: Route;
  readonly shown: boolean;
  readonly drawer: boolean;
  readonly controls: ReactNode;
  /** The shortcut of the command that starts a work, as the platform writes it. */
  readonly newWorkShortcut: string | null;
  readonly onNewWork: () => void;
  readonly onSettings: (page: SettingsPage) => void;
  readonly onBack: () => void;
}

const settingsIcons: Readonly<Record<SettingsPage, LucideIcon>> = {
  general: Settings2,
  appearance: SunMoon,
  about: Info,
};

function SettingsNav({
  page,
  onSettings,
  onBack,
}: { readonly page: SettingsPage } & Pick<SidebarProps, "onSettings" | "onBack">) {
  const text = useText();
  return (
    <div className="flex flex-col gap-px">
      <SidebarRow icon={ChevronLeft} label={text.settings.back} onSelect={onBack} />
      <p className="mt-4 mb-1 px-2 text-ui-micro font-medium text-muted-foreground">{text.settings.title}</p>
      {settingsPages.map((name) => (
        <SidebarRow
          key={name}
          icon={settingsIcons[name]}
          label={text.settings[name]}
          href={pathOf({ kind: "settings", page: name })}
          selected={page === name}
          onSelect={() => {
            onSettings(name);
          }}
        />
      ))}
    </div>
  );
}

export function Sidebar({
  id,
  route,
  shown,
  drawer,
  controls,
  newWorkShortcut,
  onNewWork,
  onSettings,
  onBack,
}: SidebarProps) {
  const text = useText();
  return (
    <nav
      id={id}
      aria-label={route.kind === "settings" ? text.settings.title : text.frame.works}
      inert={!shown}
      data-shown={shown}
      className={cn(
        "col-start-1 row-start-1 flex min-w-0 flex-col overflow-hidden text-sidebar-foreground",
        drawer
          ? "fixed inset-y-0 left-0 z-40 w-[min(var(--sidebar-width),85vw)] bg-(--drawer) shadow-2xl ring-1 ring-foreground/10 [backdrop-filter:var(--menu-filter)] transition-transform duration-200 data-[shown=false]:-translate-x-full"
          : "bg-(--chrome)",
      )}
    >
      <div className="titlebar titlebar-start drag" data-region="titlebar">
        {controls}
      </div>
      {/* Starting a work stays in reach above the works, however many there are. */}
      {route.kind === "settings" ? null : (
        <div className={cn("px-2 pb-1", drawer ? "w-full" : "w-(--sidebar-width)")}>
          <SidebarRow
            icon={ImagePlus}
            label={text.frame.newWork}
            href={pathOf({ kind: "home" })}
            selected={route.kind === "home"}
            shortcut={newWorkShortcut}
            onSelect={onNewWork}
          />
        </div>
      )}
      <div
        className={cn(
          "flex min-h-0 flex-1 flex-col overflow-y-auto px-2 pb-2 outline-none",
          drawer ? "w-full" : "w-(--sidebar-width)",
        )}
        data-region="sidebar"
        tabIndex={-1}
      >
        {route.kind === "settings" ? (
          <SettingsNav page={route.page} onSettings={onSettings} onBack={onBack} />
        ) : (
          <WorkList route={route} />
        )}
      </div>
      {route.kind === "settings" ? null : (
        <div className={cn("px-2 pb-2", drawer ? "w-full" : "w-(--sidebar-width)")}>
          <SidebarRow
            icon={Settings}
            label={text.settings.title}
            onSelect={() => {
              onSettings("general");
            }}
          />
        </div>
      )}
    </nav>
  );
}
