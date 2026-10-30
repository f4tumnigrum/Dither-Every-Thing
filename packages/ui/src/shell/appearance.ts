import { codeFonts, contentFonts, fontStack, presetIds, presets, uiFonts, type FontSet, type PresetId } from "./fonts";
import type { ImageFormat } from "./image";
import { parseStyles } from "./styles";
import {
  baseRoles,
  defaultTheme,
  defaultThemeId,
  findTheme,
  maxSavedThemes,
  roles,
  weights,
  type Role,
  type RoleMetrics,
  type SavedTheme,
  type Scheme,
  type Theme,
  type Weight,
} from "./theme";

export const modes = ["system", "light", "dark"] as const;
export const densities = ["comfortable", "compact"] as const;
export const accents = ["auto", "theme", "system"] as const;
/** How much the palette of the work on screen colors the interface. */
export const artworks = ["quiet", "accent", "full"] as const;
export const macMaterials = [
  "sidebar",
  "under-window",
  "under-page",
  "window",
  "content",
  "titlebar",
  "header",
  "popover",
  "menu",
  "sheet",
  "hud",
  "fullscreen-ui",
  "tooltip",
  "selection",
] as const;
export const windowsMaterials = ["mica", "tabbed", "acrylic"] as const;
export const materialChoices = ["auto", ...macMaterials, ...windowsMaterials, "solid"] as const;
export const levelSources = ["auto", "custom"] as const;
export const fontSources = ["theme", "preset", "custom"] as const;
export const fits = ["cover", "contain", "stretch", "tile"] as const;
export const overlays = ["theme", "dark", "light", "none"] as const;

export type Mode = (typeof modes)[number];
export type Density = (typeof densities)[number];
export type AccentChoice = (typeof accents)[number];
export type Artwork = (typeof artworks)[number];
export type MacMaterial = (typeof macMaterials)[number];
export type WindowsMaterial = (typeof windowsMaterials)[number];
export type MaterialChoice = (typeof materialChoices)[number];
export type Material = MacMaterial | WindowsMaterial | "none";
export type LevelSource = (typeof levelSources)[number];
export type FontSource = (typeof fontSources)[number];
export type Fit = (typeof fits)[number];
export type Overlay = (typeof overlays)[number];

export interface Range {
  readonly min: number;
  readonly max: number;
  readonly step: number;
}

export const ranges = {
  scale: { min: 0.9, max: 1.3, step: 0.05 },
  size: { min: 9, max: 32, step: 0.5 },
  lineHeight: { min: 11, max: 48, step: 0.5 },
  opacity: { min: 0.2, max: 1, step: 0.02 },
  blur: { min: 0, max: 32, step: 1 },
  tint: { min: 0, max: 0.8, step: 0.02 },
  position: { min: 0, max: 100, step: 1 },
  surface: { min: 0, max: 1, step: 0.01 },
  menu: { min: 0.2, max: 1, step: 0.01 },
  glass: { min: 0, max: 40, step: 1 },
} as const satisfies Record<string, Range>;

export const maxWallpapers = 12;

export interface WallpaperImage {
  readonly id: string;
  readonly name: string;
  readonly format: ImageFormat;
  readonly width: number;
  readonly height: number;
  readonly checksum: string;
}

export interface Wallpaper {
  readonly enabled: boolean;
  readonly images: readonly WallpaperImage[];
  readonly light: string | null;
  readonly dark: string | null;
  readonly fit: Fit;
  readonly x: number;
  readonly y: number;
  readonly opacity: number;
  readonly blur: number;
  readonly overlay: Overlay;
  readonly tint: number;
}

export interface Levels {
  readonly sidebar: number;
  readonly content: number;
  readonly panels: number;
  readonly menus: number;
  readonly blur: number;
}

export interface Transparency {
  readonly material: MaterialChoice;
  readonly stayTranslucent: boolean;
  readonly source: LevelSource;
  readonly levels: Levels;
}

export type RoleOverrides = Readonly<Partial<Record<Role, Partial<RoleMetrics>>>>;

export interface Typography {
  readonly source: FontSource;
  readonly preset: PresetId;
  readonly scale: number;
  readonly fonts: FontSet;
  readonly roles: RoleOverrides;
  readonly opticalSizing: boolean;
  readonly ligatures: boolean;
}

export interface Preferences {
  readonly mode: Mode;
  readonly theme: string;
  readonly savedThemes: readonly SavedTheme[];
  readonly accent: AccentChoice;
  readonly artwork: Artwork;
  readonly density: Density;
  readonly transparency: Transparency;
  readonly typography: Typography;
  readonly wallpaper: Wallpaper;
}

export interface TypographyPatch {
  readonly source?: FontSource;
  readonly preset?: PresetId;
  readonly scale?: number;
  readonly fonts?: Partial<FontSet>;
  readonly roles?: Readonly<Partial<Record<Role, Partial<RoleMetrics> | null>>>;
  readonly opticalSizing?: boolean;
  readonly ligatures?: boolean;
}

export type WallpaperPatch = Partial<Omit<Wallpaper, "images">>;

export interface TransparencyPatch {
  readonly material?: MaterialChoice;
  readonly stayTranslucent?: boolean;
  readonly source?: LevelSource;
  readonly levels?: Partial<Levels>;
}

export interface AppearancePatch {
  readonly mode?: Mode;
  readonly theme?: string;
  readonly savedThemes?: readonly SavedTheme[];
  readonly accent?: AccentChoice;
  readonly artwork?: Artwork;
  readonly density?: Density;
  readonly transparency?: TransparencyPatch;
  readonly typography?: TypographyPatch;
  readonly wallpaper?: WallpaperPatch;
}

export const windowLevels: Levels = { sidebar: 0, content: 1, panels: 1, menus: 1, blur: 0 };
export const wallpaperLevels: Levels = { sidebar: 0.62, content: 0.74, panels: 0.72, menus: 1, blur: 14 };

export const defaultPreferences: Preferences = {
  mode: "system",
  theme: defaultThemeId,
  savedThemes: [],
  accent: "auto",
  artwork: "accent",
  density: "comfortable",
  transparency: { material: "auto", stayTranslucent: false, source: "auto", levels: windowLevels },
  typography: {
    source: "theme",
    preset: "system",
    scale: 1,
    fonts: presets.system.fonts,
    roles: {},
    opticalSizing: true,
    ligatures: false,
  },
  wallpaper: {
    enabled: false,
    images: [],
    light: null,
    dark: null,
    fit: "cover",
    x: 50,
    y: 50,
    opacity: 0.92,
    blur: 0,
    overlay: "theme",
    tint: 0.12,
  },
};

type Fields = Readonly<Record<string, unknown>>;

function fields(value: unknown): Fields | null {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Fields) : null;
}

function choice<T extends string>(options: readonly T[], value: unknown): T | undefined {
  return options.find((option) => option === value);
}

function flag(value: unknown): boolean | undefined {
  return typeof value === "boolean" ? value : undefined;
}

function amount(value: unknown, range: Range): number | undefined {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return undefined;
  }
  const stepped = range.min + Math.round((value - range.min) / range.step) * range.step;
  return Math.round(Math.min(range.max, Math.max(range.min, stepped)) * 1000) / 1000;
}

function weight(value: unknown): Weight | undefined {
  return weights.find((known) => known === value);
}

const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

export function isImageId(value: unknown): value is string {
  return typeof value === "string" && uuid.test(value);
}

function reference(value: unknown): string | null | undefined {
  if (value === null) {
    return null;
  }
  return isImageId(value) ? value : undefined;
}

function compact<T extends object>(value: { readonly [K in keyof T]-?: T[K] | undefined }): T {
  return Object.fromEntries(Object.entries(value).filter(([, item]) => item !== undefined)) as T;
}

function rolePatch(value: unknown): Partial<RoleMetrics> | null | undefined {
  if (value === null) {
    return null;
  }
  const raw = fields(value);
  if (raw === null) {
    return undefined;
  }
  const metrics = compact<Partial<RoleMetrics>>({
    size: amount(raw["size"], ranges.size),
    lineHeight: amount(raw["lineHeight"], ranges.lineHeight),
    weight: weight(raw["weight"]),
  });
  return Object.keys(metrics).length > 0 ? metrics : undefined;
}

function rolesPatch(value: unknown): TypographyPatch["roles"] {
  const raw = fields(value);
  if (raw === null) {
    return undefined;
  }
  const changes: Partial<Record<Role, Partial<RoleMetrics> | null>> = {};
  for (const role of roles) {
    const change = rolePatch(raw[role]);
    if (change !== undefined) {
      changes[role] = change;
    }
  }
  return changes;
}

function fontsPatch(value: unknown): Partial<FontSet> | undefined {
  const raw = fields(value);
  return raw === null
    ? undefined
    : compact<Partial<FontSet>>({
        ui: choice(uiFonts, raw["ui"]),
        content: choice(contentFonts, raw["content"]),
        code: choice(codeFonts, raw["code"]),
      });
}

function typographyPatch(value: unknown): TypographyPatch | undefined {
  const raw = fields(value);
  return raw === null
    ? undefined
    : compact<TypographyPatch>({
        source: choice(fontSources, raw["source"]),
        preset: choice(presetIds, raw["preset"]),
        scale: amount(raw["scale"], ranges.scale),
        fonts: fontsPatch(raw["fonts"]),
        roles: rolesPatch(raw["roles"]),
        opticalSizing: flag(raw["opticalSizing"]),
        ligatures: flag(raw["ligatures"]),
      });
}

function wallpaperPatch(value: unknown): WallpaperPatch | undefined {
  const raw = fields(value);
  if (raw === null) {
    return undefined;
  }
  return compact<WallpaperPatch>({
    enabled: flag(raw["enabled"]),
    light: reference(raw["light"]),
    dark: reference(raw["dark"]),
    fit: choice(fits, raw["fit"]),
    x: amount(raw["x"], ranges.position),
    y: amount(raw["y"], ranges.position),
    opacity: amount(raw["opacity"], ranges.opacity),
    blur: amount(raw["blur"], ranges.blur),
    overlay: choice(overlays, raw["overlay"]),
    tint: amount(raw["tint"], ranges.tint),
  });
}

function levelsPatch(value: unknown): Partial<Levels> | undefined {
  const raw = fields(value);
  return raw === null
    ? undefined
    : compact<Partial<Levels>>({
        sidebar: amount(raw["sidebar"], ranges.surface),
        content: amount(raw["content"], ranges.surface),
        panels: amount(raw["panels"], ranges.surface),
        menus: amount(raw["menus"], ranges.menu),
        blur: amount(raw["blur"], ranges.glass),
      });
}

function transparencyPatch(value: unknown): TransparencyPatch | undefined {
  const raw = fields(value);
  return raw === null
    ? undefined
    : compact<TransparencyPatch>({
        material: choice(materialChoices, raw["material"]),
        stayTranslucent: flag(raw["stayTranslucent"]),
        source: choice(levelSources, raw["source"]),
        levels: levelsPatch(raw["levels"]),
      });
}

const builtInReference = /^(?:[a-z]{1,16}|tweakcn:[a-z0-9-]{1,64})$/;

function themeId(value: unknown): string | undefined {
  return typeof value === "string" && (builtInReference.test(value) || uuid.test(value)) ? value : undefined;
}

export const maxThemeName = 60;

export function themeName(value: unknown): string | null {
  const name = typeof value === "string" ? value.trim().replace(/\s+/g, " ") : "";
  return name === "" || name.length > maxThemeName ? null : name;
}

function savedTheme(value: unknown): SavedTheme | null {
  const raw = fields(value);
  if (raw === null) {
    return null;
  }
  const { id } = raw;
  const name = themeName(raw["name"]);
  const styles = parseStyles(raw["styles"]);
  if (!isImageId(id) || name === null || styles === null) {
    return null;
  }
  return { id, name, styles };
}

export function parseSavedThemes(value: unknown): SavedTheme[] | undefined {
  if (!Array.isArray(value)) {
    return undefined;
  }
  const saved: SavedTheme[] = [];
  for (const item of value as unknown[]) {
    const parsed = savedTheme(item);
    if (parsed !== null && saved.length < maxSavedThemes && !saved.some((known) => known.id === parsed.id)) {
      saved.push(parsed);
    }
  }
  return saved;
}

export function parsePatch(value: unknown): AppearancePatch {
  const raw = fields(value);
  if (raw === null) {
    return {};
  }
  return compact<AppearancePatch>({
    mode: choice(modes, raw["mode"]),
    theme: themeId(raw["theme"]),
    savedThemes: parseSavedThemes(raw["savedThemes"]),
    accent: choice(accents, raw["accent"]),
    artwork: choice(artworks, raw["artwork"]),
    density: choice(densities, raw["density"]),
    transparency: transparencyPatch(raw["transparency"]),
    typography: typographyPatch(raw["typography"]),
    wallpaper: wallpaperPatch(raw["wallpaper"]),
  });
}

function image(value: unknown): WallpaperImage | null {
  const raw = fields(value);
  if (raw === null) {
    return null;
  }
  const { id, name, format, width, height, checksum } = raw;
  const side = (size: unknown): size is number => Number.isSafeInteger(size) && (size as number) > 0;
  if (
    !isImageId(id) ||
    typeof name !== "string" ||
    name.length === 0 ||
    name.length > 120 ||
    (format !== "jpg" && format !== "png") ||
    !side(width) ||
    !side(height) ||
    typeof checksum !== "string" ||
    !/^[0-9a-f]{8,64}$/.test(checksum)
  ) {
    return null;
  }
  return { id, name, format, width, height, checksum };
}

export function parseImages(value: unknown): WallpaperImage[] {
  const listed: unknown[] = Array.isArray(value) ? value : [];
  const images: WallpaperImage[] = [];
  for (const item of listed) {
    const parsed = image(item);
    if (parsed !== null && images.length < maxWallpapers && !images.some((known) => known.id === parsed.id)) {
      images.push(parsed);
    }
  }
  return images;
}

function settled(wallpaper: Wallpaper): Wallpaper {
  const ids = new Set(wallpaper.images.map((known) => known.id));
  const light =
    wallpaper.light !== null && ids.has(wallpaper.light) ? wallpaper.light : (wallpaper.images[0]?.id ?? null);
  const dark = wallpaper.dark !== null && ids.has(wallpaper.dark) ? wallpaper.dark : null;
  return { ...wallpaper, light, dark, enabled: wallpaper.enabled && light !== null };
}

function mergedTypography(current: Typography, patch: TypographyPatch): Typography {
  const overrides: Partial<Record<Role, Partial<RoleMetrics>>> = {};
  for (const role of roles) {
    const change = patch.roles?.[role];
    const kept = current.roles[role];
    const next = change === null ? undefined : change === undefined ? kept : { ...kept, ...change };
    if (next !== undefined) {
      overrides[role] = next;
    }
  }
  return {
    source: patch.source ?? current.source,
    preset: patch.preset ?? current.preset,
    scale: patch.scale ?? current.scale,
    fonts: { ...current.fonts, ...patch.fonts },
    roles: overrides,
    opticalSizing: patch.opticalSizing ?? current.opticalSizing,
    ligatures: patch.ligatures ?? current.ligatures,
  };
}

function mergedTransparency(current: Transparency, patch: TransparencyPatch): Transparency {
  return {
    material: patch.material ?? current.material,
    stayTranslucent: patch.stayTranslucent ?? current.stayTranslucent,
    source: patch.source ?? current.source,
    levels: { ...current.levels, ...patch.levels },
  };
}

export function applyPatch(current: Preferences, patch: AppearancePatch): Preferences {
  const savedThemes = patch.savedThemes ?? current.savedThemes;
  const theme = patch.theme ?? current.theme;
  return {
    mode: patch.mode ?? current.mode,
    theme: findTheme(theme, savedThemes) === null ? defaultThemeId : theme,
    savedThemes,
    accent: patch.accent ?? current.accent,
    artwork: patch.artwork ?? current.artwork,
    density: patch.density ?? current.density,
    transparency:
      patch.transparency === undefined
        ? current.transparency
        : mergedTransparency(current.transparency, patch.transparency),
    typography:
      patch.typography === undefined ? current.typography : mergedTypography(current.typography, patch.typography),
    wallpaper:
      patch.wallpaper === undefined
        ? current.wallpaper
        : settled({ ...current.wallpaper, ...patch.wallpaper, images: current.wallpaper.images }),
  };
}

export function parsePreferences(value: unknown): Preferences {
  const images = parseImages(fields(fields(value)?.["wallpaper"])?.["images"]);
  const start = { ...defaultPreferences, wallpaper: { ...defaultPreferences.wallpaper, images } };
  return applyPatch(start, { wallpaper: {}, ...parsePatch(value) });
}

export function samePreferences(first: Preferences, second: Preferences): boolean {
  return JSON.stringify(first) === JSON.stringify(second);
}

export function restorePatch(preferences: Preferences): AppearancePatch {
  const { transparency, typography, wallpaper } = preferences;
  return {
    mode: preferences.mode,
    theme: preferences.theme,
    accent: preferences.accent,
    artwork: preferences.artwork,
    density: preferences.density,
    transparency: { ...transparency, levels: { ...transparency.levels } },
    typography: {
      ...typography,
      roles: Object.fromEntries(roles.map((role) => [role, typography.roles[role] ?? null])),
    },
    wallpaper: {
      enabled: wallpaper.enabled,
      light: wallpaper.light,
      dark: wallpaper.dark,
      fit: wallpaper.fit,
      x: wallpaper.x,
      y: wallpaper.y,
      opacity: wallpaper.opacity,
      blur: wallpaper.blur,
      overlay: wallpaper.overlay,
      tint: wallpaper.tint,
    },
  };
}

export const resetPatch: AppearancePatch = restorePatch(defaultPreferences);

export function saveThemePatch(preferences: Preferences, theme: SavedTheme): AppearancePatch {
  return { savedThemes: [...preferences.savedThemes, theme], theme: theme.id };
}

export function renameThemePatch(preferences: Preferences, id: string, name: string): AppearancePatch {
  return { savedThemes: preferences.savedThemes.map((theme) => (theme.id === id ? { ...theme, name } : theme)) };
}

export function removeThemePatch(preferences: Preferences, id: string): AppearancePatch {
  const savedThemes = preferences.savedThemes.filter((theme) => theme.id !== id);
  return preferences.theme === id ? { savedThemes, theme: defaultThemeId } : { savedThemes };
}

export function isDefault(preferences: Preferences): boolean {
  return samePreferences(preferences, applyPatch(preferences, resetPatch));
}

export function addImages(current: Preferences, added: readonly WallpaperImage[]): Preferences {
  const known = current.wallpaper.images;
  const fresh = added.filter(
    (item, index) =>
      !known.some((other) => other.id === item.id || other.checksum === item.checksum) &&
      added.findIndex((other) => other.checksum === item.checksum) === index,
  );
  const images = [...known, ...fresh].slice(0, maxWallpapers);
  if (images.length === known.length) {
    return current;
  }
  return {
    ...current,
    wallpaper: settled({ ...current.wallpaper, images, enabled: true }),
  };
}

export function removeImage(current: Preferences, id: string): Preferences {
  const images = current.wallpaper.images.filter((known) => known.id !== id);
  return { ...current, wallpaper: settled({ ...current.wallpaper, images }) };
}

export function clearImages(current: Preferences): Preferences {
  return { ...current, wallpaper: settled({ ...current.wallpaper, images: [], enabled: false }) };
}

export function themeFor(preferences: Preferences): Theme {
  return findTheme(preferences.theme, preferences.savedThemes) ?? defaultTheme;
}

export function resolveAccent(preferences: Preferences): Theme["accent"] {
  return preferences.accent === "auto" ? themeFor(preferences).accent : preferences.accent;
}

export interface ResolvedTypography {
  readonly preset: PresetId;
  readonly fonts: FontSet;
  readonly stacks: Readonly<Record<keyof FontSet, string>>;
  readonly roles: Readonly<Record<Role, RoleMetrics>>;
  readonly opticalSizing: boolean;
  readonly ligatures: boolean;
}

function scaled(value: number, scale: number): number {
  return Math.round(value * scale * 100) / 100;
}

function themeFonts(theme: Theme): FontSet {
  return { ui: "theme-sans", content: theme.reading === "serif" ? "theme-serif" : "theme-sans", code: "theme-mono" };
}

export function resolveTypography(preferences: Preferences): ResolvedTypography {
  const { typography } = preferences;
  const theme = themeFor(preferences);
  const custom = typography.source === "custom";
  const preset = typography.preset;
  const set = typography.source === "theme" ? themeFonts(theme) : custom ? typography.fonts : presets[preset].fonts;
  const resolved = Object.fromEntries(
    roles.map((role) => {
      const metrics = { ...baseRoles[role], ...(custom ? typography.roles[role] : undefined) };
      return [
        role,
        {
          size: scaled(metrics.size, typography.scale),
          lineHeight: scaled(metrics.lineHeight, typography.scale),
          weight: metrics.weight,
        },
      ];
    }),
  ) as Record<Role, RoleMetrics>;
  return {
    preset,
    fonts: set,
    stacks: { ui: fontStack(set.ui, theme), content: fontStack(set.content, theme), code: fontStack(set.code, theme) },
    roles: resolved,
    opticalSizing: custom ? typography.opticalSizing : true,
    ligatures: custom ? typography.ligatures : false,
  };
}

export function isMacMaterial(value: string): value is MacMaterial {
  return macMaterials.some((material) => material === value);
}

export function wallpaperShown(wallpaper: Wallpaper): boolean {
  return wallpaper.enabled && wallpaper.light !== null;
}

export function resolveLevels(preferences: Preferences): Levels {
  const { transparency } = preferences;
  if (transparency.source === "custom") {
    return transparency.levels;
  }
  return wallpaperShown(preferences.wallpaper) ? wallpaperLevels : windowLevels;
}

export function wallpaperFor(wallpaper: Wallpaper, scheme: Scheme): WallpaperImage | null {
  if (!wallpaper.enabled) {
    return null;
  }
  const id = scheme === "dark" ? (wallpaper.dark ?? wallpaper.light) : wallpaper.light;
  return wallpaper.images.find((known) => known.id === id) ?? null;
}
