import { Store, type EngineLink } from "@dither/client";
import { renderToString } from "react-dom/server";
import { expect, test } from "vitest";
import { App } from "../src/App";
import { AppearanceContext } from "../src/appearance/context";
import { LiveAppearance } from "../src/appearance/live";
import type { Platform, Surface } from "../src/platform";
import type { SettingsPage } from "../src/frame/route";
import { AppearancePage } from "../src/settings/appearance/AppearancePage";
import { SettingsView } from "../src/settings/SettingsView";
import {
  addImages,
  applyPatch,
  defaultPreferences,
  languageState,
  macMaterials,
  type AppearancePatch,
  type Language,
  type LanguageChoice,
  type Preferences,
  texts,
} from "../src/shell";
import { TextContext } from "../src/text";

/** An engine that never answers: the window stays connecting. */
const idle = (): Promise<EngineLink> => new Promise(() => undefined);

const macSurface: Surface = { material: "sidebar", materials: ["auto", ...macMaterials, "solid"], accent: "#0a84ff" };
const webSurface: Surface = { material: "none", materials: [], accent: null };
const nothing = { added: 0, skipped: 0 };

function platform(
  kind: Platform["kind"],
  engine: (() => Promise<EngineLink>) | null,
  preferences: Preferences = defaultPreferences,
  surface: Surface = kind === "desktop" ? macSurface : webSurface,
  choice: LanguageChoice = "en",
  system: Language = "en",
): Platform {
  const saved = new Store(preferences);
  const language = new Store(languageState(choice, [system]));
  return {
    kind,
    os: "mac",
    version: "0.0.0",
    engine,
    preferences: saved,
    surface: new Store(surface),
    update: (patch) => {
      saved.set(applyPatch(saved.get(), patch));
      return Promise.resolve();
    },
    language,
    setLanguage: (next) => {
      language.set(languageState(next, [system]));
      return Promise.resolve();
    },
    wallpapers: {
      choose: () => Promise.resolve(nothing),
      add: () => Promise.resolve(nothing),
      remove: () => Promise.resolve(),
      clear: () => Promise.resolve(),
      url: () => null,
    },
    openLink: () => undefined,
    copyText: () => Promise.resolve(),
    onCommand: () => () => undefined,
  };
}

function app(target: Platform): string {
  return renderToString(<App platform={target} appearance={new LiveAppearance(target)} />);
}

function page(kind: Platform["kind"], patch: AppearancePatch = {}, preferences = defaultPreferences): string {
  const target = platform(kind, kind === "desktop" ? idle : null, applyPatch(preferences, patch));
  return renderToString(
    <AppearanceContext value={new LiveAppearance(target)}>
      <AppearancePage platform={target} />
    </AppearanceContext>,
  );
}

const dunes = {
  id: "0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11",
  name: "Dunes",
  format: "jpg",
  width: 3840,
  height: 2400,
  checksum: "a".repeat(64),
} as const;

test("without an engine the status and the start say this build has none", () => {
  const html = app(platform("web", null));
  expect(html).toContain("This build has no engine.");
  expect(html).toMatch(/<button[^>]*disabled=""[^>]*>(?:(?!<\/button>).)*Open image…/);
});

test("with an engine the start offers to bring in an image, with no status bar under it", () => {
  const html = app(platform("desktop", idle));
  expect(html).toContain("or drop an image, a GIF or a video on the water");
  expect(html).not.toContain("This build has no engine.");
  expect(html).not.toContain('data-testid="status"');
});

test("the start is the sea on a canvas, with the name over it and the sea itself to begin from", () => {
  const html = app(platform("desktop", idle));
  expect(html).toMatch(/<canvas[^>]*aria-hidden="true"/);
  expect(html).toMatch(/<h1 id="home-title"[^>]*>Dither Every Thing<\/h1>/);
  expect(html).toContain("Start from this sea");
});

test("the window has a works sidebar, a resizable split and no drawn window buttons", () => {
  const html = app(platform("desktop", idle));
  expect(html).toContain('<nav id="sidebar" aria-label="Works"');
  // Starting a work is a row of the sidebar, current on the start, and no longer a title bar button.
  expect(html).toMatch(/<a href="\/" aria-current="page"[^>]*>(?:(?!<\/a>).)*New work/);
  expect(html).not.toMatch(/<button[^>]*>(?:(?!<\/button>).)*New work/);
  expect(html).toMatch(/role="separator"[^>]*aria-valuenow="280"/);
  expect(html).not.toMatch(/minimi[sz]e|maximi[sz]e|close window/i);
});

test("the appearance page has a section for every group of settings", () => {
  const headings = [...page("desktop").matchAll(/<h2[^>]*>([^<]+)<\/h2>/g)].map((match) => match[1]);
  expect(headings).toEqual(["Theme", "Typography", "Wallpaper", "Transparency"]);
});

test("the theme section picks the theme in one row and holds the color mode and the accent", () => {
  const html = page("desktop", { mode: "dark", theme: "paper", accent: "theme" });
  expect(html).toMatch(/data-testid="current-theme"[^>]*>Paper</);
  for (const name of ["Theme", "Previous theme", "Next theme", "More theme actions"]) {
    expect(html).toContain(`aria-label="${name}"`);
  }
  for (const value of ["light", "dark", "system", "auto", "theme"]) {
    expect(html).toMatch(new RegExp(`type="radio"[^>]*value="${value}"`));
  }
  expect(html).toMatch(/checked="" value="dark"/);
  expect(html).toMatch(/checked="" value="theme"/);
  expect(html).not.toMatch(/checked="" value="system"/);
  expect(html).toContain("primary color and focus ring.");
  expect(page("desktop", { theme: "tweakcn:claude" })).toMatch(/data-testid="current-theme"[^>]*>Claude</);
  expect(page("desktop", { theme: "tweakcn:claude" })).toContain("tweakcn preset");
});

test("reset is offered once a setting differs from the defaults", () => {
  expect(page("web")).not.toContain(">Reset<");
  expect(page("web", { density: "compact" })).toContain(">Reset<");
});

test("the wallpaper section shows an empty state or the library", () => {
  const empty = page("desktop");
  expect(empty).toContain("No wallpapers yet");
  expect(empty).not.toContain("Show wallpaper");
  expect(empty).not.toContain("Advanced wallpaper");
  const library = page("desktop", {}, addImages(defaultPreferences, [dunes]));
  expect(library).toContain('aria-label="Use Dunes"');
  expect(library).toContain('aria-label="Show wallpaper"');
  expect(library).toContain("1/12");
  expect(library).not.toContain("No wallpapers yet");
});

test("the window material and the accent are shown only where the system has them", () => {
  const desktop = page("desktop");
  for (const title of ["Window material", "Translucent when inactive", "Accent color"]) {
    expect(desktop).toContain(title);
  }
  expect(desktop).toContain("Balanced for the window material.");
  const web = page("web");
  for (const title of ["Window material", "Translucent when inactive", "Accent color"]) {
    expect(web).not.toContain(title);
  }
  expect(web).toContain("Nothing shows through yet: show a wallpaper.");
  expect(page("web", {}, addImages(defaultPreferences, [dunes]))).toContain(
    "Balanced for legibility over the wallpaper.",
  );
});

test("the typography section holds the density, and the theme's fonts are named", () => {
  const html = page("web", { density: "compact", theme: "tweakcn:modern-minimal" });
  expect(html).toMatch(/checked="" value="compact"/);
  expect(html).toContain("This theme uses Inter and JetBrains Mono.");
  expect(page("web")).toContain("fonts, a preset, or your own choice.");
});

test("custom transparency reveals a level for every surface", () => {
  const titles = ["Sidebar and title bar", "Content", "Panels", "Menus and dialogs", "Glass blur"];
  const automatic = page("web");
  expect(automatic).toContain("Surface opacity");
  expect(automatic).not.toContain("Menus and dialogs");
  const custom = page("web", { transparency: { source: "custom" } }, addImages(defaultPreferences, [dunes]));
  for (const title of titles) {
    expect(custom).toContain(`>${title}<`);
  }
  expect(custom).toContain("Set how much shows through each surface.");
});

test("the font source reveals a described preset or the custom families, features and role editor", () => {
  const theme = page("web");
  expect(theme).not.toContain("Interface font");
  expect(theme).not.toContain("Font preset");
  expect(page("web", { typography: { source: "preset" } })).toContain("Font preset");
  expect(page("web", { typography: { source: "preset", preset: "reading" } })).toContain(
    "A serif for session content; the interface and code keep the system fonts.",
  );
  const custom = page("web", { typography: { source: "custom" } });
  for (const title of ["Interface font", "Content font", "Code font", "Optical sizing", "Code ligatures"]) {
    expect(custom).toContain(title);
  }
  expect(custom).toContain("Advanced typography");
});

function settings(page: SettingsPage, target: Platform): string {
  return renderToString(
    <TextContext value={texts[target.language.get().language]}>
      <AppearanceContext value={new LiveAppearance(target)}>
        <SettingsView page={page} platform={target} />
      </AppearanceContext>
    </TextContext>,
  );
}

function shown(html: string): string[] {
  const visible = html.replace(/<(code|script|style)[^>]*>[\s\S]*?<\/\1>/g, "");
  const nodes = [...visible.matchAll(/>([^<]+)</g)].map((match) => match[1] ?? "");
  const attributes = [...visible.matchAll(/(?:aria-label|title|alt|placeholder)="([^"]*)"/g)].map(
    (match) => match[1] ?? "",
  );
  return [...nodes, ...attributes]
    .map((value) =>
      value
        .replace(/&quot;/g, '"')
        .replace(/&#x27;/g, "'")
        .replace(/&amp;/g, "&"),
    )
    .filter((value) => value.trim() !== "");
}

const names = new Set([
  "Dither",
  "Every",
  "Thing",
  "Game",
  "Boy",
  "Macintosh",
  "PICO",
  "CGA",
  "ZX",
  "Spectrum",
  "ASCII",
  "Atkinson",
  "Bayer",
  "JPEG",
  "GIF",
  "WebP",
  "TIFF",
  "BMP",
  "Paper",
  "Slate",
  "Geist",
  "Mono",
  "HUD",
  "Alt",
  "JPG",
  "PNG",
  "macOS",
  "Web",
  "Ag",
  "px",
  "Dunes",
  "tweakcn",
]);

test("the settings open on General, where the language is chosen", () => {
  const system = settings("general", platform("desktop", idle, defaultPreferences, macSurface, "system", "en"));
  expect(system).toContain(">General<");
  expect(system).toContain("Display language");
  expect(system).toContain("System (English)");
  expect(system).toContain("Follows the order of languages in your system settings.");
  expect(settings("general", platform("desktop", idle, defaultPreferences, macSurface, "system", "zh-Hans"))).toContain(
    "跟随系统（简体中文）",
  );
  const english = settings("general", platform("desktop", idle, defaultPreferences, macSurface, "en", "zh-Hans"));
  expect(english).toContain("Menu items and dialogs drawn by the system keep the system language.");
  const web = settings("general", platform("web", null, defaultPreferences, webSurface, "zh-Hans", "en"));
  expect(web).toContain(">通用<");
  expect(web).toContain("简体中文");
  expect(web).toContain("立即生效。");
});

test("in Chinese the window and every settings page are written in Chinese", () => {
  const library = applyPatch(addImages(defaultPreferences, [dunes]), {
    transparency: { source: "custom" },
    typography: { source: "custom" },
  });
  const geist = applyPatch(defaultPreferences, { typography: { source: "preset", preset: "geist" } });
  const chinese = (kind: Platform["kind"], preferences = library): Platform =>
    platform(kind, kind === "desktop" ? idle : null, preferences, undefined, "zh-Hans", "zh-Hans");
  const pages: string[] = [
    renderToString(
      <TextContext value={texts["zh-Hans"]}>
        <App platform={chinese("desktop")} appearance={new LiveAppearance(chinese("desktop"))} />
      </TextContext>,
    ),
    ...(["general", "appearance", "about"] as const).flatMap((name) => [
      settings(name, chinese("desktop")),
      settings(name, chinese("web")),
      settings(name, chinese("desktop", defaultPreferences)),
      settings(name, chinese("desktop", geist)),
    ]),
  ];
  const english = pages.flatMap(shown).flatMap((value) => value.match(/[A-Za-z]{2,}/g) ?? []);
  expect(english.filter((word) => !names.has(word))).toEqual([]);
  const appearance = settings("appearance", chinese("desktop"));
  expect([...appearance.matchAll(/<h2[^>]*>([^<]+)<\/h2>/g)].map((match) => match[1])).toEqual([
    "主题",
    "排版",
    "壁纸",
    "透明度",
  ]);
  expect(settings("appearance", chinese("desktop", geist))).toContain("Geist 没有中文字形，中文仍使用系统字体。");
});
