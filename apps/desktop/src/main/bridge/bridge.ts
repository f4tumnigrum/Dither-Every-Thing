import { app, clipboard, ipcMain, shell, type IpcMainEvent, type IpcMainInvokeEvent, type WebContents } from "electron";
import {
  isImageId,
  isLanguageChoice,
  parsePatch,
  type AppearancePatch,
  type LanguageChoice,
  type LanguageState,
  type Preferences,
} from "@dither/ui/shell";
import { channel } from "../../shared/channels";
import type { ShellInfo, WallpaperResult } from "../../shared/shell";
import { openRelay } from "../connection/relay";
import { attentionCount, copiedText, externalUrl, wallpaperSources, type Source } from "./checks";

export interface ShellControl {
  info(): ShellInfo;
  setLanguage(choice: LanguageChoice): LanguageState;
  appearance(): Preferences;
  updateAppearance(patch: AppearancePatch, sender: WebContents): Preferences;
  chooseWallpapers(sender: WebContents): Promise<WallpaperResult>;
  addWallpapers(sources: readonly Source[], sender: WebContents): Promise<WallpaperResult>;
  removeWallpaper(id: string, sender: WebContents): Promise<Preferences>;
  clearWallpapers(sender: WebContents): Promise<Preferences>;
}

function fromApp(event: IpcMainEvent | IpcMainInvokeEvent): boolean {
  return event.senderFrame?.url.startsWith("app://dither/") === true;
}

function ownPage(event: IpcMainInvokeEvent): void {
  if (!fromApp(event)) {
    throw new Error("only the app's own pages may ask");
  }
}

export function registerBridge(control: ShellControl): void {
  ipcMain.on(channel.portRequest, (event) => {
    if (fromApp(event)) {
      openRelay(event.sender);
    }
  });
  ipcMain.on(channel.openExternal, (event, url: unknown) => {
    const target = fromApp(event) ? externalUrl(url) : null;
    if (target !== null) {
      void shell.openExternal(target);
    }
  });
  ipcMain.handle(channel.copyText, async (event, text: unknown): Promise<void> => {
    ownPage(event);
    const value = copiedText(text);
    if (value === null) {
      throw new Error("not text to copy");
    }
    await clipboard.writeText(value);
  });
  ipcMain.handle(channel.shellInfo, (event): ShellInfo => {
    ownPage(event);
    return control.info();
  });
  ipcMain.handle(channel.setLanguage, (event, choice: unknown): LanguageState => {
    ownPage(event);
    if (!isLanguageChoice(choice)) {
      throw new Error("not a language");
    }
    return control.setLanguage(choice);
  });
  ipcMain.handle(channel.appearance, (event): Preferences => {
    ownPage(event);
    return control.appearance();
  });
  ipcMain.handle(channel.updateAppearance, (event, patch: unknown): Preferences => {
    ownPage(event);
    return control.updateAppearance(parsePatch(patch), event.sender);
  });
  ipcMain.handle(channel.chooseWallpapers, (event): Promise<WallpaperResult> => {
    ownPage(event);
    return control.chooseWallpapers(event.sender);
  });
  ipcMain.handle(channel.addWallpapers, (event, files: unknown): Promise<WallpaperResult> => {
    ownPage(event);
    return control.addWallpapers(wallpaperSources(files), event.sender);
  });
  ipcMain.handle(channel.removeWallpaper, (event, id: unknown): Promise<Preferences> => {
    ownPage(event);
    if (!isImageId(id)) {
      throw new Error("not a wallpaper id");
    }
    return control.removeWallpaper(id, event.sender);
  });
  ipcMain.handle(channel.clearWallpapers, (event): Promise<Preferences> => {
    ownPage(event);
    return control.clearWallpapers(event.sender);
  });
  ipcMain.on(channel.attentionCount, (event, count: unknown) => {
    const value = fromApp(event) ? attentionCount(count) : null;
    if (value !== null) {
      app.setBadgeCount(value);
    }
  });
}
