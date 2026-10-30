import { cssColor } from "./color";

export const colorKeys = [
  "background",
  "foreground",
  "card",
  "card-foreground",
  "popover",
  "popover-foreground",
  "primary",
  "primary-foreground",
  "secondary",
  "secondary-foreground",
  "muted",
  "muted-foreground",
  "accent",
  "accent-foreground",
  "destructive",
  "destructive-foreground",
  "border",
  "input",
  "ring",
  "chart-1",
  "chart-2",
  "chart-3",
  "chart-4",
  "chart-5",
  "sidebar",
  "sidebar-foreground",
  "sidebar-primary",
  "sidebar-primary-foreground",
  "sidebar-accent",
  "sidebar-accent-foreground",
  "sidebar-border",
  "sidebar-ring",
] as const;

export const fontKeys = ["font-sans", "font-serif", "font-mono"] as const;

export const shadowKeys = [
  "shadow-color",
  "shadow-opacity",
  "shadow-blur",
  "shadow-spread",
  "shadow-offset-x",
  "shadow-offset-y",
] as const;

export const styleKeys = [...colorKeys, ...fontKeys, "radius", ...shadowKeys, "letter-spacing", "spacing"] as const;

export const sharedKeys = [...fontKeys, "radius", "letter-spacing", "spacing"] as const;

export type ColorKey = (typeof colorKeys)[number];
export type StyleKey = (typeof styleKeys)[number];
export type StyleProps = Readonly<Record<StyleKey, string>>;

export interface ThemeStyles {
  readonly light: StyleProps;
  readonly dark: StyleProps;
}

export interface PartialStyles {
  readonly light?: Readonly<Partial<Record<StyleKey, string>>>;
  readonly dark?: Readonly<Partial<Record<StyleKey, string>>>;
}

const defaultSans =
  "ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, 'Noto Sans', sans-serif, 'Apple Color Emoji', 'Segoe UI Emoji', 'Segoe UI Symbol', 'Noto Color Emoji'";
const defaultSerif = 'ui-serif, Georgia, Cambria, "Times New Roman", Times, serif';
const defaultMono =
  'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", "Courier New", monospace';

const defaultLight: StyleProps = {
  background: "oklch(1 0 0)",
  foreground: "oklch(0.145 0 0)",
  card: "oklch(1 0 0)",
  "card-foreground": "oklch(0.145 0 0)",
  popover: "oklch(1 0 0)",
  "popover-foreground": "oklch(0.145 0 0)",
  primary: "oklch(0.205 0 0)",
  "primary-foreground": "oklch(0.985 0 0)",
  secondary: "oklch(0.97 0 0)",
  "secondary-foreground": "oklch(0.205 0 0)",
  muted: "oklch(0.97 0 0)",
  "muted-foreground": "oklch(0.556 0 0)",
  accent: "oklch(0.97 0 0)",
  "accent-foreground": "oklch(0.205 0 0)",
  destructive: "oklch(0.577 0.245 27.325)",
  "destructive-foreground": "oklch(1 0 0)",
  border: "oklch(0.922 0 0)",
  input: "oklch(0.922 0 0)",
  ring: "oklch(0.708 0 0)",
  "chart-1": "oklch(0.81 0.10 252)",
  "chart-2": "oklch(0.62 0.19 260)",
  "chart-3": "oklch(0.55 0.22 263)",
  "chart-4": "oklch(0.49 0.22 264)",
  "chart-5": "oklch(0.42 0.18 266)",
  sidebar: "oklch(0.985 0 0)",
  "sidebar-foreground": "oklch(0.145 0 0)",
  "sidebar-primary": "oklch(0.205 0 0)",
  "sidebar-primary-foreground": "oklch(0.985 0 0)",
  "sidebar-accent": "oklch(0.97 0 0)",
  "sidebar-accent-foreground": "oklch(0.205 0 0)",
  "sidebar-border": "oklch(0.922 0 0)",
  "sidebar-ring": "oklch(0.708 0 0)",
  "font-sans": defaultSans,
  "font-serif": defaultSerif,
  "font-mono": defaultMono,
  radius: "0.625rem",
  "shadow-color": "oklch(0 0 0)",
  "shadow-opacity": "0.1",
  "shadow-blur": "3px",
  "shadow-spread": "0px",
  "shadow-offset-x": "0",
  "shadow-offset-y": "1px",
  "letter-spacing": "0em",
  spacing: "0.25rem",
};

const defaultDark: StyleProps = {
  ...defaultLight,
  background: "oklch(0.145 0 0)",
  foreground: "oklch(0.985 0 0)",
  card: "oklch(0.205 0 0)",
  "card-foreground": "oklch(0.985 0 0)",
  popover: "oklch(0.269 0 0)",
  "popover-foreground": "oklch(0.985 0 0)",
  primary: "oklch(0.922 0 0)",
  "primary-foreground": "oklch(0.205 0 0)",
  secondary: "oklch(0.269 0 0)",
  "secondary-foreground": "oklch(0.985 0 0)",
  muted: "oklch(0.269 0 0)",
  "muted-foreground": "oklch(0.708 0 0)",
  accent: "oklch(0.371 0 0)",
  "accent-foreground": "oklch(0.985 0 0)",
  destructive: "oklch(0.704 0.191 22.216)",
  "destructive-foreground": "oklch(0.985 0 0)",
  border: "oklch(0.275 0 0)",
  input: "oklch(0.325 0 0)",
  ring: "oklch(0.556 0 0)",
  sidebar: "oklch(0.205 0 0)",
  "sidebar-foreground": "oklch(0.985 0 0)",
  "sidebar-primary": "oklch(0.488 0.243 264.376)",
  "sidebar-primary-foreground": "oklch(0.985 0 0)",
  "sidebar-accent": "oklch(0.269 0 0)",
  "sidebar-accent-foreground": "oklch(0.985 0 0)",
  "sidebar-border": "oklch(0.275 0 0)",
  "sidebar-ring": "oklch(0.439 0 0)",
};

export const defaultStyles: ThemeStyles = { light: defaultLight, dark: defaultDark };

export function completeStyles(partial: PartialStyles): ThemeStyles {
  return {
    light: { ...defaultLight, ...partial.light },
    dark: { ...defaultDark, ...partial.light, ...partial.dark },
  };
}

type Kind = "color" | "fonts" | "length" | "opacity" | "tracking";

function kindOf(key: StyleKey): Kind {
  if (key === "shadow-opacity") {
    return "opacity";
  }
  if (key === "letter-spacing") {
    return "tracking";
  }
  if (key === "shadow-color" || (colorKeys as readonly string[]).includes(key)) {
    return "color";
  }
  return (fontKeys as readonly string[]).includes(key) ? "fonts" : "length";
}

const decimal = String.raw`(?:\d+(?:\.\d*)?|\.\d+)`;
const lengthPattern = new RegExp(`^([+-]?${decimal})(px|rem|em)?$`, "i");
const opacityPattern = new RegExp(`^${decimal}$`);
const familyPattern = /^(?:"[^"\\;{}()]{1,80}"|'[^'\\;{}()]{1,80}'|-?[A-Za-z_][\w-]*(?: [\w-]+)*)$/;

function length(value: string): string | null {
  const match = lengthPattern.exec(value);
  if (match === null) {
    return null;
  }
  return match[2] === undefined && Number.parseFloat(match[1] ?? "") !== 0 ? null : value.toLowerCase();
}

export function fontFamilies(value: string): string[] {
  return value
    .split(",")
    .map((family) => family.trim())
    .filter((family) => family !== "");
}

function fonts(value: string): string | null {
  const families = fontFamilies(value);
  return value.length <= 400 &&
    families.length > 0 &&
    families.length <= 16 &&
    families.every((family) => familyPattern.test(family))
    ? families.join(", ")
    : null;
}

export function styleValue(key: StyleKey, value: string): string | null {
  const text = value
    .replace(/!important\s*$/i, "")
    .trim()
    .replace(/\s+/g, " ");
  if (text === "") {
    return null;
  }
  switch (kindOf(key)) {
    case "color":
      return cssColor(/^\d[\d.]*\s+[\d.]+%\s+[\d.]+%(?:\s*\/\s*[\d.]+%?)?$/.test(text) ? `hsl(${text})` : text);
    case "fonts":
      return fonts(text);
    case "opacity":
      return opacityPattern.test(text) && Number.parseFloat(text) <= 1 ? text : null;
    case "tracking":
      return text.toLowerCase() === "normal" ? "normal" : length(text);
    case "length":
      return length(text);
  }
}

function fieldsOf(value: unknown): Readonly<Record<string, unknown>> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Readonly<Record<string, unknown>>)
    : null;
}

function validProps(value: unknown): Partial<Record<StyleKey, string>> {
  const raw = fieldsOf(value) ?? {};
  const props: Partial<Record<StyleKey, string>> = {};
  for (const key of styleKeys) {
    const item = raw[key];
    const checked = typeof item === "string" ? styleValue(key, item) : null;
    if (checked !== null) {
      props[key] = checked;
    }
  }
  return props;
}

export function normalizeStyles(partial: { readonly light?: unknown; readonly dark?: unknown }): ThemeStyles {
  return completeStyles({ light: validProps(partial.light), dark: validProps(partial.dark) });
}

export function parseStyles(value: unknown): ThemeStyles | null {
  const raw = fieldsOf(value);
  return raw === null ? null : normalizeStyles({ light: raw["light"], dark: raw["dark"] });
}

export function sameStyles(first: ThemeStyles, second: ThemeStyles): boolean {
  return styleKeys.every((key) => first.light[key] === second.light[key] && first.dark[key] === second.dark[key]);
}

export const shadowNames = [
  "shadow-2xs",
  "shadow-xs",
  "shadow-sm",
  "shadow",
  "shadow-md",
  "shadow-lg",
  "shadow-xl",
  "shadow-2xl",
] as const;

export type ShadowName = (typeof shadowNames)[number];

export function shadowScale(props: StyleProps): Readonly<Record<ShadowName, string>> {
  const x = props["shadow-offset-x"];
  const opacity = Number.parseFloat(props["shadow-opacity"]);
  const color = (factor: number): string =>
    `hsl(from ${props["shadow-color"]} h s l / ${(opacity * factor).toFixed(2)})`;
  const first = (factor: number): string =>
    `${x} ${props["shadow-offset-y"]} ${props["shadow-blur"]} ${props["shadow-spread"]} ${color(factor)}`;
  const spread = `${String(Number.parseFloat(props["shadow-spread"]) - 1)}px`;
  const layered = (y: string, blur: string): string => `${first(1)}, ${x} ${y} ${blur} ${spread} ${color(1)}`;
  return {
    "shadow-2xs": first(0.5),
    "shadow-xs": first(0.5),
    "shadow-sm": layered("1px", "2px"),
    shadow: layered("1px", "2px"),
    "shadow-md": layered("2px", "4px"),
    "shadow-lg": layered("4px", "6px"),
    "shadow-xl": layered("8px", "10px"),
    "shadow-2xl": first(2.5),
  };
}

export function trackingLength(props: StyleProps): string {
  return props["letter-spacing"] === "normal" ? "0em" : props["letter-spacing"];
}

function block(selector: string, props: StyleProps, shared: StyleProps): string {
  const lines = styleKeys.map((key) => {
    const value = (sharedKeys as readonly string[]).includes(key) ? shared[key] : props[key];
    return `  --${key}: ${value};`;
  });
  return `${selector} {\n${lines.join("\n")}\n}`;
}

export function themeCss(styles: ThemeStyles): string {
  return `${block(":root", styles.light, styles.light)}\n\n${block(".dark", styles.dark, styles.light)}\n`;
}

const aliases: Readonly<Record<string, StyleKey>> = {
  "shadow-x": "shadow-offset-x",
  "shadow-y": "shadow-offset-y",
  "tracking-normal": "letter-spacing",
};

const derived = /^(?:shadow(?:-2xs|-xs|-sm|-md|-lg|-xl|-2xl)?|tracking-(?:tighter|tight|wide|wider|widest))$/;

export interface ImportedStyles {
  readonly styles: ThemeStyles;
  readonly name: string | null;
  readonly dark: boolean;
  readonly ignored: readonly string[];
  readonly invalid: readonly string[];
}

interface Collected {
  readonly props: Partial<Record<StyleKey, string>>;
  readonly ignored: string[];
  readonly invalid: string[];
}

function collect(entries: readonly (readonly [string, unknown])[]): Collected {
  const props: Partial<Record<StyleKey, string>> = {};
  const ignored: string[] = [];
  const invalid: string[] = [];
  for (const [rawName, rawValue] of entries) {
    const name = rawName.replace(/^--/, "").trim().toLowerCase();
    const key = aliases[name] ?? (styleKeys as readonly string[]).find((known) => known === name);
    if (key === undefined) {
      if (!derived.test(name)) {
        ignored.push(`--${name}`);
      }
      continue;
    }
    const checked = typeof rawValue === "string" ? styleValue(key as StyleKey, rawValue) : null;
    if (checked === null) {
      invalid.push(`--${name}`);
    } else {
      props[key as StyleKey] = checked;
    }
  }
  return { props, ignored, invalid };
}

function cssBlock(text: string, selector: RegExp): string | null {
  return selector.exec(text)?.[1] ?? null;
}

function declarations(body: string): [string, string][] {
  return [...body.matchAll(/(--[a-z0-9-]+)\s*:\s*([^;{}]+)/gi)].map((match) => [match[1] ?? "", match[2] ?? ""]);
}

function fromCss(text: string): { light: [string, unknown][]; dark: [string, unknown][] | null } | null {
  const plain = text.replace(/\/\*[\s\S]*?\*\//g, "");
  const root = cssBlock(plain, /(?:^|[\s,;{}]):root\s*\{([^{}]*)\}/);
  const dark = cssBlock(plain, /(?:^|[\s,;{}])(?::root|html)?\.dark\s*\{([^{}]*)\}/);
  if (root === null && dark === null) {
    return null;
  }
  return { light: root === null ? [] : declarations(root), dark: dark === null ? null : declarations(dark) };
}

function entriesOf(value: unknown): [string, unknown][] {
  return Object.entries(fieldsOf(value) ?? {});
}

function fromJson(
  value: unknown,
): { light: [string, unknown][]; dark: [string, unknown][] | null; name: unknown } | null {
  const raw = fieldsOf(value);
  if (raw === null) {
    return null;
  }
  const vars = fieldsOf(raw["cssVars"]);
  if (vars !== null) {
    const theme = entriesOf(vars["theme"]);
    const dark = fieldsOf(vars["dark"]);
    return {
      light: [...theme, ...entriesOf(vars["light"])],
      dark: dark === null ? null : [...theme, ...entriesOf(dark)],
      name: raw["name"],
    };
  }
  const styles = fieldsOf(raw["styles"]) ?? raw;
  if (fieldsOf(styles["light"]) === null && fieldsOf(styles["dark"]) === null) {
    return null;
  }
  return {
    light: entriesOf(styles["light"]),
    dark: fieldsOf(styles["dark"]) === null ? null : entriesOf(styles["dark"]),
    name: raw["label"] ?? raw["name"],
  };
}

function jsonValue(text: string): unknown {
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return undefined;
  }
}

export function importStyles(text: string): ImportedStyles | null {
  const trimmed = text.trim();
  if (trimmed === "" || trimmed.length > 200_000) {
    return null;
  }
  const json = trimmed.startsWith("{") ? fromJson(jsonValue(trimmed)) : null;
  const source = json ?? fromCss(trimmed);
  if (source === null) {
    return null;
  }
  const light = collect(source.light);
  const dark = source.dark === null ? null : collect(source.dark);
  if (Object.keys(light.props).length === 0 && Object.keys(dark?.props ?? {}).length === 0) {
    return null;
  }
  const rawName = json?.name;
  const name = typeof rawName === "string" && rawName.trim() !== "" ? rawName.trim().slice(0, 60) : null;
  return {
    styles: completeStyles({ light: light.props, ...(dark === null ? {} : { dark: dark.props }) }),
    name,
    dark: dark !== null && Object.keys(dark.props).length > 0,
    ignored: [...new Set([...light.ignored, ...(dark?.ignored ?? [])])],
    invalid: [...new Set([...light.invalid, ...(dark?.invalid ?? [])])],
  };
}
