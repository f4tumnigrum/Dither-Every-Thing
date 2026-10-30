import { fontFamilies } from "./styles";
import type { Theme } from "./theme";

export const uiFonts = ["theme-sans", "system", "geist"] as const;
export const contentFonts = ["theme-sans", "theme-serif", "system", "geist", "serif"] as const;
export const codeFonts = ["theme-mono", "system-mono", "geist-mono"] as const;
export type UiFont = (typeof uiFonts)[number];
export type ContentFont = (typeof contentFonts)[number];
export type CodeFont = (typeof codeFonts)[number];
export type FontId = UiFont | ContentFont | CodeFont;
export type ThemeFontId = "theme-sans" | "theme-serif" | "theme-mono";
export type FixedFontId = Exclude<FontId, ThemeFontId>;

export interface Font {
  readonly stack: string;
}

export const fonts: Readonly<Record<FixedFontId, Font>> = {
  system: {
    stack:
      'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", Roboto, Ubuntu, Cantarell, "Noto Sans", sans-serif',
  },
  geist: { stack: '"Geist Variable", system-ui, -apple-system, "Segoe UI", sans-serif' },
  serif: {
    stack:
      '"Iowan Old Style", Charter, "Sitka Text", Cambria, "Noto Serif", Georgia, "Songti SC", "Noto Serif CJK SC", "Source Han Serif SC", SimSun, serif',
  },
  "system-mono": {
    stack:
      'ui-monospace, "SF Mono", SFMono-Regular, Menlo, "Cascadia Code", "Cascadia Mono", Consolas, "Liberation Mono", "DejaVu Sans Mono", monospace',
  },
  "geist-mono": {
    stack: '"Geist Mono Variable", ui-monospace, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace',
  },
};

export interface FontSet {
  readonly ui: UiFont;
  readonly content: ContentFont;
  readonly code: CodeFont;
}

export const presetIds = ["system", "geist", "reading"] as const;
export type PresetId = (typeof presetIds)[number];

export interface Preset {
  readonly fonts: FontSet;
}

export const presets: Readonly<Record<PresetId, Preset>> = {
  system: { fonts: { ui: "system", content: "system", code: "system-mono" } },
  geist: { fonts: { ui: "geist", content: "geist", code: "geist-mono" } },
  reading: { fonts: { ui: "system", content: "serif", code: "system-mono" } },
};

const themeFontKeys = { "theme-sans": "font-sans", "theme-serif": "font-serif", "theme-mono": "font-mono" } as const;

export function isThemeFont(id: FontId): id is ThemeFontId {
  return id in themeFontKeys;
}

const bundledFaces: Readonly<Record<string, string>> = {
  inter: "Inter Variable",
  montserrat: "Montserrat Variable",
  "dm sans": "DM Sans Variable",
  "plus jakarta sans": "Plus Jakarta Sans Variable",
  outfit: "Outfit Variable",
  "open sans": "Open Sans Variable",
  "libre baskerville": "Libre Baskerville Variable",
  "source code pro": "Source Code Pro Variable",
  roboto: "Roboto Variable",
  quicksand: "Quicksand Variable",
  oxanium: "Oxanium Variable",
  merriweather: "Merriweather Variable",
  lora: "Lora Variable",
  "source serif 4": "Source Serif 4 Variable",
  "playfair display": "Playfair Display Variable",
  "jetbrains mono": "JetBrains Mono Variable",
  "fira code": "Fira Code Variable",
  "roboto mono": "Roboto Mono Variable",
  geist: "Geist Variable",
  "geist mono": "Geist Mono Variable",
  poppins: "Poppins",
  "architects daughter": "Architects Daughter",
  antic: "Antic",
  "space mono": "Space Mono",
  "ibm plex mono": "IBM Plex Mono",
  "ubuntu mono": "Ubuntu Mono",
};

export function familyName(family: string): string {
  return family.replace(/^(["'])(.*)\1$/, "$2");
}

export function bundledFace(family: string): string | null {
  return bundledFaces[familyName(family).toLowerCase()] ?? null;
}

export function withBundledFaces(stack: string): string {
  const families = fontFamilies(stack);
  const named = new Set(families.map((family) => familyName(family).toLowerCase()));
  return families
    .flatMap((family) => {
      const face = bundledFace(family);
      return face === null || named.has(face.toLowerCase()) ? [family] : [family, `"${face}"`];
    })
    .join(", ");
}

export function fontStack(id: FontId, theme: Theme): string {
  return withBundledFaces(isThemeFont(id) ? theme.styles.light[themeFontKeys[id]] : fonts[id].stack);
}

const genericFamilies = new Set([
  "system-ui",
  "-apple-system",
  "blinkmacsystemfont",
  "ui-sans-serif",
  "ui-serif",
  "ui-monospace",
  "ui-rounded",
  "sans-serif",
  "serif",
  "monospace",
  "sfmono-regular",
]);

export function namedFamily(stack: string): string | null {
  const first = familyName(fontFamilies(stack)[0] ?? "");
  return first === "" || genericFamilies.has(first.toLowerCase()) ? null : first;
}
