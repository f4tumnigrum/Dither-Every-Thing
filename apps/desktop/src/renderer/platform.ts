import { Store, type EngineLink } from "@dither/client";
import type { Imported, Platform, Surface } from "@dither/ui";
import { applyPatch, isCommandId, maxImageBytes, osOf, parsePreferences, sameLanguage } from "@dither/ui/shell";
import type { DitherShell, ShellInfo, WallpaperResult } from "../shared/shell";

function surfaceOf(info: ShellInfo): Surface {
  return { material: info.material, materials: info.materials, accent: info.accent };
}

export function desktopPlatform(
  shell: DitherShell,
  engine: () => Promise<EngineLink>,
  preferences: unknown,
  info: ShellInfo,
): Platform {
  const saved = new Store(parsePreferences(preferences));
  const surface = new Store(surfaceOf(info));
  const language = new Store(info.language);
  let pending = 0;
  shell.onAppearance((value) => {
    if (pending === 0) {
      saved.set(parsePreferences(value));
    }
  });
  shell.onShellInfo((next) => {
    surface.set(surfaceOf(next));
    if (!sameLanguage(language.get(), next.language)) {
      language.set(next.language);
    }
  });
  const accept = (result: WallpaperResult, skipped = 0): Imported => {
    saved.set(parsePreferences(result.preferences));
    return { added: result.added, skipped: result.skipped + skipped };
  };
  return {
    kind: "desktop",
    os: osOf(info.platform),
    version: info.version,
    engine,
    preferences: saved,
    surface,
    update: async (patch) => {
      saved.set(applyPatch(saved.get(), patch));
      pending += 1;
      try {
        const result = await shell.updateAppearance(patch);
        if (pending === 1) {
          saved.set(parsePreferences(result));
        }
      } catch (error) {
        saved.set(parsePreferences(await shell.appearance()));
        throw error;
      } finally {
        pending -= 1;
      }
    },
    language,
    setLanguage: async (choice) => {
      const next = await shell.setLanguage(choice);
      if (!sameLanguage(language.get(), next)) {
        language.set(next);
      }
    },
    wallpapers: {
      choose: async () => accept(await shell.chooseWallpapers()),
      add: async (files) => {
        const fitting = files.filter((file) => file.size > 0 && file.size <= maxImageBytes);
        const sources = await Promise.all(
          fitting.map(async (file) => ({ name: file.name, bytes: await file.arrayBuffer() })),
        );
        return accept(await shell.addWallpapers(sources), files.length - fitting.length);
      },
      remove: async (id) => {
        saved.set(parsePreferences(await shell.removeWallpaper(id)));
      },
      clear: async () => {
        saved.set(parsePreferences(await shell.clearWallpapers()));
      },
      url: (image, size) => `app://dither/wallpapers/${image.id}${size === "thumb" ? ".thumb" : ""}.${image.format}`,
    },
    openLink: (url) => {
      shell.openExternal(url);
    },
    copyText: (text) => shell.copyText(text),
    onCommand: (listener) =>
      shell.onCommand((id) => {
        if (isCommandId(id)) {
          listener(id);
        }
      }),
  };
}
