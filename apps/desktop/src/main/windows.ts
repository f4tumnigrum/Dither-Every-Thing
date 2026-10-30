import { BrowserWindow } from "electron";
import { channel } from "../shared/channels";
import type { ShellInfo } from "../shared/shell";
import { viewOf, withoutWindow, withView, withWindow, type WindowEntry } from "./state";
import type { StateFile } from "./store";
import type { Look } from "./surface";
import { applyLook, createWindow, fitOverlay } from "./window";

const firstWindow: WindowEntry = { name: "window-1", view: "/" };

export class Windows {
  readonly #store: StateFile;
  #look: Look;
  #quitting = false;

  constructor(store: StateFile, look: Look) {
    this.#store = store;
    this.#look = look;
  }

  restore(): void {
    const remembered = this.#store.state.windows;
    for (const entry of remembered.length > 0 ? remembered : [firstWindow]) {
      this.#open(entry);
    }
  }

  reopen(): void {
    this.#open(this.#store.state.windows.at(-1) ?? firstWindow);
  }

  focus(): void {
    const [window] = BrowserWindow.getAllWindows();
    if (window === undefined) {
      this.reopen();
      return;
    }
    if (window.isMinimized()) {
      window.restore();
    }
    window.focus();
  }

  setLook(look: Look, info: ShellInfo): void {
    const previous = this.#look;
    this.#look = look;
    for (const window of BrowserWindow.getAllWindows()) {
      applyLook(window, look, previous);
      window.webContents.send(channel.shellInfoChanged, info);
    }
  }

  inform(info: ShellInfo): void {
    for (const window of BrowserWindow.getAllWindows()) {
      window.webContents.send(channel.shellInfoChanged, info);
    }
  }

  zoom(window: BrowserWindow, change: number | null): void {
    const contents = window.webContents;
    contents.setZoomLevel(change === null ? 0 : contents.getZoomLevel() + change);
    fitOverlay(window, this.#look);
  }

  quit(): void {
    this.#quitting = true;
    this.#store.flush();
  }

  #open(entry: WindowEntry): void {
    const window = createWindow(entry.name, entry.view, this.#look);
    this.#store.update((state) => withWindow(state, entry));
    const track = (url: string): void => {
      const view = viewOf(url);
      if (view !== null) {
        this.#store.update((state) => withView(state, entry.name, view));
      }
    };
    window.webContents.on("did-navigate", (_event, url) => {
      track(url);
    });
    window.webContents.on("did-navigate-in-page", (_event, url, isMainFrame) => {
      if (isMainFrame) {
        track(url);
      }
    });
    window.on("closed", () => {
      if (!this.#quitting && BrowserWindow.getAllWindows().length > 0) {
        this.#store.update((state) => withoutWindow(state, entry.name));
      }
    });
  }
}
