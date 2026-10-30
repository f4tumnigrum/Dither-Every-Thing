import type { Readable, Surface } from "../platform";
import {
  colorKeys,
  resolveAccent,
  resolveLevels,
  resolveTypography,
  roles,
  roleVariable,
  shadowNames,
  shadowScale,
  themeFor,
  trackingLength,
  wallpaperShown,
  type Preferences,
} from "../shell";
import { loadFonts } from "./fonts";

function mark(root: HTMLElement, name: string, value: string | null): void {
  if (value === null) {
    root.removeAttribute(`data-${name}`);
  } else {
    root.setAttribute(`data-${name}`, value);
  }
}

function percent(value: number): string {
  return `${String(Math.round(value * 100))}%`;
}

function glass(blur: number): string {
  return blur > 0 ? `blur(${String(blur)}px) saturate(1.08)` : "none";
}

function paint(root: HTMLElement, preferences: Preferences, surface: Surface): void {
  const style = root.style;
  const theme = themeFor(preferences);
  const { light, dark } = theme.styles;
  for (const key of colorKeys) {
    style.setProperty(`--theme-${key}`, `light-dark(${light[key]}, ${dark[key]})`);
  }
  const lightShadows = shadowScale(light);
  const darkShadows = shadowScale(dark);
  for (const name of shadowNames) {
    style.setProperty(`--theme-light-${name}`, lightShadows[name]);
    style.setProperty(`--theme-dark-${name}`, darkShadows[name]);
  }
  style.setProperty("--radius", light.radius);
  style.setProperty("--theme-tracking", trackingLength(light));
  style.setProperty("--spacing", light.spacing);
  const type = resolveTypography(preferences);
  loadFonts([type.stacks.ui, type.stacks.content, type.stacks.code]);
  style.setProperty("--font-ui", type.stacks.ui);
  style.setProperty("--font-content", type.stacks.content);
  style.setProperty("--font-code", type.stacks.code);
  style.setProperty("--font-optical-sizing", type.opticalSizing ? "auto" : "none");
  style.setProperty("--font-code-ligatures", type.ligatures ? "normal" : "none");
  for (const role of roles) {
    const prefix = roleVariable(role);
    const metrics = type.roles[role];
    style.setProperty(`${prefix}-size`, `${String(metrics.size)}px`);
    style.setProperty(`${prefix}-line-height`, `${String(metrics.lineHeight)}px`);
    style.setProperty(`${prefix}-weight`, String(metrics.weight));
  }
  const levels = resolveLevels(preferences);
  style.setProperty("--level-sidebar", percent(levels.sidebar));
  style.setProperty("--level-content", percent(levels.content));
  style.setProperty("--level-panels", percent(levels.panels));
  style.setProperty("--level-menus", percent(levels.menus));
  style.setProperty("--level-glass", glass(levels.blur));
  style.setProperty("--level-menu-glass", glass(levels.menus < 1 ? levels.blur : 0));
  if (surface.accent === null) {
    style.removeProperty("--accent-system");
  } else {
    style.setProperty("--accent-system", surface.accent);
  }
  mark(root, "scheme", preferences.mode === "system" ? null : preferences.mode);
  mark(root, "theme", theme.id);
  mark(root, "accent", resolveAccent(preferences) === "system" ? "system" : null);
  mark(root, "density", preferences.density);
  mark(root, "material", surface.material === "none" ? null : surface.material);
  mark(root, "inactive", preferences.transparency.stayTranslucent ? "translucent" : null);
  mark(root, "wallpaper", wallpaperShown(preferences.wallpaper) ? "" : null);
}

export function paintRoot(root: HTMLElement, appearance: Readable<Preferences>, surface: Readable<Surface>): void {
  const repaint = (): void => {
    paint(root, appearance.get(), surface.get());
  };
  repaint();
  appearance.subscribe(repaint);
  surface.subscribe(repaint);
}
