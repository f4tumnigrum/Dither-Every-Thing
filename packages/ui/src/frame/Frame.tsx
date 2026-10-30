import { PanelLeft } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import type { Platform } from "../platform";
import { commandFor, shortcutFor, type CommandId } from "../shell";
import { useText } from "../text";
import { AppMenu } from "./AppMenu";
import { loadLayout, saveLayout, type Layout } from "./layout";
import { Main } from "./Main";
import { useMediaQuery } from "./media";
import { moveFocus } from "./regions";
import { navigate, useRoute, type Route, type SettingsPage } from "./route";
import { Sidebar } from "./Sidebar";
import { Splitter } from "./Splitter";
import { TitleButton } from "./TitleButton";

const sidebarId = "sidebar";

const available = (): boolean => true;

interface ControlsProps {
  readonly platform: Platform;
  readonly run: (id: CommandId) => void;
}

function Controls({ platform, run }: ControlsProps) {
  const text = useText();
  return (
    <>
      {platform.kind === "desktop" && platform.os !== "mac" ? (
        <AppMenu os={platform.os} run={run} available={available} />
      ) : null}
      <TitleButton
        label={text.frame.toggleSidebar}
        shortcut={shortcutFor("sidebar.toggle", platform.os)}
        onClick={() => {
          run("sidebar.toggle");
        }}
      >
        <PanelLeft />
      </TitleButton>
    </>
  );
}

export function Frame({ platform }: { readonly platform: Platform }) {
  const text = useText();
  const route = useRoute();
  const wide = useMediaQuery("(min-width: 760px)");
  const [layout, setLayout] = useState<Layout>(loadLayout);
  const [drawer, setDrawer] = useState(false);
  const [resizing, setResizing] = useState(false);
  const frame = useRef<HTMLDivElement>(null);
  const returnTo = useRef<Route>({ kind: "home" });
  const shown = wide ? layout.open : drawer;

  useEffect(() => {
    if (!resizing) {
      saveLayout(layout);
    }
  }, [layout, resizing]);

  useEffect(() => {
    // An open work names the window itself.
    if (route.kind !== "work") {
      document.title = route.kind === "settings" ? text.settings.title : text.app;
    }
  }, [route, text]);

  useEffect(() => {
    if (wide) {
      setDrawer(false);
    }
  }, [wide]);

  useEffect(() => {
    if (!drawer) {
      return;
    }
    const close = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        setDrawer(false);
      }
    };
    window.addEventListener("keydown", close);
    return () => {
      window.removeEventListener("keydown", close);
    };
  }, [drawer]);

  const openSettings = useCallback(
    (page: SettingsPage) => {
      if (route.kind !== "settings") {
        returnTo.current = route;
      }
      navigate({ kind: "settings", page });
      setDrawer(false);
    },
    [route],
  );

  const back = useCallback(() => {
    navigate(returnTo.current);
    setDrawer(false);
  }, []);

  const run = useCallback(
    (id: CommandId) => {
      switch (id) {
        case "sidebar.toggle":
          if (wide) {
            setLayout((current) => ({ ...current, open: !current.open }));
          } else {
            setDrawer((open) => !open);
          }
          return;
        case "settings.open":
          openSettings(route.kind === "settings" ? route.page : "general");
          return;
        case "focus.next":
        case "focus.previous":
          if (frame.current !== null) {
            moveFocus(frame.current, id === "focus.next" ? 1 : -1);
          }
          return;
        case "work.new":
          navigate({ kind: "home" });
          setDrawer(false);
          return;
      }
    },
    [wide, openSettings, route],
  );

  useEffect(() => platform.onCommand(run), [platform, run]);

  useEffect(() => {
    const keydown = (event: KeyboardEvent): void => {
      const id = commandFor(event, platform.os, (command) =>
        platform.kind === "web" ? command.menu !== null : command.menu === null,
      );
      if (id !== null) {
        event.preventDefault();
        run(id);
      }
    };
    window.addEventListener("keydown", keydown);
    return () => {
      window.removeEventListener("keydown", keydown);
    };
  }, [platform, run]);

  const style = { "--sidebar-width": `${String(layout.width)}px` } as CSSProperties;

  return (
    <div
      ref={frame}
      className="frame"
      data-wide={wide ? "" : undefined}
      data-sidebar={shown ? "open" : "closed"}
      data-resizing={resizing ? "" : undefined}
      style={style}
    >
      <Sidebar
        id={sidebarId}
        route={route}
        shown={shown}
        drawer={!wide}
        controls={shown ? <Controls platform={platform} run={run} /> : null}
        newWorkShortcut={shortcutFor("work.new", platform.os)}
        onNewWork={() => {
          run("work.new");
        }}
        onSettings={openSettings}
        onBack={back}
      />
      {wide && layout.open ? (
        <Splitter
          width={layout.width}
          controls={sidebarId}
          onResize={(width) => {
            setLayout((current) => ({ ...current, width }));
          }}
          onCollapse={() => {
            setLayout((current) => ({ ...current, open: false }));
          }}
          onResizing={setResizing}
        />
      ) : null}
      {!wide && drawer ? (
        <div
          className="fixed inset-0 z-30 bg-black/20 dark:bg-black/40"
          aria-hidden
          onClick={() => {
            setDrawer(false);
          }}
        />
      ) : null}
      <Main
        route={route}
        platform={platform}
        leading={!(wide && layout.open)}
        controls={shown ? null : <Controls platform={platform} run={run} />}
      />
    </div>
  );
}
