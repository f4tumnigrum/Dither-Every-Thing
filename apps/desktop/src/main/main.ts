import { app, BrowserWindow, Menu, nativeTheme, session, type WebContents } from "electron";
import path from "node:path";
import {
  addImages,
  applyPatch,
  clearImages,
  languageState,
  osOf,
  removeImage,
  texts,
  type AppearancePatch,
  type LanguageState,
  type Preferences,
  type Text,
} from "@dither/ui/shell";
import { channel } from "../shared/channels";
import type { ShellInfo, WallpaperResult } from "../shared/shell";
import { registerBridge } from "./bridge/bridge";
import { EngineHost } from "./connection/engine";
import { routeToEngine } from "./connection/relay";
import type { Source } from "./bridge/checks";
import { wallpaperPath } from "./content/assets";
import { registerScheme, serveContent } from "./content/content";
import { log } from "./log";
import { applicationMenu, menuSetup, textMenu, type MenuActions } from "./menu";
import { withAppearance, withLanguage } from "./state";
import { StateFile } from "./store";
import { currentLook, sameLook, watchLook, type Look } from "./surface";
import { WallpaperFiles } from "./wallpapers";
import { harden } from "./window";
import { Windows } from "./windows";

const debugging = ["remote-debugging-port", "remote-debugging-pipe"];
const os = osOf(process.platform);
let language: LanguageState = languageState("system", []);

function words(): Text {
  return texts[language.language];
}

if (DITHER_BUILD !== "release") {
  if (process.platform === "darwin") {
    app.commandLine.appendSwitch("use-mock-keychain");
  }
} else if (debugging.some((name) => app.commandLine.hasSwitch(name))) {
  log("error", "refusing to start with a remote debugging switch");
  app.exit(1);
}

function info(look: Look): ShellInfo {
  return {
    version: app.getVersion(),
    platform: process.platform,
    updateAvailable: false,
    material: look.material,
    materials: look.materials,
    accent: look.accent,
    language,
  };
}

function serial(): <T>(work: () => Promise<T>) => Promise<T> {
  let queue: Promise<unknown> = Promise.resolve();
  return (work) => {
    const next = queue.then(work);
    queue = next.catch(() => undefined);
    return next;
  };
}

function ready(): void {
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, callback) => {
    callback(false);
  });
  session.defaultSession.setPermissionCheckHandler(() => false);
  const engine = new EngineHost();
  engine.start();
  routeToEngine(engine);
  const store = new StateFile(path.join(app.getPath("userData"), "shell-state.json"));
  const files = new WallpaperFiles(path.join(app.getPath("userData"), "wallpapers"));
  const saved = (): Preferences => store.state.appearance;
  language = languageState(store.state.language, app.getPreferredSystemLanguages());
  files.prune(saved().wallpaper.images);
  serveContent(path.join(app.getAppPath(), "dist", "renderer"), (url) =>
    wallpaperPath(files.dir, url, saved().wallpaper.images),
  );

  nativeTheme.themeSource = saved().mode;
  let look = currentLook(saved());
  const windows = new Windows(store, look);
  const refresh = (): void => {
    const next = currentLook(saved());
    if (!sameLook(next, look)) {
      look = next;
      windows.setLook(next, info(next));
    }
  };
  watchLook(refresh);

  const publish = (preferences: Preferences, sender: WebContents): Preferences => {
    store.update((state) => withAppearance(state, preferences));
    if (nativeTheme.themeSource !== preferences.mode) {
      nativeTheme.themeSource = preferences.mode;
    }
    refresh();
    for (const window of BrowserWindow.getAllWindows()) {
      if (window.webContents !== sender) {
        window.webContents.send(channel.appearanceChanged, preferences);
      }
    }
    return preferences;
  };
  const queued = serial();
  const bring = async (sources: readonly Source[] | null, sender: WebContents): Promise<WallpaperResult> => {
    if (sources === null) {
      return { preferences: saved(), added: 0, skipped: 0 };
    }
    const batch = await files.store(sources, saved().wallpaper.images);
    const preferences = batch.images.length === 0 ? saved() : publish(addImages(saved(), batch.images), sender);
    return { preferences, added: batch.images.length, skipped: batch.skipped };
  };

  const menuActions: MenuActions = {
    command: (window, id) => {
      window.webContents.send(channel.command, id);
    },
    zoom: (window, change) => {
      windows.zoom(window, change);
    },
  };
  const showMenu = (): void => {
    Menu.setApplicationMenu(applicationMenu(menuSetup(words(), os), menuActions));
  };

  registerBridge({
    info: () => info(look),
    setLanguage: (choice) => {
      store.update((state) => withLanguage(state, choice));
      language = languageState(choice, app.getPreferredSystemLanguages());
      showMenu();
      windows.inform(info(look));
      return language;
    },
    appearance: saved,
    updateAppearance: (patch: AppearancePatch, sender) => publish(applyPatch(saved(), patch), sender),
    chooseWallpapers: (sender) =>
      queued(async () =>
        bring(await files.choose(BrowserWindow.fromWebContents(sender), words().dialogs.wallpapers), sender),
      ),
    addWallpapers: (sources, sender) => queued(() => bring(sources, sender)),
    removeWallpaper: (id, sender) =>
      queued(async () => {
        const gone = saved().wallpaper.images.filter((image) => image.id === id);
        const preferences = gone.length === 0 ? saved() : publish(removeImage(saved(), id), sender);
        await files.remove(gone);
        return preferences;
      }),
    clearWallpapers: (sender) =>
      queued(async () => {
        const gone = saved().wallpaper.images;
        const preferences = publish(clearImages(saved()), sender);
        await files.remove(gone);
        return preferences;
      }),
  });
  showMenu();

  app.on("second-instance", () => {
    windows.focus();
  });
  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0) {
      windows.reopen();
    }
  });
  app.on("before-quit", () => {
    windows.quit();
    engine.stop();
  });
  windows.restore();
}

if (app.requestSingleInstanceLock()) {
  app.enableSandbox();
  registerScheme();
  app.on("web-contents-created", (_event, contents) => {
    harden(contents);
    textMenu(contents, () => menuSetup(words(), os));
  });
  app.on("window-all-closed", () => {
    if (process.platform !== "darwin") {
      app.quit();
    }
  });
  void app.whenReady().then(ready);
} else {
  app.quit();
}
