import { app, nativeTheme, systemPreferences } from "electron";
import os from "node:os";
import {
  themeFor,
  windowColors,
  type Material,
  type MaterialChoice,
  type Preferences,
  type WindowColors,
} from "@dither/ui/shell";
import { accentColor, materialFor, materialsFor } from "./look";

export interface Look {
  readonly material: Material;
  readonly materials: readonly MaterialChoice[];
  readonly accent: string | null;
  readonly window: WindowColors;
}

function accent(): string | null {
  try {
    return accentColor(systemPreferences.getAccentColor());
  } catch {
    return null;
  }
}

export function currentLook(preferences: Preferences): Look {
  const release = os.release();
  return {
    material: materialFor(
      {
        platform: process.platform,
        release,
        reducedTransparency: nativeTheme.prefersReducedTransparency,
        highContrast: nativeTheme.shouldUseHighContrastColors,
        forcedColors: nativeTheme.inForcedColorsMode,
      },
      preferences.transparency.material,
    ),
    materials: materialsFor(process.platform, release),
    accent: accent(),
    window: windowColors(themeFor(preferences), nativeTheme.shouldUseDarkColors ? "dark" : "light"),
  };
}

export function sameLook(first: Look, second: Look): boolean {
  return (
    first.material === second.material &&
    first.accent === second.accent &&
    first.window.background === second.window.background &&
    first.window.symbols === second.window.symbols &&
    first.materials.join() === second.materials.join()
  );
}

export function watchLook(changed: () => void): void {
  nativeTheme.on("updated", changed);
  if (process.platform === "darwin") {
    app.on("browser-window-focus", changed);
  } else {
    systemPreferences.on("accent-color-changed", changed);
  }
}
