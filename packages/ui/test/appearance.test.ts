import { expect, test } from "vitest";
import {
  addImages,
  applyPatch,
  clearImages,
  decodable,
  defaultPreferences,
  fingerprint,
  imageHeader,
  imageName,
  isDefault,
  isMacMaterial,
  parsePreferences,
  removeImage,
  resetPatch,
  resolveLevels,
  resolveTypography,
  restorePatch,
  builtInThemes,
  defaultStyles,
  ditherThemes,
  srgbHex,
  wallpaperFor,
  windowColors,
  wallpaperLevels,
  windowLevels,
  type WallpaperImage,
} from "../src/shell";

function picture(id: string, checksum: string): WallpaperImage {
  return { id, name: id.slice(0, 4), format: "jpg", width: 3840, height: 2400, checksum };
}

const first = picture("0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11", "a".repeat(64));
const second = picture("4f1c2d3e-0000-4000-8000-000000000000", "b".repeat(64));

test("stored preferences are read leniently", () => {
  expect(parsePreferences(undefined)).toEqual(defaultPreferences);
  expect(parsePreferences("dark")).toEqual(defaultPreferences);
  const parsed = parsePreferences({
    mode: "dark",
    theme: "rose",
    accent: "loud",
    savedThemes: [{ id: "nope", name: "Rose", styles: {} }, "rose"],
    density: "compact",
    material: "mica",
    transparency: {
      material: "glass",
      stayTranslucent: "yes",
      source: "custom",
      levels: { sidebar: 2, content: "half", menus: 0, blur: 12.4 },
    },
    typography: { scale: 9, fonts: { ui: "geist", code: "comic" }, roles: { uiBody: { size: 100, weight: 700 } } },
    wallpaper: {
      enabled: true,
      images: [first, { ...second, id: "nope" }, first],
      light: second.id,
      opacity: 0.333,
      blur: -4,
    },
  });
  expect(parsed.mode).toBe("dark");
  expect(parsed.theme).toBe("dither");
  expect(parsed.accent).toBe("auto");
  expect(parsed.savedThemes).toEqual([]);
  expect(parsed.density).toBe("compact");
  expect(parsed.transparency).toEqual({
    material: "auto",
    stayTranslucent: false,
    source: "custom",
    levels: { sidebar: 1, content: 1, panels: 1, menus: 0.2, blur: 12 },
  });
  expect(parsed.typography.scale).toBe(1.3);
  expect(parsed.typography.fonts).toEqual({ ui: "geist", content: "system", code: "system-mono" });
  expect(parsed.typography.roles).toEqual({ uiBody: { size: 32 } });
  expect(parsed.wallpaper.images).toEqual([first]);
  expect(parsed.wallpaper.light).toBe(first.id);
  expect(parsed.wallpaper.enabled).toBe(true);
  expect(parsed.wallpaper.opacity).toBe(0.34);
  expect(parsed.wallpaper.blur).toBe(0);
  expect(parsePreferences({ wallpaper: { enabled: true } }).wallpaper.enabled).toBe(false);
});

test("role patches merge and a null resets the role", () => {
  const custom = applyPatch(defaultPreferences, { typography: { roles: { code: { size: 14 } } } });
  const heavier = applyPatch(custom, { typography: { roles: { code: { weight: 500 } } } });
  expect(heavier.typography.roles).toEqual({ code: { size: 14, weight: 500 } });
  expect(applyPatch(heavier, { typography: { roles: { code: null } } }).typography.roles).toEqual({});
});

test("wallpaper assignments stay inside the library", () => {
  const one = addImages(defaultPreferences, [first]);
  expect(one.wallpaper).toMatchObject({ enabled: true, light: first.id, dark: null });
  expect(addImages(one, [{ ...first, id: second.id }])).toBe(one);
  const two = applyPatch(addImages(one, [second]), { wallpaper: { dark: second.id } });
  expect(wallpaperFor(two.wallpaper, "light")).toEqual(first);
  expect(wallpaperFor(two.wallpaper, "dark")).toEqual(second);
  expect(applyPatch(two, { wallpaper: { dark: "4f1c2d3e-1111-4000-8000-000000000000" } }).wallpaper.dark).toBeNull();
  const left = removeImage(two, first.id);
  expect(left.wallpaper).toMatchObject({ light: second.id, dark: second.id, enabled: true });
  expect(removeImage(left, second.id).wallpaper).toMatchObject({ images: [], light: null, enabled: false });
  expect(clearImages(two).wallpaper).toMatchObject({ images: [], light: null, dark: null, enabled: false });
  expect(wallpaperFor(applyPatch(two, { wallpaper: { enabled: false } }).wallpaper, "light")).toBeNull();
});

test("surfaces are balanced for the window or the wallpaper unless set by hand", () => {
  expect(resolveLevels(defaultPreferences)).toEqual(windowLevels);
  const shown = addImages(defaultPreferences, [first]);
  expect(resolveLevels(shown)).toEqual(wallpaperLevels);
  expect(resolveLevels(applyPatch(shown, { wallpaper: { enabled: false } }))).toEqual(windowLevels);
  const custom = applyPatch(shown, { transparency: { source: "custom", levels: { content: 0.4, blur: 20 } } });
  expect(resolveLevels(custom)).toEqual({ ...windowLevels, content: 0.4, blur: 20 });
  const back = applyPatch(custom, { transparency: { source: "auto" } });
  expect(resolveLevels(back)).toEqual(wallpaperLevels);
  expect(back.transparency.levels.content).toBe(0.4);
  expect(isMacMaterial("under-window")).toBe(true);
  expect(isMacMaterial("mica")).toBe(false);
  expect(isMacMaterial("none")).toBe(false);
});

test("reset returns to the defaults, keeps the library and can be undone", () => {
  const saved = { id: second.id, name: "Mine", styles: defaultStyles };
  const changed = applyPatch(addImages(defaultPreferences, [first, second]), {
    mode: "dark",
    savedThemes: [saved],
    theme: saved.id,
    accent: "theme",
    transparency: { material: "hud", stayTranslucent: true, source: "custom", levels: { sidebar: 0.3 } },
    typography: { source: "custom", roles: { heading: { size: 22 } } },
    wallpaper: { light: second.id, blur: 12 },
  });
  expect(isDefault(defaultPreferences)).toBe(true);
  expect(isDefault(changed)).toBe(false);
  const reset = applyPatch(changed, resetPatch);
  expect(isDefault(reset)).toBe(true);
  expect(reset.wallpaper.images).toEqual([first, second]);
  expect(reset.savedThemes).toEqual([saved]);
  expect(reset.theme).toBe("dither");
  expect(reset.accent).toBe("auto");
  expect(reset.wallpaper.enabled).toBe(false);
  expect(applyPatch(reset, restorePatch(changed))).toEqual(changed);
});

test("typography comes from the theme, a preset or custom choices", () => {
  const paper = resolveTypography(applyPatch(defaultPreferences, { theme: "paper" }));
  expect(paper.fonts).toEqual({ ui: "theme-sans", content: "theme-serif", code: "theme-mono" });
  expect(paper.stacks.content).toContain("Iowan Old Style");
  const tweakcn = resolveTypography(applyPatch(defaultPreferences, { theme: "tweakcn:modern-minimal" }));
  expect(tweakcn.stacks.ui).toBe('Inter, "Inter Variable", sans-serif');
  expect(tweakcn.stacks.code).toBe('JetBrains Mono, "JetBrains Mono Variable", monospace');
  const preset = resolveTypography(
    applyPatch(defaultPreferences, { typography: { source: "preset", preset: "geist" } }),
  );
  expect(preset.stacks.code).toContain("Geist Mono Variable");
  const custom = resolveTypography(
    applyPatch(defaultPreferences, {
      typography: { source: "custom", scale: 1.2, roles: { uiBody: { size: 15 } }, ligatures: true },
    }),
  );
  expect(custom.roles.uiBody).toEqual({ size: 18, lineHeight: 21.6, weight: 400 });
  expect(custom.ligatures).toBe(true);
  const ignored = resolveTypography(
    applyPatch(defaultPreferences, { typography: { roles: { uiBody: { size: 15 } } } }),
  );
  expect(ignored.roles.uiBody.size).toBe(13);
});

test("image headers give the format and the size", () => {
  const png = new Uint8Array(24);
  png.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]);
  png.set([0, 0, 0x0f, 0x00, 0, 0, 0x08, 0x70], 16);
  expect(imageHeader(png)).toEqual({ format: "png", width: 3840, height: 2160 });
  const jpeg = Uint8Array.from([
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x4a, 0x46, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x04, 0x38, 0x07, 0x80, 0x03,
  ]);
  expect(imageHeader(jpeg)).toEqual({ format: "jpg", width: 1920, height: 1080 });
  expect(imageHeader(Uint8Array.from([0x47, 0x49, 0x46, 0x38]))).toBeNull();
  expect(imageHeader(jpeg.subarray(0, 12))).toBeNull();
  expect(decodable({ format: "png", width: 3840, height: 2160 })).toBe(true);
  expect(decodable({ format: "png", width: 20_000, height: 10 })).toBe(false);
  expect(decodable({ format: "jpg", width: 10_000, height: 10_000 })).toBe(false);
});

test("names come from the file name without its folder, extension or control characters", () => {
  expect(imageName("C:\\Pictures\\Dunes\u0007 at  dusk.final.JPG")).toBe("Dunes at dusk.final");
  expect(imageName("/home/me/.png")).toBe("Wallpaper");
  expect(imageName("x".repeat(200)).length).toBe(120);
  expect(fingerprint(Uint8Array.from([1, 2, 3]))).toMatch(/^[0-9a-f]{16}$/);
  expect(fingerprint(Uint8Array.from([1, 2, 3]))).not.toBe(fingerprint(Uint8Array.from([1, 2, 4])));
});

test("each theme opens its windows in the color of its sidebar", () => {
  for (const theme of builtInThemes) {
    for (const scheme of ["light", "dark"] as const) {
      const colors = windowColors(theme, scheme);
      expect(colors.background, `${theme.id} ${scheme}`).toBe(srgbHex(theme.styles[scheme].sidebar));
      expect(colors.background).toMatch(/^#[0-9a-f]{6}$/);
      expect(colors.symbols).toMatch(/^#[0-9a-f]{6}$/);
    }
  }
  for (const theme of ditherThemes) {
    expect(windowColors(theme, "light").background).toBe(theme.styles.light.sidebar);
    expect(windowColors(theme, "dark").background).toBe(theme.styles.dark.sidebar);
  }
});
