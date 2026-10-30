import { contextBridge, ipcRenderer, type IpcRendererEvent } from "electron";
import type { LanguageState, Preferences } from "@dither/ui/shell";
import { channel } from "../shared/channels";
import type { DitherShell, ShellInfo, WallpaperResult } from "../shared/shell";

ipcRenderer.on(channel.port, (event) => {
  window.postMessage({ type: channel.port }, window.location.origin, event.ports);
});
ipcRenderer.on(channel.framePort, (event) => {
  window.postMessage({ type: channel.framePort }, window.location.origin, event.ports);
});

function subscribe(name: string, listener: (value: unknown) => void): () => void {
  const receive = (_event: IpcRendererEvent, value: unknown): void => {
    listener(value);
  };
  ipcRenderer.on(name, receive);
  return () => {
    ipcRenderer.removeListener(name, receive);
  };
}

const shell: DitherShell = {
  requestPort: () => {
    ipcRenderer.send(channel.portRequest);
  },
  openExternal: (url) => {
    ipcRenderer.send(channel.openExternal, url);
  },
  copyText: async (text) => {
    await ipcRenderer.invoke(channel.copyText, text);
  },
  shellInfo: () => ipcRenderer.invoke(channel.shellInfo) as Promise<ShellInfo>,
  onShellInfo: (listener) =>
    subscribe(channel.shellInfoChanged, (value) => {
      listener(value as ShellInfo);
    }),
  setLanguage: (choice) => ipcRenderer.invoke(channel.setLanguage, choice) as Promise<LanguageState>,
  appearance: () => ipcRenderer.invoke(channel.appearance) as Promise<Preferences>,
  updateAppearance: (patch) => ipcRenderer.invoke(channel.updateAppearance, patch) as Promise<Preferences>,
  onAppearance: (listener) =>
    subscribe(channel.appearanceChanged, (value) => {
      listener(value as Preferences);
    }),
  chooseWallpapers: () => ipcRenderer.invoke(channel.chooseWallpapers) as Promise<WallpaperResult>,
  addWallpapers: (files) => ipcRenderer.invoke(channel.addWallpapers, files) as Promise<WallpaperResult>,
  removeWallpaper: (id) => ipcRenderer.invoke(channel.removeWallpaper, id) as Promise<Preferences>,
  clearWallpapers: () => ipcRenderer.invoke(channel.clearWallpapers) as Promise<Preferences>,
  onCommand: (listener) =>
    subscribe(channel.command, (value) => {
      listener(String(value));
    }),
  setAttentionCount: (count) => {
    ipcRenderer.send(channel.attentionCount, count);
  },
};

contextBridge.exposeInMainWorld("ditherShell", shell);
