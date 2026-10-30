import { defaultPreferences, macMaterials, texts, type Os } from "@dither/ui/shell";
import type { ContextMenuParams, MenuItemConstructorOptions } from "electron";
import { expect, test } from "vitest";
import { wallpaperSources } from "../src/main/bridge/checks";
import { accentColor, materialFor, materialsFor } from "../src/main/look";
import { emptyState, parseState, viewOf, withLanguage, withoutWindow, withView, withWindow } from "../src/main/state";
import { applicationTemplate, textTemplate, type MenuSetup } from "../src/main/template";

const plain = { reducedTransparency: false, highContrast: false, forcedColors: false };

test("the window material follows the platform, the choice and the system settings", () => {
  const mac = { ...plain, platform: "darwin", release: "25.2.0" };
  const windows11 = { ...plain, platform: "win32", release: "10.0.22631" };
  const windows10 = { ...plain, platform: "win32", release: "10.0.19045" };
  const linux = { ...plain, platform: "linux", release: "6.8.0" };
  expect(materialFor(mac, "auto")).toBe("sidebar");
  expect(materialFor(mac, "solid")).toBe("none");
  expect(materialFor(mac, "under-window")).toBe("under-window");
  expect(materialFor(mac, "hud")).toBe("hud");
  expect(materialFor(mac, "acrylic")).toBe("sidebar");
  expect(materialFor(windows11, "hud")).toBe("mica");
  expect(materialFor(windows11, "auto")).toBe("mica");
  expect(materialFor(windows11, "acrylic")).toBe("acrylic");
  expect(materialFor(windows11, "tabbed")).toBe("tabbed");
  expect(materialFor(windows10, "auto")).toBe("none");
  expect(materialFor(linux, "mica")).toBe("none");
  expect(materialFor({ ...mac, reducedTransparency: true }, "auto")).toBe("none");
  expect(materialFor({ ...windows11, highContrast: true }, "acrylic")).toBe("none");
  expect(materialFor({ ...windows11, forcedColors: true }, "auto")).toBe("none");
  expect(materialsFor("darwin", mac.release)).toEqual(["auto", ...macMaterials, "solid"]);
  expect(materialsFor("darwin", mac.release)).toHaveLength(16);
  expect(materialsFor("win32", windows11.release)).toEqual(["auto", "mica", "tabbed", "acrylic", "solid"]);
  expect(materialsFor("win32", windows10.release)).toEqual(["solid"]);
  expect(materialsFor("linux", linux.release)).toEqual(["solid"]);
});

test("the accent color is read as hex RGBA", () => {
  expect(accentColor("0A84FFFF")).toBe("#0a84ff");
  expect(accentColor("")).toBeNull();
  expect(accentColor(false)).toBeNull();
});

test("views are the part of the address after app://dither", () => {
  expect(viewOf("app://dither/")).toBe("/");
  expect(viewOf("app://dither/settings/about")).toBe("/settings/about");
  expect(viewOf("https://example.com/")).toBeNull();
  expect(viewOf("app://other/")).toBeNull();
});

test("the shell state file is read leniently", () => {
  expect(parseState("not json")).toEqual(emptyState);
  expect(parseState("[]")).toEqual(emptyState);
  const state = parseState(
    JSON.stringify({
      appearance: { mode: "dark", theme: "slate", density: "roomy" },
      language: "zh-Hans",
      windows: [
        { name: "window-1", view: "/settings/appearance" },
        { name: "window-1", view: "/" },
        { name: "../x", view: "/" },
        { name: "window-2", view: "https://example.com/" },
        { name: "window-3", view: "/" },
      ],
    }),
  );
  expect(state).toEqual({
    appearance: { ...defaultPreferences, mode: "dark", theme: "slate" },
    language: "zh-Hans",
    windows: [
      { name: "window-1", view: "/settings/appearance" },
      { name: "window-3", view: "/" },
    ],
  });
});

test("windows are added, moved and removed by name", () => {
  const one = withWindow(emptyState, { name: "window-1", view: "/" });
  const two = withWindow(one, { name: "window-2", view: "/" });
  expect(withView(two, "window-1", "/settings/about").windows).toEqual([
    { name: "window-1", view: "/settings/about" },
    { name: "window-2", view: "/" },
  ]);
  expect(withoutWindow(two, "window-1").windows).toEqual([{ name: "window-2", view: "/" }]);
});

test("dropped wallpapers arrive as named bytes", () => {
  const bytes = new Uint8Array([1, 2, 3]);
  expect(
    wallpaperSources([
      { name: "a.png", bytes: bytes.buffer },
      { name: "b.jpg", bytes },
      { name: 3, bytes },
      { name: "c.png", bytes: "AQID" },
      null,
    ]),
  ).toEqual([
    { name: "a.png", bytes },
    { name: "b.jpg", bytes },
  ]);
  expect(wallpaperSources("x")).toEqual([]);
  expect(wallpaperSources(Array.from({ length: 30 }, () => ({ name: "a", bytes })))).toHaveLength(24);
});

test("the language choice is kept in the state and an unknown one follows the system", () => {
  expect(parseState(JSON.stringify({ language: "fr" })).language).toBe("system");
  expect(withLanguage(emptyState, "en").language).toBe("en");
});

const quiet = { command: () => undefined, zoom: () => undefined };

function setup(os: Os, language: keyof typeof texts): MenuSetup {
  return { os, name: "Dither", text: texts[language], develop: false };
}

function labels(items: readonly MenuItemConstructorOptions[]): (string | undefined)[] {
  return items.filter((item) => item.type !== "separator" && item.visible !== false).map((item) => item.label);
}

function submenu(items: readonly MenuItemConstructorOptions[], label: string): MenuItemConstructorOptions[] {
  const found = items.find((item) => item.label === label)?.submenu;
  return Array.isArray(found) ? found : [];
}

function every(items: readonly MenuItemConstructorOptions[]): MenuItemConstructorOptions[] {
  return items.flatMap((item) => [item, ...(Array.isArray(item.submenu) ? every(item.submenu) : [])]);
}

test("the menus follow the language and use each platform's words", () => {
  const mac = applicationTemplate(setup("mac", "zh-Hans"), quiet);
  expect(labels(mac)).toEqual(["Dither", "文件", "编辑", "显示", "窗口"]);
  expect(labels(submenu(mac, "Dither"))).toEqual([
    "关于 Dither",
    "设置…",
    "服务",
    "隐藏 Dither",
    "隐藏其他",
    "全部显示",
    "退出 Dither",
  ]);
  expect(labels(submenu(mac, "编辑"))).toEqual([
    "撤销",
    "重做",
    "剪切",
    "拷贝",
    "粘贴",
    "粘贴并匹配样式",
    "删除",
    "全选",
    "语音",
  ]);
  expect(labels(submenu(mac, "显示"))).toEqual(["显示或隐藏侧栏", "实际大小", "放大", "缩小", "进入全屏幕"]);
  const windows = applicationTemplate(setup("windows", "zh-Hans"), quiet);
  expect(labels(windows)).toEqual(["文件", "编辑", "查看", "窗口"]);
  expect(labels(submenu(windows, "文件"))).toEqual(["新建作品", "设置…", "退出"]);
  expect(labels(submenu(windows, "编辑"))).toContain("复制");
  expect(labels(applicationTemplate(setup("mac", "en"), quiet))).toEqual(["Dither", "File", "Edit", "View", "Window"]);
  for (const os of ["mac", "windows", "linux"] as const) {
    for (const language of ["en", "zh-Hans"] as const) {
      for (const item of every(applicationTemplate({ ...setup(os, language), develop: true }, quiet))) {
        expect(item.type === "separator" || (item.label ?? "") !== "").toBe(true);
      }
    }
  }
});

test("the text menu follows the language", () => {
  const params = {
    selectionText: "hello world",
    isEditable: true,
    misspelledWord: "helo",
    dictionarySuggestions: ["hello"],
    editFlags: { canCut: true, canCopy: true, canPaste: true, canSelectAll: true },
  } as unknown as ContextMenuParams;
  const actions = { replace: () => undefined, learn: () => undefined, lookUp: () => undefined };
  expect(labels(textTemplate(params, setup("mac", "zh-Hans"), actions))).toEqual([
    "hello",
    "添加到词典",
    "剪切",
    "拷贝",
    "粘贴",
    "全选",
    "查询“hello world”",
  ]);
  expect(labels(textTemplate(params, setup("windows", "zh-Hans"), actions))).toEqual([
    "hello",
    "添加到词典",
    "剪切",
    "复制",
    "粘贴",
    "全选",
  ]);
});
