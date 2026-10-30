import { expect, test } from "vitest";
import { languageState, parseLanguageChoice, systemLanguage, texts, type Text } from "../src/shell";

const calls: Readonly<Record<string, readonly (readonly unknown[])[]>> = {
  "general.language.system": [["English"]],
  "look.theme.removeHint": [
    ["Dunes", true],
    ["Dunes", false],
  ],
  "look.theme.importing.ignored": [["--brand"]],
  "look.theme.importing.unusable": [["--muted"]],
  "look.theme.importing.full": [[24]],
  "look.typography.themeFonts": [["Inter", "JetBrains Mono"]],
  "look.wallpaper.use": [["Dunes"]],
  "look.wallpaper.imported": [
    [0, 0],
    [1, 0],
    [2, 3],
    [0, 1],
  ],
  "look.wallpaper.full": [[12]],
  "look.wallpaper.removeHint": [["Dunes"]],
  "look.wallpaper.clearHint": [[3]],
  "look.transparency.nothing": [[true], [false]],
  "look.typography.scaleHint": [["mac"], ["windows"]],
  menu: [["mac"], ["windows"], ["linux"]],
  "menu.about": [["Dither"]],
  "menu.hide": [["Dither"]],
  "menu.quit": [["Dither"]],
  "menu.lookUp": [["Dither"]],
};

interface Leaf {
  readonly path: string;
  readonly value: string;
}

function leaves(value: unknown, path: string): Leaf[] {
  if (typeof value === "string") {
    return [{ path, value }];
  }
  if (typeof value === "function") {
    const samples = calls[path];
    if (samples === undefined) {
      throw new Error(`no sample arguments for ${path}`);
    }
    return samples.flatMap((args) => leaves((value as (...given: readonly unknown[]) => unknown)(...args), path));
  }
  if (typeof value === "object" && value !== null) {
    return Object.entries(value).flatMap(([key, item]) =>
      leaves(item, path === "" ? key : Array.isArray(value) ? path : `${path}.${key}`),
    );
  }
  throw new Error(`${path} is neither text nor a group`);
}

function outline(value: unknown): unknown {
  if (typeof value === "string") {
    return "text";
  }
  if (typeof value === "function") {
    return `arguments: ${String(value.length)}`;
  }
  return Object.fromEntries(Object.entries(value as object).map(([key, item]) => [key, outline(item)]));
}

function menuOutline(text: Text): unknown {
  return ["mac", "windows", "linux"].map((os) => outline(text.menu(os as "mac")));
}

const cjk = "\\u3400-\\u4dbf\\u4e00-\\u9fff";

test("the system language is the first offered language in the system's order, matched by language and script", () => {
  expect(systemLanguage(["zh-Hans-CN", "en-CN"])).toBe("zh-Hans");
  for (const simplified of ["zh", "zh-CN", "zh-SG", "zh_CN.UTF-8"]) {
    expect(systemLanguage([simplified])).toBe("zh-Hans");
  }
  for (const traditional of ["zh-TW", "zh-HK", "zh-MO", "zh-Hant-CN"]) {
    expect(systemLanguage([traditional])).toBe("en");
  }
  expect(systemLanguage(["ja-JP", "fr-FR", "zh-CN", "en-US"])).toBe("zh-Hans");
  expect(systemLanguage(["en-GB", "zh-CN"])).toBe("en");
  expect(systemLanguage(["not a language", "C.UTF-8", "zh-Hans"])).toBe("zh-Hans");
  expect(systemLanguage([])).toBe("en");
});

test("a chosen language overrides the system and an unknown choice follows the system", () => {
  expect(languageState("en", ["zh-CN"])).toEqual({ choice: "en", system: "zh-Hans", language: "en" });
  expect(languageState("system", ["zh-CN"])).toEqual({ choice: "system", system: "zh-Hans", language: "zh-Hans" });
  expect(parseLanguageChoice("zh-Hans")).toBe("zh-Hans");
  for (const unknown of ["fr", "zh-CN", "", null, 3]) {
    expect(parseLanguageChoice(unknown)).toBe("system");
  }
});

test("every language has the same texts with the same arguments as English", () => {
  const english = texts.en;
  for (const text of Object.values(texts)) {
    expect(outline(text)).toEqual(outline(english));
    expect(menuOutline(text)).toEqual(menuOutline(english));
    for (const leaf of leaves(text, "")) {
      expect(leaf.value.trim(), leaf.path).not.toBe("");
    }
  }
});

test("Chinese texts use full-width punctuation, a space beside Latin text and none of the words the glossary rules out", () => {
  const strings = leaves(texts["zh-Hans"], "").filter((leaf) => leaf.path !== "look.typography.code");
  const crowded = new RegExp(`[${cjk}][A-Za-z0-9]|[A-Za-z0-9][${cjk}]`);
  const narrow = new RegExp(`[${cjk}][,.:;!?()]|[,.:;!?()][${cjk}]`);
  for (const { path, value } of strings) {
    expect(value, path).not.toMatch(crowded);
    expect(value, path).not.toMatch(narrow);
    expect(value, path).not.toContain("...");
    expect(value, path).not.toMatch(/任务|线程|权限模式|检查点/);
  }
});
