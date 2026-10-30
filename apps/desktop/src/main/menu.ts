import { app, BrowserWindow, Menu, type BaseWindow, type WebContents } from "electron";
import type { CommandId, Os, Text } from "@dither/ui/shell";
import { applicationTemplate, textTemplate, type MenuSetup } from "./template";

export interface MenuActions {
  command(window: BrowserWindow, id: CommandId): void;
  zoom(window: BrowserWindow, change: number | null): void;
}

function target(window: BaseWindow | undefined): BrowserWindow | null {
  return window instanceof BrowserWindow ? window : null;
}

export function menuSetup(text: Text, os: Os): MenuSetup {
  return { os, name: app.name, text, develop: DITHER_BUILD !== "release" };
}

export function applicationMenu(setup: MenuSetup, actions: MenuActions): Menu {
  return Menu.buildFromTemplate(
    applicationTemplate(setup, {
      command: (window, id) => {
        const focused = target(window);
        if (focused !== null) {
          actions.command(focused, id);
        }
      },
      zoom: (window, change) => {
        const focused = target(window);
        if (focused !== null) {
          actions.zoom(focused, change);
        }
      },
    }),
  );
}

export function textMenu(contents: WebContents, setup: () => MenuSetup): void {
  contents.on("context-menu", (_event, params) => {
    const items = textTemplate(params, setup(), {
      replace: (word) => {
        contents.replaceMisspelling(word);
      },
      learn: (word) => {
        contents.session.addWordToSpellCheckerDictionary(word);
      },
      lookUp: () => {
        contents.showDefinitionForSelection();
      },
    });
    if (items.length > 0) {
      Menu.buildFromTemplate(items).popup();
    }
  });
}
