import { srgbHex } from "./color";
import { fonts, type FontSet } from "./fonts";
import { normalizeStyles, type PartialStyles, type StyleKey, type ThemeStyles } from "./styles";
import { presets as tweakcnPresets } from "./tweakcn/presets";

export type Scheme = "light" | "dark";

export type ThemeSource = "dither" | "tweakcn" | "saved";

export const ditherThemeIds = ["dither", "paper", "slate"] as const;
export type DitherThemeId = (typeof ditherThemeIds)[number];

export function isDitherThemeId(id: string): id is DitherThemeId {
  return (ditherThemeIds as readonly string[]).includes(id);
}

export interface Theme {
  readonly id: string;
  readonly name: string;
  readonly source: ThemeSource;
  readonly styles: ThemeStyles;
  readonly accent: "system" | "theme";
  readonly reading: "sans" | "serif";
}

export interface SavedTheme {
  readonly id: string;
  readonly name: string;
  readonly styles: ThemeStyles;
}

export interface WindowColors {
  readonly background: string;
  readonly symbols: string;
}

interface Palette {
  readonly background: string;
  readonly foreground: string;
  readonly card: string;
  readonly popover: string;
  readonly primary: string;
  readonly primaryForeground: string;
  readonly secondary: string;
  readonly muted: string;
  readonly mutedForeground: string;
  readonly accent: string;
  readonly destructive: string;
  readonly border: string;
  readonly input: string;
  readonly ring: string;
  readonly sidebar: string;
  readonly sidebarAccent: string;
}

const grays = {
  "chart-1": "oklch(0.87 0 0)",
  "chart-2": "oklch(0.556 0 0)",
  "chart-3": "oklch(0.439 0 0)",
  "chart-4": "oklch(0.371 0 0)",
  "chart-5": "oklch(0.269 0 0)",
} as const;

function props(palette: Palette): Partial<Record<StyleKey, string>> {
  return {
    background: palette.background,
    foreground: palette.foreground,
    card: palette.card,
    "card-foreground": palette.foreground,
    popover: palette.popover,
    "popover-foreground": palette.foreground,
    primary: palette.primary,
    "primary-foreground": palette.primaryForeground,
    secondary: palette.secondary,
    "secondary-foreground": palette.foreground,
    muted: palette.muted,
    "muted-foreground": palette.mutedForeground,
    accent: palette.accent,
    "accent-foreground": palette.foreground,
    destructive: palette.destructive,
    "destructive-foreground": "oklch(0.985 0 0)",
    border: palette.border,
    input: palette.input,
    ring: palette.ring,
    ...grays,
    sidebar: palette.sidebar,
    "sidebar-foreground": palette.foreground,
    "sidebar-primary": palette.primary,
    "sidebar-primary-foreground": palette.primaryForeground,
    "sidebar-accent": palette.sidebarAccent,
    "sidebar-accent-foreground": palette.foreground,
    "sidebar-border": palette.border,
    "sidebar-ring": palette.ring,
  };
}

function ditherTheme(
  id: DitherThemeId,
  name: string,
  light: Palette,
  dark: Palette,
  set: FontSet,
  reading: Theme["reading"],
): Theme {
  const shared = {
    "font-sans": fonts[set.ui === "geist" ? "geist" : "system"].stack,
    "font-serif": fonts.serif.stack,
    "font-mono": fonts[set.code === "geist-mono" ? "geist-mono" : "system-mono"].stack,
  };
  const styles: PartialStyles = { light: { ...props(light), ...shared }, dark: props(dark) };
  return { id, name, source: "dither", styles: normalizeStyles(styles), accent: "system", reading };
}

export const defaultTheme: Theme = ditherTheme(
  "dither",
  "Dither",
  {
    background: "#ffffff",
    foreground: "oklch(0.145 0 0)",
    card: "#ffffff",
    popover: "#ffffff",
    primary: "oklch(0.205 0 0)",
    primaryForeground: "oklch(0.985 0 0)",
    secondary: "oklch(0.97 0 0)",
    muted: "oklch(0.97 0 0)",
    mutedForeground: "oklch(0.52 0 0)",
    accent: "oklch(0.97 0 0)",
    destructive: "oklch(0.577 0.245 27.325)",
    border: "oklch(0.91 0 0)",
    input: "oklch(0.91 0 0)",
    ring: "oklch(0.615 0 0)",
    sidebar: "#f3f3f3",
    sidebarAccent: "oklch(0 0 0 / 5%)",
  },
  {
    background: "#212121",
    foreground: "oklch(0.985 0 0)",
    card: "#262626",
    popover: "#2b2b2b",
    primary: "oklch(0.922 0 0)",
    primaryForeground: "oklch(0.205 0 0)",
    secondary: "oklch(0.3 0 0)",
    muted: "oklch(0.3 0 0)",
    mutedForeground: "oklch(0.72 0 0)",
    accent: "oklch(0.3 0 0)",
    destructive: "oklch(0.704 0.191 22.216)",
    border: "oklch(1 0 0 / 10%)",
    input: "oklch(1 0 0 / 15%)",
    ring: "oklch(0.58 0 0)",
    sidebar: "#181818",
    sidebarAccent: "oklch(1 0 0 / 7%)",
  },
  { ui: "system", content: "system", code: "system-mono" },
  "sans",
);

export const ditherThemes: readonly Theme[] = [
  defaultTheme,
  ditherTheme(
    "paper",
    "Paper",
    {
      background: "#fcfbf8",
      foreground: "oklch(0.24 0.012 60)",
      card: "#fffefb",
      popover: "#fffefb",
      primary: "oklch(0.3 0.016 60)",
      primaryForeground: "oklch(0.98 0.005 85)",
      secondary: "oklch(0.955 0.009 80)",
      muted: "oklch(0.955 0.009 80)",
      mutedForeground: "oklch(0.52 0.018 65)",
      accent: "oklch(0.955 0.009 80)",
      destructive: "oklch(0.56 0.2 28)",
      border: "oklch(0.9 0.013 80)",
      input: "oklch(0.87 0.015 80)",
      ring: "oklch(0.65 0.01 70)",
      sidebar: "#f2efe8",
      sidebarAccent: "oklch(0.3 0.03 60 / 7%)",
    },
    {
      background: "#22201d",
      foreground: "oklch(0.93 0.012 80)",
      card: "#282522",
      popover: "#2d2a26",
      primary: "oklch(0.9 0.015 80)",
      primaryForeground: "#22201d",
      secondary: "oklch(0.31 0.01 70)",
      muted: "oklch(0.31 0.01 70)",
      mutedForeground: "oklch(0.7 0.02 75)",
      accent: "oklch(0.31 0.01 70)",
      destructive: "oklch(0.7 0.18 25)",
      border: "oklch(0.95 0.03 80 / 11%)",
      input: "oklch(0.95 0.03 80 / 16%)",
      ring: "oklch(0.56 0.01 75)",
      sidebar: "#1a1816",
      sidebarAccent: "oklch(0.95 0.03 80 / 7%)",
    },
    { ui: "system", content: "serif", code: "system-mono" },
    "serif",
  ),
  ditherTheme(
    "slate",
    "Slate",
    {
      background: "#fcfdfe",
      foreground: "oklch(0.21 0.02 260)",
      card: "#ffffff",
      popover: "#ffffff",
      primary: "oklch(0.27 0.03 260)",
      primaryForeground: "oklch(0.985 0.003 250)",
      secondary: "oklch(0.965 0.006 250)",
      muted: "oklch(0.965 0.006 250)",
      mutedForeground: "oklch(0.53 0.025 257)",
      accent: "oklch(0.965 0.006 250)",
      destructive: "oklch(0.58 0.21 25)",
      border: "oklch(0.91 0.009 255)",
      input: "oklch(0.88 0.012 255)",
      ring: "oklch(0.64 0.015 258)",
      sidebar: "#eef1f5",
      sidebarAccent: "oklch(0.3 0.04 260 / 6%)",
    },
    {
      background: "#1b2028",
      foreground: "oklch(0.94 0.008 250)",
      card: "#20262f",
      popover: "#252c36",
      primary: "oklch(0.92 0.01 250)",
      primaryForeground: "#1b2028",
      secondary: "oklch(0.31 0.02 258)",
      muted: "oklch(0.31 0.02 258)",
      mutedForeground: "oklch(0.7 0.025 255)",
      accent: "oklch(0.31 0.02 258)",
      destructive: "oklch(0.7 0.19 23)",
      border: "oklch(0.9 0.04 255 / 11%)",
      input: "oklch(0.9 0.04 255 / 16%)",
      ring: "oklch(0.56 0.02 255)",
      sidebar: "#14181e",
      sidebarAccent: "oklch(0.9 0.04 255 / 7%)",
    },
    { ui: "geist", content: "geist", code: "geist-mono" },
    "sans",
  ),
];

const tweakcnPrefix = "tweakcn:";

export const tweakcnThemes: readonly Theme[] = Object.entries(tweakcnPresets).map(([id, preset]) => ({
  id: `${tweakcnPrefix}${id}`,
  name: preset.label,
  source: "tweakcn",
  styles: normalizeStyles(preset.styles),
  accent: "theme",
  reading: "sans",
}));

export const builtInThemes: readonly Theme[] = [...ditherThemes, ...tweakcnThemes];

export const defaultThemeId = "dither";

export const maxSavedThemes = 24;

export function tweakcnPreset(theme: Theme): string | null {
  return theme.source === "tweakcn" ? theme.id.slice(tweakcnPrefix.length) : null;
}

export function savedThemeOf(saved: SavedTheme): Theme {
  return { id: saved.id, name: saved.name, source: "saved", styles: saved.styles, accent: "theme", reading: "sans" };
}

export function findTheme(id: string, saved: readonly SavedTheme[]): Theme | null {
  const builtIn = builtInThemes.find((theme) => theme.id === id);
  if (builtIn !== undefined) {
    return builtIn;
  }
  const own = saved.find((theme) => theme.id === id);
  return own === undefined ? null : savedThemeOf(own);
}

export const tweakcnEditor = "https://tweakcn.com/editor/theme";

export function tweakcnUrl(theme: Theme): string {
  const preset = tweakcnPreset(theme);
  return preset === null ? tweakcnEditor : `${tweakcnEditor}?theme=${preset}`;
}

export function matchesTheme(theme: Theme, query: string): boolean {
  const words = query
    .toLowerCase()
    .split(/\s+/)
    .filter((word) => word !== "");
  const haystack = `${theme.name} ${theme.id}`.toLowerCase();
  return words.every((word) => haystack.includes(word));
}

export function windowColors(theme: Theme, scheme: Scheme): WindowColors {
  const props = theme.styles[scheme];
  return {
    background: srgbHex(props.sidebar) ?? (scheme === "dark" ? "#181818" : "#f3f3f3"),
    symbols: srgbHex(props["sidebar-foreground"]) ?? (scheme === "dark" ? "#ffffff" : "#1b1b1b"),
  };
}

export const roles = [
  "uiNano",
  "uiMicro",
  "uiCaption",
  "uiLabel",
  "uiBody",
  "uiTitle",
  "contentSmall",
  "contentBody",
  "headingSmall",
  "heading",
  "code",
  "kbd",
] as const;

export type Role = (typeof roles)[number];
export type Weight = 400 | 500 | 600;
export const weights: readonly Weight[] = [400, 500, 600];

export interface RoleMetrics {
  readonly size: number;
  readonly lineHeight: number;
  readonly weight: Weight;
}

export const baseRoles: Readonly<Record<Role, RoleMetrics>> = {
  uiNano: { size: 9, lineHeight: 12, weight: 500 },
  uiMicro: { size: 10, lineHeight: 14, weight: 500 },
  uiCaption: { size: 11, lineHeight: 16, weight: 400 },
  uiLabel: { size: 12, lineHeight: 16, weight: 500 },
  uiBody: { size: 13, lineHeight: 18, weight: 400 },
  uiTitle: { size: 14, lineHeight: 20, weight: 600 },
  contentSmall: { size: 13, lineHeight: 22, weight: 400 },
  contentBody: { size: 15, lineHeight: 24, weight: 400 },
  headingSmall: { size: 16, lineHeight: 22, weight: 600 },
  heading: { size: 18, lineHeight: 26, weight: 600 },
  code: { size: 13, lineHeight: 20, weight: 400 },
  kbd: { size: 11, lineHeight: 16, weight: 500 },
};

export const roleFamily: Readonly<Record<Role, keyof FontSet>> = {
  uiNano: "ui",
  uiMicro: "ui",
  uiCaption: "ui",
  uiLabel: "ui",
  uiBody: "ui",
  uiTitle: "ui",
  contentSmall: "content",
  contentBody: "content",
  headingSmall: "ui",
  heading: "ui",
  code: "code",
  kbd: "code",
};

export function roleVariable(role: Role): string {
  return `--type-${role.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`)}`;
}
