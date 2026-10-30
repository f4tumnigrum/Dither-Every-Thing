import { expect, test } from "vitest";
import {
  applyPatch,
  builtInThemes,
  bundledFace,
  defaultPreferences,
  defaultStyles,
  familyName,
  fontFamilies,
  importStyles,
  matchesTheme,
  maxSavedThemes,
  parsePreferences,
  parseSavedThemes,
  removeThemePatch,
  renameThemePatch,
  resolveAccent,
  saveThemePatch,
  shadowScale,
  sharedKeys,
  srgbHex,
  styleKeys,
  styleValue,
  themeCss,
  themeFor,
  tweakcnThemes,
  tweakcnUrl,
  withBundledFaces,
  type StyleKey,
  type ThemeStyles,
} from "../src/shell";
import { presets } from "../src/shell/tweakcn/presets";

const uuid = (n: number): string => `0b9a1c52-5f0e-4d1a-9a37-${String(n).padStart(12, "0")}`;

test("theme values are checked by kind and nothing else gets into the page", () => {
  const colors: readonly (readonly [string, string])[] = [
    ["#ABC", "#abc"],
    ["#11223344", "#11223344"],
    ["oklch(0.5 0.1 200)", "oklch(0.5 0.1 200)"],
    ["oklch(50% 0.1 200deg / 50%)", "oklch(50% 0.1 200deg / 50%)"],
    ["oklch(0.5 none 200)", "oklch(0.5 none 200)"],
    ["hsl(210, 40%, 50%)", "hsl(210, 40%, 50%)"],
    ["rgba(1,2,3,0.5)", "rgba(1,2,3,0.5)"],
    ["color(display-p3 1 0 0)", "color(display-p3 1 0 0)"],
    ["White", "white"],
    ["210 40% 50%", "hsl(210 40% 50%)"],
    ["hsl(1 2% 3%) !important", "hsl(1 2% 3%)"],
  ];
  for (const [given, kept] of colors) {
    expect(styleValue("primary", given), given).toBe(kept);
  }
  for (const rejected of [
    "var(--x)",
    "url(x)",
    "red",
    "rgb(1 2)",
    "rgb(1 2 3 4 5)",
    "oklch(var(--l) 0 0)",
    "calc(1px)",
    "#12345",
    "rgb(1 2 3); background: url(x)",
    "color(foo 1 0 0)",
    "expression(alert(1))",
    "",
  ]) {
    expect(styleValue("primary", rejected), rejected).toBeNull();
  }
  const lengths: readonly (readonly [StyleKey, string, string | null])[] = [
    ["radius", "0.5rem", "0.5rem"],
    ["radius", "4PX", "4px"],
    ["radius", "0", "0"],
    ["shadow-spread", "-1px", "-1px"],
    ["radius", "1vh", null],
    ["radius", "5", null],
    ["radius", "calc(1px + 1px)", null],
    ["spacing", "1e3px", null],
    ["shadow-opacity", ".5", ".5"],
    ["shadow-opacity", "1.0", "1.0"],
    ["shadow-opacity", "2", null],
    ["shadow-opacity", "-0.1", null],
    ["letter-spacing", "normal", "normal"],
    ["letter-spacing", "-0.025em", "-0.025em"],
    ["letter-spacing", "0.5px", "0.5px"],
    ["font-sans", "Inter,  sans-serif", "Inter, sans-serif"],
    ["font-mono", '"Fira Code", monospace', '"Fira Code", monospace'],
    ["font-sans", "'Segoe UI', -apple-system", "'Segoe UI', -apple-system"],
    ["font-sans", "Inter; } body { color: red", null],
    ["font-sans", "url(x)", null],
    ["font-sans", "Inter, var(--x)", null],
  ];
  for (const [key, given, kept] of lengths) {
    expect(styleValue(key, given), `${key} ${given}`).toBe(kept);
  }
});

test("colors convert to sRGB hex for the native window", () => {
  const cases: readonly (readonly [string, string | null])[] = [
    ["#abc", "#aabbcc"],
    ["#AABBCCDD", "#aabbcc"],
    ["oklch(1 0 0)", "#ffffff"],
    ["oklch(0 0 0)", "#000000"],
    ["oklch(0.6279554 0.2576833 29.2338851)", "#ff0000"],
    ["oklab(0.6279554 0.2248631 0.1258463)", "#ff0000"],
    ["hsl(0 100% 50%)", "#ff0000"],
    ["hsl(120deg 100% 25%)", "#008000"],
    ["hsl(-240 100% 25%)", "#008000"],
    ["rgb(0 128 255)", "#0080ff"],
    ["rgb(100%, 0%, 0%)", "#ff0000"],
    ["white", "#ffffff"],
    ["color(display-p3 1 0 0)", null],
    ["var(--x)", null],
  ];
  for (const [given, hex] of cases) {
    expect(srgbHex(given), given).toBe(hex);
  }
});

test("every built-in theme is complete and valid, and its fonts are bundled or the system's", () => {
  expect(builtInThemes.map((theme) => theme.id).slice(0, 3)).toEqual(["dither", "paper", "slate"]);
  expect(tweakcnThemes).toHaveLength(42);
  expect(new Set(builtInThemes.map((theme) => theme.id)).size).toBe(builtInThemes.length);
  for (const [id, preset] of Object.entries(presets)) {
    for (const mode of ["light", "dark"] as const) {
      for (const [key, value] of Object.entries(preset.styles[mode] ?? {})) {
        expect(styleValue(key as StyleKey, value), `${id} ${mode} ${key}`).not.toBeNull();
      }
    }
  }
  const system = new Set([
    "georgia",
    "courier new",
    "times new roman",
    "times",
    "cambria",
    "menlo",
    "courier",
    "signifier",
  ]);
  const generic =
    /^(?:serif|sans-serif|monospace|system-ui|ui-serif|ui-sans-serif|ui-monospace|-apple-system|blinkmacsystemfont)$/;
  for (const theme of builtInThemes) {
    for (const mode of ["light", "dark"] as const) {
      const props = theme.styles[mode];
      expect(Object.keys(props).sort()).toEqual([...styleKeys].sort());
      for (const key of styleKeys) {
        expect(styleValue(key, props[key]), `${theme.id} ${mode} ${key}`).toBe(props[key]);
      }
      expect(srgbHex(props.sidebar), `${theme.id} ${mode}`).not.toBeNull();
    }
  }
  for (const [id, preset] of Object.entries(presets)) {
    for (const value of [preset.styles.light, preset.styles.dark].flatMap((props) => [
      props?.["font-sans"],
      props?.["font-serif"],
      props?.["font-mono"],
    ])) {
      for (const family of fontFamilies(value ?? "").map(familyName)) {
        const known = generic.test(family.toLowerCase()) || system.has(family.toLowerCase());
        expect(known || bundledFace(family) !== null, `${id} ${family}`).toBe(true);
      }
    }
  }
});

const v4 = `@import "tailwindcss";

@custom-variant dark (&:is(.dark *));

:root {
  --background: oklch(1.0000 0 0);
  --foreground: oklch(0.3211 0 0);
  --primary: oklch(0.6231 0.1880 259.8145);
  --font-sans: Inter, sans-serif;
  --radius: 0.375rem;
  --shadow-x: 0;
  --shadow-y: 1px;
  --shadow-blur: 3px;
  --shadow-spread: 0px;
  --shadow-opacity: 0.1;
  --shadow-color: oklch(0 0 0);
  --shadow-2xs: 0 1px 3px 0px hsl(0 0% 0% / 0.05);
  --shadow: 0 1px 3px 0px hsl(0 0% 0% / 0.10), 0 1px 2px -1px hsl(0 0% 0% / 0.10);
  --tracking-normal: 0em;
  --spacing: 0.25rem;
}

.dark {
  --background: oklch(0.2046 0 0);
  --foreground: oklch(0.9219 0 0);
  --font-sans: Inter, sans-serif;
  --radius: 0.375rem;
}

@theme inline {
  --color-background: var(--background);
  --font-sans: var(--font-sans);
  --radius-sm: calc(var(--radius) - 4px);
  --tracking-tighter: calc(var(--tracking-normal) - 0.05em);
}

@layer base {
  body {
    @apply bg-background text-foreground;
    letter-spacing: var(--tracking-normal);
  }
}
`;

const v3 = `@tailwind base;
@layer base {
  :root {
    --background: 0 0% 100%;
    --foreground: 222.2 84% 4.9%;
    --primary: 221.2 83.2% 53.3%;
    --radius: 0.5rem;
  }
  .dark {
    --background: 222.2 84% 4.9%;
    --foreground: 210 40% 98%;
  }
}`;

test("tweakcn's CSS for Tailwind v4 and v3, its registry JSON and theme JSON all import", () => {
  const modern = importStyles(v4);
  expect(modern).not.toBeNull();
  expect(modern?.dark).toBe(true);
  expect(modern?.ignored).toEqual([]);
  expect(modern?.invalid).toEqual([]);
  expect(modern?.styles.light).toMatchObject({
    background: "oklch(1.0000 0 0)",
    primary: "oklch(0.6231 0.1880 259.8145)",
    "font-sans": "Inter, sans-serif",
    radius: "0.375rem",
    "shadow-offset-x": "0",
    "shadow-offset-y": "1px",
    "shadow-opacity": "0.1",
    "letter-spacing": "0em",
    spacing: "0.25rem",
    card: defaultStyles.light.card,
  });
  expect(modern?.styles.dark).toMatchObject({
    background: "oklch(0.2046 0 0)",
    primary: "oklch(0.6231 0.1880 259.8145)",
    card: defaultStyles.dark.card,
  });

  const classic = importStyles(v3);
  expect(classic?.styles.light).toMatchObject({
    background: "hsl(0 0% 100%)",
    foreground: "hsl(222.2 84% 4.9%)",
    primary: "hsl(221.2 83.2% 53.3%)",
    radius: "0.5rem",
  });
  expect(classic?.styles.dark).toMatchObject({ background: "hsl(222.2 84% 4.9%)", primary: "hsl(221.2 83.2% 53.3%)" });

  const registry = importStyles(
    JSON.stringify({
      name: "ocean",
      type: "registry:style",
      cssVars: {
        theme: { "font-sans": "Outfit, sans-serif", radius: "1rem", "tracking-normal": "0.01em" },
        light: { background: "#F8FAFC", primary: "#0ea5e9", "shadow-2xs": "0 1px 2px #000", spacing: "0.27rem" },
        dark: { background: "#0f172a", primary: "#38bdf8" },
      },
    }),
  );
  expect(registry?.name).toBe("ocean");
  expect(registry?.styles.light).toMatchObject({
    background: "#f8fafc",
    "font-sans": "Outfit, sans-serif",
    radius: "1rem",
    "letter-spacing": "0.01em",
    spacing: "0.27rem",
  });
  expect(registry?.styles.dark).toMatchObject({ background: "#0f172a", radius: "1rem" });

  const styles = importStyles(JSON.stringify({ light: { primary: "#111111" }, dark: { primary: "#eeeeee" } }));
  expect(styles?.styles.dark.primary).toBe("#eeeeee");
  const preset = importStyles(JSON.stringify({ label: "Mine", styles: { light: { primary: "#111111" } } }));
  expect(preset?.name).toBe("Mine");
  expect(preset?.dark).toBe(false);
  expect(preset?.styles.dark.primary).toBe("#111111");
  for (const nothing of ["", "hello", "{}", '{"light": 3}', ".x { --y: 1 }", "{not json"]) {
    expect(importStyles(nothing), nothing).toBeNull();
  }
});

test("unknown variables are listed and skipped, invalid values fall back to the default", () => {
  const found = importStyles(
    ":root { --primary: var(--x); --brand: red; --accent: #123456; --shadow-md: 0 0 1px red }",
  );
  expect(found?.invalid).toEqual(["--primary"]);
  expect(found?.ignored).toEqual(["--brand"]);
  expect(found?.dark).toBe(false);
  expect(found?.styles.light.primary).toBe(defaultStyles.light.primary);
  expect(found?.styles.light.accent).toBe("#123456");
  expect(found?.styles.dark.accent).toBe("#123456");
});

function sameEffect(back: ThemeStyles, styles: ThemeStyles): void {
  for (const key of styleKeys) {
    expect(back.light[key], `light ${key}`).toBe(styles.light[key]);
    const shared = (sharedKeys as readonly string[]).includes(key);
    expect(back.dark[key], `dark ${key}`).toBe(shared ? styles.light[key] : styles.dark[key]);
  }
}

test("a theme's exported CSS imports back to the same theme", () => {
  for (const theme of builtInThemes) {
    const back = importStyles(themeCss(theme.styles));
    expect(back?.ignored, theme.id).toEqual([]);
    expect(back?.invalid, theme.id).toEqual([]);
    if (back !== null) {
      sameEffect(back.styles, theme.styles);
    }
  }
});

test("shadows follow tweakcn's scale and replace the color's alpha with the theme's opacity", () => {
  const scale = shadowScale(defaultStyles.light);
  const color = (alpha: string): string => `hsl(from oklch(0 0 0) h s l / ${alpha})`;
  expect(scale["shadow-2xs"]).toBe(`0 1px 3px 0px ${color("0.05")}`);
  expect(scale["shadow-sm"]).toBe(`0 1px 3px 0px ${color("0.10")}, 0 1px 2px -1px ${color("0.10")}`);
  expect(scale.shadow).toBe(scale["shadow-sm"]);
  expect(scale["shadow-md"]).toBe(`0 1px 3px 0px ${color("0.10")}, 0 2px 4px -1px ${color("0.10")}`);
  expect(scale["shadow-xl"]).toBe(`0 1px 3px 0px ${color("0.10")}, 0 8px 10px -1px ${color("0.10")}`);
  expect(scale["shadow-2xl"]).toBe(`0 1px 3px 0px ${color("0.25")}`);
});

test("saved themes are read leniently, at most 24, and removing the current one returns to Dither", () => {
  const theme = { id: uuid(1), name: "  Mine  ", styles: { light: { primary: "#111111" }, dark: {} } };
  const many = Array.from({ length: 30 }, (_, index) => ({ ...theme, id: uuid(index + 1) }));
  const parsed = parseSavedThemes([...many, { ...theme, id: "nope" }, { ...theme, name: "" }, many[0]]);
  expect(parsed).toHaveLength(maxSavedThemes);
  expect(parsed?.[0]?.name).toBe("Mine");
  expect(parsed?.[0]?.styles.light.primary).toBe("#111111");
  expect(parsed?.[0]?.styles.dark.primary).toBe("#111111");
  expect(parseSavedThemes("nope")).toBeUndefined();

  const mine = { id: uuid(7), name: "Mine", styles: defaultStyles };
  const saved = applyPatch(defaultPreferences, saveThemePatch(defaultPreferences, mine));
  expect(saved.theme).toBe(mine.id);
  expect(themeFor(saved).source).toBe("saved");
  expect(parsePreferences(JSON.parse(JSON.stringify(saved)))).toEqual(saved);
  expect(applyPatch(saved, renameThemePatch(saved, mine.id, "Ours")).savedThemes[0]?.name).toBe("Ours");
  const removed = applyPatch(saved, removeThemePatch(saved, mine.id));
  expect(removed.theme).toBe("dither");
  expect(removed.savedThemes).toEqual([]);
  expect(applyPatch(defaultPreferences, { theme: uuid(9) }).theme).toBe("dither");
  expect(applyPatch(defaultPreferences, { theme: "tweakcn:claude" }).theme).toBe("tweakcn:claude");
  expect(applyPatch(defaultPreferences, { theme: "tweakcn:nothing" }).theme).toBe("dither");
});

test("the accent is the theme's unless chosen, and tweakcn opens the preset or a blank editor", () => {
  const claude = applyPatch(defaultPreferences, { theme: "tweakcn:claude" });
  expect(resolveAccent(defaultPreferences)).toBe("system");
  expect(resolveAccent(claude)).toBe("theme");
  expect(resolveAccent(applyPatch(claude, { accent: "system" }))).toBe("system");
  expect(resolveAccent(applyPatch(defaultPreferences, { accent: "theme" }))).toBe("theme");
  expect(tweakcnUrl(themeFor(claude))).toBe("https://tweakcn.com/editor/theme?theme=claude");
  expect(tweakcnUrl(themeFor(defaultPreferences))).toBe("https://tweakcn.com/editor/theme");
  const starry = tweakcnThemes.find((theme) => theme.id === "tweakcn:starry-night");
  expect(starry !== undefined && matchesTheme(starry, "night  star")).toBe(true);
  expect(starry !== undefined && matchesTheme(starry, "day")).toBe(false);
});

test("a theme's font names bring the bundled faces without repeating them", () => {
  expect(withBundledFaces("Inter, sans-serif")).toBe('Inter, "Inter Variable", sans-serif');
  expect(withBundledFaces('"Inter Variable", Inter')).toBe('"Inter Variable", Inter');
  expect(withBundledFaces("Poppins, sans-serif")).toBe("Poppins, sans-serif");
  expect(withBundledFaces("'Geist Mono', monospace")).toBe("'Geist Mono', \"Geist Mono Variable\", monospace");
  expect(withBundledFaces("Georgia, serif")).toBe("Georgia, serif");
});
