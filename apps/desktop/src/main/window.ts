import {
  app,
  BrowserWindow,
  type BrowserWindowConstructorOptions,
  type TitleBarOverlay,
  type WebContents,
} from "electron";
import path from "node:path";
import { isMacMaterial, titleBarHeight, windowSize, type Material } from "@dither/ui/shell";
import type { Look } from "./surface";

export function harden(contents: WebContents): void {
  contents.on("will-navigate", (event) => {
    event.preventDefault();
  });
  contents.on("will-attach-webview", (event) => {
    event.preventDefault();
  });
  contents.setWindowOpenHandler(() => ({ action: "deny" }));
}

function background(look: Look): string {
  return look.material === "none" ? look.window.background : "#00000000";
}

function overlay(look: Look, zoom: number): TitleBarOverlay {
  if (process.platform === "darwin") {
    return { height: titleBarHeight };
  }
  return { height: Math.round(titleBarHeight * zoom), color: "#00000000", symbolColor: look.window.symbols };
}

function windowsMaterial(material: Material): "mica" | "acrylic" | "tabbed" | "none" {
  return material === "mica" || material === "acrylic" || material === "tabbed" ? material : "none";
}

function materialOptions(material: Material): BrowserWindowConstructorOptions {
  if (process.platform === "darwin") {
    return isMacMaterial(material)
      ? { vibrancy: material, visualEffectState: "active" }
      : { visualEffectState: "active" };
  }
  if (process.platform === "win32") {
    return { backgroundMaterial: windowsMaterial(material) };
  }
  return {};
}

export function createWindow(name: string, view: string, look: Look): BrowserWindow {
  const window = new BrowserWindow({
    name,
    windowStatePersistence: true,
    width: windowSize.width,
    height: windowSize.height,
    minWidth: windowSize.minWidth,
    minHeight: windowSize.minHeight,
    show: false,
    titleBarStyle: "hidden",
    titleBarOverlay: overlay(look, 1),
    backgroundColor: background(look),
    ...materialOptions(look.material),
    webPreferences: {
      preload: path.join(app.getAppPath(), "dist", "preload", "preload.cjs"),
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      nodeIntegrationInWorker: false,
      nodeIntegrationInSubFrames: false,
      webviewTag: false,
      spellcheck: process.platform === "darwin",
    },
  });
  window.once("ready-to-show", () => {
    if (DITHER_BUILD === "test") {
      window.showInactive();
    } else {
      window.show();
    }
  });
  void window.loadURL(`app://dither${view}`);
  return window;
}

export function fitOverlay(window: BrowserWindow, look: Look): void {
  if (process.platform !== "darwin") {
    window.setTitleBarOverlay(overlay(look, window.webContents.getZoomFactor()));
  }
}

export function applyLook(window: BrowserWindow, look: Look, previous: Look): void {
  if (look.material !== previous.material) {
    if (process.platform === "darwin") {
      window.setVibrancy(isMacMaterial(look.material) ? look.material : null, { animationDuration: 150 });
    }
    if (process.platform === "win32") {
      window.setBackgroundMaterial(windowsMaterial(look.material));
    }
  }
  window.setBackgroundColor(background(look));
  fitOverlay(window, look);
}
