import { expect, test } from "vitest";
import { clampWidth, parseLayout, splitterKey } from "../src/frame/layout";
import { parseRoute, pathOf } from "../src/frame/route";
import { commandFor, commands, shortcut } from "../src/shell";

const press = { metaKey: false, ctrlKey: false, altKey: false, shiftKey: false };
const all = (): boolean => true;

test("keys map to commands per platform", () => {
  expect(commandFor({ ...press, key: ",", metaKey: true }, "mac", all)).toBe("settings.open");
  expect(commandFor({ ...press, key: ",", ctrlKey: true }, "windows", all)).toBe("settings.open");
  expect(commandFor({ ...press, key: "s", ctrlKey: true, metaKey: true }, "mac", all)).toBe("sidebar.toggle");
  expect(commandFor({ ...press, key: "b", ctrlKey: true }, "linux", all)).toBe("sidebar.toggle");
  expect(commandFor({ ...press, key: "F6", shiftKey: true }, "linux", all)).toBe("focus.previous");
  expect(commandFor({ ...press, key: "b", metaKey: true }, "mac", all)).toBeNull();
  expect(commandFor({ ...press, key: "F6" }, "mac", (command) => command.menu !== null)).toBeNull();
});

test("command ids are unique and every key is written the way Electron reads it", () => {
  expect(new Set(commands.map((command) => command.id)).size).toBe(commands.length);
  for (const accelerator of commands.flatMap((command) => [...command.mac, ...command.other])) {
    expect(accelerator).toMatch(/^((Command|Ctrl|Alt|Shift)\+)*([A-Z0-9,]|F[0-9]{1,2})$/);
  }
});

test("shortcuts are shown with the platform's symbols", () => {
  expect(shortcut("Ctrl+Command+S", "mac")).toBe("⌃⌘S");
  expect(shortcut("Shift+F6", "mac")).toBe("⇧F6");
  expect(shortcut("Ctrl+B", "windows")).toBe("Ctrl+B");
});

test("views come from the path", () => {
  expect(parseRoute("/")).toEqual({ kind: "home" });
  expect(parseRoute("/index.html")).toEqual({ kind: "home" });
  expect(parseRoute("/settings")).toEqual({ kind: "settings", page: "general" });
  expect(parseRoute("/settings/appearance")).toEqual({ kind: "settings", page: "appearance" });
  expect(parseRoute("/settings/about")).toEqual({ kind: "settings", page: "about" });
  expect(pathOf(parseRoute("/settings/nothing"))).toBe("/settings/general");
});

test("the sidebar keeps its width between the limits", () => {
  expect(clampWidth(100)).toBe(220);
  expect(clampWidth(1000)).toBe(420);
  expect(parseLayout(null)).toEqual({ width: 280, open: true });
  expect(parseLayout('{"width":300.4,"open":false}')).toEqual({ width: 300, open: false });
  expect(parseLayout('{"width":"wide"}')).toEqual({ width: 280, open: true });
  expect(parseLayout("not json")).toEqual({ width: 280, open: true });
});

test("the splitter follows the window splitter keys", () => {
  expect(splitterKey("ArrowLeft", 280, false)).toBe(264);
  expect(splitterKey("ArrowRight", 280, true)).toBe(344);
  expect(splitterKey("ArrowRight", 410, false)).toBe(420);
  expect(splitterKey("Home", 300, false)).toBe(220);
  expect(splitterKey("End", 300, false)).toBe(420);
  expect(splitterKey("Enter", 300, false)).toBe("collapse");
  expect(splitterKey("a", 300, false)).toBeNull();
});
