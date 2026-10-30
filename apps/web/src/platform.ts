import { Store } from "@dither/client";
import type { Imported, Platform, Surface } from "@dither/ui";
import {
  addImages,
  applyPatch,
  clearImages,
  defaultPreferences,
  languageState,
  parseLanguageChoice,
  parsePreferences,
  removeImage,
  sameLanguage,
  type LanguageChoice,
  type Os,
  type Preferences,
} from "@dither/ui/shell";
import { BrowserWallpapers, chooseFiles } from "./wallpapers";

const key = "dither.appearance";
const languageKey = "dither.language";

function stored(): Preferences {
  try {
    const text = window.localStorage.getItem(key);
    return text === null ? defaultPreferences : parsePreferences(JSON.parse(text));
  } catch {
    return defaultPreferences;
  }
}

function remember(preferences: Preferences): void {
  try {
    window.localStorage.setItem(key, JSON.stringify(preferences));
  } catch {
    return;
  }
}

function storedChoice(): LanguageChoice {
  try {
    return parseLanguageChoice(window.localStorage.getItem(languageKey));
  } catch {
    return "system";
  }
}

function rememberChoice(choice: LanguageChoice): void {
  try {
    window.localStorage.setItem(languageKey, choice);
  } catch {
    return;
  }
}

function osOf(platform: string): Os {
  const name = platform.toLowerCase();
  if (name.startsWith("mac") || name.startsWith("iphone") || name.startsWith("ipad")) {
    return "mac";
  }
  if (name.startsWith("win")) {
    return "windows";
  }
  return name.includes("linux") ? "linux" : "other";
}

export async function webPlatform(): Promise<Platform> {
  const saved = new Store(stored());
  let choice = storedChoice();
  const language = new Store(languageState(choice, navigator.languages));
  const resolve = (): void => {
    const next = languageState(choice, navigator.languages);
    if (!sameLanguage(language.get(), next)) {
      language.set(next);
    }
  };
  window.addEventListener("languagechange", resolve);
  const files = await BrowserWallpapers.open();
  await files.load(saved.get().wallpaper.images);
  const change = (preferences: Preferences): void => {
    saved.set(preferences);
    remember(preferences);
  };
  window.addEventListener("storage", (event) => {
    if (event.key === key) {
      const next = stored();
      void files.load(next.wallpaper.images).then(() => {
        saved.set(next);
      });
    } else if (event.key === languageKey) {
      choice = storedChoice();
      resolve();
    }
  });
  const add = async (list: readonly File[]): Promise<Imported> => {
    const batch = await files.store(list, saved.get().wallpaper.images);
    if (batch.images.length > 0) {
      change(addImages(saved.get(), batch.images));
    }
    return { added: batch.images.length, skipped: batch.skipped };
  };
  return {
    kind: "web",
    os: osOf(navigator.platform),
    version: "",
    engine: null,
    preferences: saved,
    surface: new Store<Surface>({ material: "none", materials: [], accent: null }),
    language,
    setLanguage: (next) => {
      choice = next;
      rememberChoice(next);
      resolve();
      return Promise.resolve();
    },
    update: (patch) => {
      change(applyPatch(saved.get(), patch));
      return Promise.resolve();
    },
    wallpapers: {
      choose: async () => add(await chooseFiles()),
      add,
      remove: async (id) => {
        change(removeImage(saved.get(), id));
        await files.remove([id]);
      },
      clear: async () => {
        const ids = saved.get().wallpaper.images.map((image) => image.id);
        change(clearImages(saved.get()));
        await files.remove(ids);
      },
      url: (image, size) => files.url(image.id, size),
    },
    openLink: (url) => {
      window.open(url, "_blank", "noopener,noreferrer");
    },
    copyText: (text) => navigator.clipboard.writeText(text),
    onCommand: () => () => undefined,
  };
}
