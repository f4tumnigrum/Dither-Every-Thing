import type { ReactNode } from "react";
import { cn } from "../lib/utils";
import type { Platform } from "../platform";
import { SettingsView } from "../settings/SettingsView";
import { Home } from "../studio/Home";
import { Workbench } from "../studio/Workbench";
import { useText } from "../text";
import type { Route } from "./route";

export interface MainProps {
  readonly route: Route;
  readonly platform: Platform;
  readonly controls: ReactNode;
  readonly leading: boolean;
}

export interface MainShellProps {
  readonly controls: ReactNode;
  readonly leading: boolean;
  readonly title: ReactNode;
  readonly actions?: ReactNode;
  readonly children: ReactNode;
}

/** The main column: its title bar, then the content card. */
export function MainShell({ controls, leading, title, actions, children }: MainShellProps) {
  return (
    <main className="relative col-start-2 row-start-1 flex min-w-0 flex-col">
      <div
        className={cn("titlebar titlebar-end drag bg-(--chrome)", leading && "titlebar-start")}
        data-region="titlebar"
      >
        {controls}
        <span className="flex min-w-0 flex-1 items-center truncate px-1 text-ui-body font-semibold text-foreground/85">
          {title}
        </span>
        {actions}
      </div>
      <div className="content-card" data-region="main" tabIndex={-1}>
        {children}
      </div>
    </main>
  );
}

export function Main({ route, platform, controls, leading }: MainProps) {
  const text = useText();
  switch (route.kind) {
    case "work":
      return <Workbench key={route.id} id={route.id} os={platform.os} controls={controls} leading={leading} />;
    case "settings":
      return (
        <MainShell controls={controls} leading={leading} title={text.settings.title}>
          <SettingsView page={route.page} platform={platform} />
        </MainShell>
      );
    case "home":
      return (
        <MainShell controls={controls} leading={leading} title="">
          <Home />
        </MainShell>
      );
  }
}
