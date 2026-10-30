import type { EngineLink } from "@dither/client";
import type {
  AppearancePatch,
  CommandId,
  LanguageChoice,
  LanguageState,
  Material,
  MaterialChoice,
  Os,
  Preferences,
  WallpaperImage,
} from "./shell";

export interface Readable<T> {
  readonly get: () => T;
  readonly subscribe: (listener: () => void) => () => void;
}

export interface Surface {
  readonly material: Material;
  readonly materials: readonly MaterialChoice[];
  readonly accent: string | null;
}

export interface Imported {
  readonly added: number;
  readonly skipped: number;
}

export interface Wallpapers {
  readonly choose: () => Promise<Imported>;
  readonly add: (files: readonly File[]) => Promise<Imported>;
  readonly remove: (id: string) => Promise<void>;
  readonly clear: () => Promise<void>;
  readonly url: (image: WallpaperImage, size: "full" | "thumb") => string | null;
}

export interface Platform {
  readonly kind: "desktop" | "web";
  readonly os: Os;
  readonly version: string;
  /** Opens a fresh link to the engine, or null when this build has none. Called again after a link closes. */
  readonly engine: (() => Promise<EngineLink>) | null;
  readonly preferences: Readable<Preferences>;
  readonly surface: Readable<Surface>;
  readonly update: (patch: AppearancePatch) => Promise<void>;
  readonly language: Readable<LanguageState>;
  readonly setLanguage: (choice: LanguageChoice) => Promise<void>;
  readonly wallpapers: Wallpapers;
  readonly openLink: (url: string) => void;
  readonly copyText: (text: string) => Promise<void>;
  readonly onCommand: (listener: (id: CommandId) => void) => () => void;
}
