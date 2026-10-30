import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium, type Browser, type Locator, type Page } from "playwright-core";
import { titleBarHeight } from "@dither/ui/shell";
import { afterAll, beforeAll, expect, test } from "vitest";

const appDir = path.resolve(import.meta.dirname, "../..");
const electron = createRequire(import.meta.url)("electron") as string;

interface Running {
  readonly child: ChildProcess;
  readonly browser: Browser;
  readonly page: Page;
}

let running: Running;
let page: Page;
let userData: string;

function devtools(proc: ChildProcess): Promise<string> {
  return new Promise((resolve, reject) => {
    let output = "";
    proc.stderr?.on("data", (chunk: Buffer) => {
      output += chunk.toString();
      const url = /DevTools listening on (ws:\/\/\S+)/.exec(output)?.[1];
      if (url !== undefined) {
        resolve(url);
      }
    });
    proc.once("exit", (code) => {
      reject(new Error(`electron exited with ${String(code)}: ${output}`));
    });
  });
}

async function appPage(connected: Browser): Promise<Page> {
  const context = connected.contexts()[0];
  if (context === undefined) {
    throw new Error("no browser context");
  }
  const isApp = (candidate: Page): boolean => candidate.url().startsWith("app://dither/");
  return context.pages().find(isApp) ?? (await context.waitForEvent("page", { predicate: isApp }));
}

async function launch(): Promise<Running> {
  const child = spawn(electron, [appDir, "--remote-debugging-port=0", `--user-data-dir=${userData}`], {
    stdio: ["ignore", "ignore", "pipe"],
  });
  const browser = await chromium.connectOverCDP(await devtools(child));
  const opened = await appPage(browser);
  await opened.locator("main").waitFor();
  return { child, browser, page: opened };
}

async function stop(target: Running): Promise<void> {
  const exited = new Promise((resolve) => target.child.once("exit", resolve));
  await target.browser.close();
  target.child.kill();
  await exited;
}

async function savedState(fragment: string): Promise<void> {
  const file = path.join(userData, "shell-state.json");
  await expect.poll(() => (existsSync(file) ? readFileSync(file, "utf8") : ""), { timeout: 5_000 }).toContain(fragment);
}

function choice(group: string, name: string): Locator {
  return page.getByRole("group", { name: group }).getByRole("radio", { name: new RegExp(`^${name}`) });
}

function mode(name: string): Locator {
  return choice("Color mode", name);
}

async function choose(group: string, name: string): Promise<void> {
  await page.getByRole("group", { name: group }).getByText(name, { exact: true }).click();
}

async function dropImage(name: string): Promise<void> {
  await page.evaluate(async (file) => {
    const canvas = new OffscreenCanvas(64, 40);
    const context = canvas.getContext("2d");
    if (context === null) {
      throw new Error("no canvas");
    }
    const gradient = context.createLinearGradient(0, 0, 64, 40);
    gradient.addColorStop(0, "#3b82f6");
    gradient.addColorStop(1, "#f97316");
    context.fillStyle = gradient;
    context.fillRect(0, 0, 64, 40);
    const blob = await canvas.convertToBlob({ type: "image/png" });
    const transfer = new DataTransfer();
    transfer.items.add(new File([blob], file, { type: "image/png" }));
    const section = document.querySelector('[data-testid="wallpaper-section"]');
    for (const type of ["dragenter", "dragover", "drop"]) {
      section?.dispatchEvent(new DragEvent(type, { dataTransfer: transfer, bubbles: true, cancelable: true }));
    }
  }, name);
}

function alphaOf(color: string): number {
  const slash = /\/\s*([\d.]+%?)\s*\)$/.exec(color)?.[1];
  if (slash !== undefined) {
    return slash.endsWith("%") ? Number(slash.slice(0, -1)) / 100 : Number(slash);
  }
  const rgba = /^rgba\([^,]+,[^,]+,[^,]+,\s*([\d.]+)\)$/.exec(color)?.[1];
  return rgba === undefined ? 1 : Number(rgba);
}

function backgroundAlpha(selector: string): Promise<number> {
  return page
    .evaluate((target) => {
      const element = document.querySelector(target);
      return element === null ? "" : getComputedStyle(element).backgroundColor;
    }, selector)
    .then(alphaOf);
}

function rootBackground(): Promise<string> {
  return page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor);
}

function rootData(name: string): Promise<string | undefined> {
  return page.evaluate((key) => document.documentElement.dataset[key], name);
}

function prefersDark(): Promise<boolean> {
  return page.evaluate(() => window.matchMedia("(prefers-color-scheme: dark)").matches);
}

beforeAll(async () => {
  userData = mkdtempSync(path.join(tmpdir(), "dither-desktop-e2e-"));
  writeFileSync(path.join(userData, "shell-state.json"), JSON.stringify({ language: "en" }));
  running = await launch();
  page = running.page;
});

afterAll(async () => {
  await stop(running);
  rmSync(userData, { recursive: true, force: true });
});

test("the page connects to the engine through the host", async () => {
  // The start has no status bar; a work's does.
  await page.getByRole("button", { name: "Start from this sea" }).click();
  await page.waitForURL(/\/work\/[\w-]+$/);
  const status = page.getByTestId("status");
  await expect.poll(() => status.textContent(), { timeout: 15_000 }).toMatch(/^Engine \S+ · \d+ threads?/);
  await page.getByRole("link", { name: "New work" }).click();
  await page.getByRole("button", { name: "Start from this sea" }).waitFor();
});

test("an image brought in becomes a work the engine renders, and nothing breaks the policy", async () => {
  await page.addInitScript(() => {
    const seen: string[] = [];
    Reflect.set(window, "policyViolations", seen);
    document.addEventListener("securitypolicyviolation", (event) => {
      seen.push(`${event.effectiveDirective} ${event.blockedURI}`);
    });
  });
  await page.reload();
  await page.getByRole("button", { name: "Start from this sea" }).click();
  await page.waitForURL(/\/work\/[\w-]+$/);
  await expect.poll(() => page.evaluate(() => document.title)).toBe("Sea");
  const sidebar = page.getByRole("navigation", { name: "Works" });
  await expect.poll(() => sidebar.getByRole("link", { name: /Sea/ }).count()).toBe(1);
  // A frame has come back when the status reports how long it took.
  await expect.poll(() => page.getByTestId("status").textContent(), { timeout: 15_000 }).toMatch(/\d ms|cached/);
  const painted = await page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>(".stage canvas");
    const g = canvas?.getContext("2d") ?? null;
    if (canvas === null || g === null) {
      return 0;
    }
    const { data } = g.getImageData(canvas.width / 2 - 20, canvas.height / 2 - 20, 40, 40);
    return new Set(Array.from({ length: data.length / 4 }, (_, k) => data[k * 4 + 1])).size;
  });
  expect(painted).toBeGreaterThan(1);
  await page.getByRole("button", { name: "Atkinson", exact: true }).click();
  await expect.poll(() => page.getByRole("button", { name: "Undo" }).isEnabled()).toBe(true);
  await page.keyboard.press("Meta+z");
  await expect.poll(() => page.getByRole("button", { name: "Redo" }).isEnabled()).toBe(true);
  // The sea moves: it plays, and exports as a GIF of its loop.
  const time = page.getByRole("group", { name: "Time" });
  await time.getByRole("button", { name: "Play" }).click();
  await expect.poll(() => time.locator("output").textContent(), { timeout: 15_000 }).not.toMatch(/^0:00\.0 /);
  await time.getByRole("button", { name: "Pause" }).click();
  await page.getByRole("button", { name: "Export" }).click();
  await page.getByRole("dialog").getByText("Save GIF").waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "New work" }).click();
  await page.getByRole("button", { name: "Start from this sea" }).waitFor();
  expect(await page.evaluate(() => Reflect.get(window, "policyViolations") as unknown)).toEqual([]);
});

test("loading the app and using the settings break no policy", async () => {
  await page.addInitScript(() => {
    const seen: string[] = [];
    Reflect.set(window, "policyViolations", seen);
    document.addEventListener("securitypolicyviolation", (event) => {
      seen.push(`${event.effectiveDirective} ${event.blockedURI}`);
    });
  });
  await page.reload();
  await page.getByRole("button", { name: "Start from this sea" }).waitFor();
  await page.getByRole("link", { name: "New work" }).hover({ force: true });
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("combobox", { name: "Display language" }).click();
  await page.getByRole("option", { name: "简体中文", exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "Appearance" }).click();
  await choose("Color mode", "Light");
  await choose("Color mode", "System");
  await page.getByRole("combobox", { name: "Theme", exact: true }).click();
  await page.getByRole("option", { name: "Modern Minimal" }).click();
  await expect.poll(() => page.evaluate(() => document.fonts.check('12px "Inter Variable"'))).toBe(true);
  await page.getByRole("button", { name: "More theme actions" }).click();
  await page.getByRole("menuitem", { name: "Import theme…" }).click();
  await page.getByRole("dialog").getByLabel("Theme code").fill(":root { --primary: #2563eb; }");
  await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("button", { name: "Next theme" }).click();
  await page.getByRole("button", { name: "Previous theme" }).click();
  await page.getByRole("combobox", { name: "Theme", exact: true }).click();
  await page.getByRole("option", { name: "Dither" }).click();
  await page.getByRole("combobox", { name: "Window material" }).click();
  await page.getByRole("option", { name: "Solid" }).waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "About" }).click();
  await page.getByRole("button", { name: "Back" }).click();
  await page.getByRole("button", { name: "Start from this sea" }).waitFor();
  expect(await page.evaluate(() => Reflect.get(window, "policyViolations") as unknown)).toEqual([]);
});

test("the preload exposes only the shell interfaces", async () => {
  const exposed = await page.evaluate(() => ({
    shell: Object.keys(Reflect.get(window, "ditherShell") as object).sort(),
    require: typeof Reflect.get(window, "require"),
    process: typeof Reflect.get(window, "process"),
  }));
  expect(exposed).toEqual({
    shell: [
      "addWallpapers",
      "appearance",
      "chooseWallpapers",
      "clearWallpapers",
      "copyText",
      "onAppearance",
      "onCommand",
      "onShellInfo",
      "openExternal",
      "removeWallpaper",
      "requestPort",
      "setAttentionCount",
      "setLanguage",
      "shellInfo",
      "updateAppearance",
    ],
    require: "undefined",
    process: "undefined",
  });
});

test("the page cannot open network connections", async () => {
  const directive = await page.evaluate(
    () =>
      new Promise<string>((resolve) => {
        document.addEventListener(
          "securitypolicyviolation",
          (event) => {
            resolve(event.effectiveDirective);
          },
          { once: true },
        );
        void fetch("http://127.0.0.1:9/").catch(() => undefined);
      }),
  );
  expect(directive).toBe("connect-src");
});

test("script text needs a trusted type", async () => {
  const outcome = await page.evaluate(() => {
    const script = document.createElement("script");
    try {
      script.textContent = "0";
      return "assigned";
    } catch (error) {
      return error instanceof TypeError ? "refused" : "other";
    }
  });
  expect(outcome).toBe("refused");
});

test("new windows are refused", async () => {
  expect(await page.evaluate(() => window.open("app://dither/index.html") === null)).toBe(true);
});

test("the system draws the window buttons and the title row makes room for them", async () => {
  const frame = await page.evaluate(() => {
    const overlay = Reflect.get(navigator, "windowControlsOverlay") as {
      readonly visible: boolean;
      getTitlebarAreaRect(): DOMRect;
    };
    const area = overlay.getTitlebarAreaRect();
    const start = document.querySelector(".titlebar-start");
    const end = [...document.querySelectorAll(".titlebar-end")].at(-1);
    const padding = (element: Element | null | undefined, side: "paddingLeft" | "paddingRight"): number =>
      element === null || element === undefined ? Number.NaN : Number.parseFloat(getComputedStyle(element)[side]);
    return {
      visible: overlay.visible,
      height: area.height,
      rows: [...document.querySelectorAll(".titlebar")].map((row) => row.getBoundingClientRect().height),
      left: area.x,
      right: window.innerWidth - area.x - area.width,
      start: padding(start, "paddingLeft"),
      end: padding(end, "paddingRight"),
      drawn: document.querySelectorAll('[aria-label*="inimi"], [aria-label*="aximi"], [aria-label="Close"]').length,
    };
  });
  expect(frame.visible).toBe(true);
  expect(frame.height).toBe(titleBarHeight);
  expect(new Set(frame.rows)).toEqual(new Set([titleBarHeight]));
  expect(frame.start).toBe(frame.left + 8);
  expect(frame.end).toBe(frame.right + 8);
  expect(frame.drawn).toBe(0);
});

test("controls inside the drag regions do not drag the window", async () => {
  const regions = await page.evaluate(() => {
    const region = (element: Element): string => getComputedStyle(element).getPropertyValue("app-region");
    const dragging = [...document.querySelectorAll("*")].filter((element) => region(element) === "drag");
    const controls = dragging.flatMap((element) => [
      ...element.querySelectorAll("button, a[href], input, textarea, select, [role=button], [tabindex]"),
    ]);
    return {
      regions: dragging.length,
      controls: controls.length,
      draggable: controls.filter((element) => region(element) !== "no-drag").length,
    };
  });
  expect(regions.regions).toBeGreaterThan(0);
  expect(regions.controls).toBeGreaterThan(0);
  expect(regions.draggable).toBe(0);
});

test("choosing a color mode switches the page without reloading it", async () => {
  await page.emulateMedia({ colorScheme: null });
  await page.evaluate(() => {
    Reflect.set(window, "sameDocument", true);
  });
  await page.getByRole("button", { name: "Settings" }).click();
  expect(page.url()).toBe("app://dither/settings/general");
  await page.getByRole("link", { name: "Appearance" }).click();
  await choose("Color mode", "Dark");
  await expect.poll(prefersDark).toBe(true);
  await savedState('"mode": "dark"');
  await choose("Color mode", "Light");
  await expect.poll(prefersDark).toBe(false);
  await choose("Color mode", "System");
  expect(await mode("System").isChecked()).toBe(true);
  expect(await page.evaluate(() => Reflect.get(window, "sameDocument") as unknown)).toBe(true);
  expect(page.url()).toBe("app://dither/settings/appearance");
});

async function pickTheme(name: string): Promise<void> {
  await page.getByRole("combobox", { name: "Theme", exact: true }).click();
  await page.getByRole("option", { name, exact: true }).click();
}

test("a theme repaints the page and can be reset and the reset undone", async () => {
  const sidebar = (): Promise<string> =>
    page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--theme-sidebar"));
  await pickTheme("Paper");
  await expect.poll(sidebar).toContain("#f2efe8");
  await savedState('"theme": "paper"');
  await page.getByRole("button", { name: "Reset" }).click();
  await expect.poll(sidebar).toContain("#f3f3f3");
  await page.getByRole("button", { name: "Undo reset" }).click();
  await expect.poll(sidebar).toContain("#f2efe8");
  await pickTheme("Dither");
  await savedState('"theme": "dither"');
});

test("the theme picker previews from the keyboard, searches and steps through the themes", async () => {
  const shown = (): Promise<string | undefined> => page.evaluate(() => document.documentElement.dataset["theme"]);
  await page.getByRole("combobox", { name: "Theme", exact: true }).click();
  await page.getByRole("listbox").waitFor();
  expect(await page.getByRole("option").count()).toBe(45);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect.poll(shown).not.toBe("dither");
  await page.keyboard.press("Escape");
  await expect.poll(shown).toBe("dither");
  await page.getByRole("combobox", { name: "Theme", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => document.activeElement?.getAttribute("aria-label")))
    .toBe("Search themes");
  await page.keyboard.type("claude");
  await expect.poll(() => page.getByRole("option").allTextContents()).toEqual(["Claude"]);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect.poll(shown).toBe("tweakcn:claude");
  await savedState('"theme": "tweakcn:claude"');
  expect(await page.evaluate(() => document.documentElement.hasAttribute("data-accent"))).toBe(false);
  await page.getByRole("button", { name: "Next theme" }).click();
  await expect.poll(shown).toBe("tweakcn:vercel");
  await pickTheme("Dither");
  expect(await page.evaluate(() => document.documentElement.dataset["accent"])).toBe("system");
});

test("a theme pasted from tweakcn is imported, kept across a restart, renamed and deleted", async () => {
  const shown = (): Promise<string | undefined> => page.evaluate(() => document.documentElement.dataset["theme"]);
  const more = async (item: string): Promise<void> => {
    await page.getByRole("button", { name: "More theme actions" }).click();
    await page.getByRole("menuitem", { name: item }).click();
  };
  await more("Import theme…");
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Theme code").fill(":root { --primary: #2563eb; --radius: 1rem; --brand: red; }");
  await expect.poll(() => dialog.getByRole("status").textContent()).toContain("ignored: --brand");
  await dialog.getByLabel("Name").fill("Probe");
  await dialog.getByRole("button", { name: "Import and use" }).click();
  await expect.poll(shown).toMatch(/^[0-9a-f-]{36}$/);
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--radius"))).toBe(
    "1rem",
  );
  await savedState('"name": "Probe"');

  await stop(running);
  running = await launch();
  page = running.page;
  await expect.poll(() => page.getByTestId("current-theme").textContent()).toBe("Probe");

  await more("Rename…");
  await page.getByRole("dialog").getByLabel("Name").fill("Probe again");
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await expect.poll(() => page.getByTestId("current-theme").textContent()).toBe("Probe again");
  await more("Delete…");
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete" }).click();
  await expect.poll(shown).toBe("dither");
  await savedState('"savedThemes": []');
});

test("every native material can be chosen and an inactive window turns opaque unless asked", async () => {
  if (process.platform !== "darwin") {
    return;
  }
  expect(await rootData("material")).toBe("sidebar");
  await page.evaluate(() => {
    document.documentElement.dataset["active"] = "true";
  });
  expect(await rootBackground()).toBe("rgba(0, 0, 0, 0)");
  await page.evaluate(() => {
    document.documentElement.dataset["active"] = "false";
  });
  expect(await rootBackground()).not.toBe("rgba(0, 0, 0, 0)");
  await page.getByRole("switch", { name: "Translucent when inactive" }).click();
  await expect.poll(rootBackground).toBe("rgba(0, 0, 0, 0)");
  await savedState('"stayTranslucent": true');

  const select = page.getByRole("combobox", { name: "Window material" });
  await select.click();
  await page.getByRole("option", { name: "Under window" }).waitFor();
  expect(await page.getByRole("option").count()).toBe(16);
  expect(await page.getByRole("group").filter({ hasText: "Floating surfaces" }).count()).toBe(1);
  await page.getByRole("option", { name: "Under window" }).click();
  await expect.poll(() => rootData("material")).toBe("under-window");
  await savedState('"material": "under-window"');
  await select.click();
  await page.getByRole("option", { name: "Solid" }).click();
  await expect.poll(() => rootData("material")).toBeUndefined();
  expect(await rootBackground()).not.toBe("rgba(0, 0, 0, 0)");
  await select.click();
  await page.getByRole("option", { name: "Automatic" }).click();
  await expect.poll(() => rootData("material")).toBe("sidebar");

  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-reduced-transparency", value: "reduce" }],
  });
  expect(await rootBackground()).not.toBe("rgba(0, 0, 0, 0)");
  expect(await backgroundAlpha("nav#sidebar")).toBe(1);
  await cdp.send("Emulation.setEmulatedMedia", { features: [] });
  await cdp.detach();
  await page.getByRole("switch", { name: "Translucent when inactive" }).click();
  await savedState('"stayTranslucent": false');
});

test("custom transparency sets each surface on its own", async () => {
  expect(await backgroundAlpha(".content-card")).toBe(1);
  expect(await backgroundAlpha("nav#sidebar")).toBe(0);
  await choose("Surface opacity", "Custom");
  const content = page.getByRole("slider", { name: "Content opacity" });
  await content.focus();
  await page.keyboard.press("Home");
  await expect.poll(() => backgroundAlpha(".content-card")).toBe(0);
  expect(await backgroundAlpha("nav#sidebar")).toBe(0);
  await savedState('"content": 0');
  const sidebar = page.getByRole("slider", { name: "Sidebar opacity" });
  await sidebar.focus();
  await page.keyboard.press("End");
  await expect.poll(() => backgroundAlpha("nav#sidebar")).toBe(1);
  expect(await backgroundAlpha(".content-card")).toBe(0);
  const menus = page.getByRole("slider", { name: "Menu opacity" });
  await menus.focus();
  await page.keyboard.press("Home");
  await page.getByRole("slider", { name: "Glass blur" }).focus();
  await page.keyboard.press("End");
  await savedState('"blur": 40');
  if (process.platform === "darwin") {
    await page.getByRole("combobox", { name: "Window material" }).click();
    const popup = page.locator('[data-slot="select-content"]');
    await popup.waitFor();
    expect(await popup.evaluate((element) => getComputedStyle(element).backdropFilter)).toContain("blur(40px)");
    expect(alphaOf(await popup.evaluate((element) => getComputedStyle(element).backgroundColor))).toBeCloseTo(0.2, 2);
    await page.keyboard.press("Escape");
    await popup.waitFor({ state: "hidden" });
  }
  await choose("Surface opacity", "Automatic");
  await expect.poll(() => backgroundAlpha(".content-card")).toBe(1);
  expect(await backgroundAlpha("nav#sidebar")).toBe(0);
});

test("a dropped wallpaper is stored, shown behind the window, kept across a restart and removed", async () => {
  await page.getByRole("link", { name: "Appearance" }).click();
  await dropImage("Dunes.png");
  const thumbnail = page.getByRole("button", { name: "Use Dunes" });
  await thumbnail.waitFor();
  await expect.poll(() => page.getByRole("status").filter({ hasText: "Added 1 wallpaper." }).count()).toBe(1);
  const id = await page.evaluate(() => {
    const layer = document.querySelector(".backdrop > div");
    const url = layer === null ? "" : getComputedStyle(layer).backgroundImage;
    return /app:\/\/dither\/wallpapers\/([0-9a-f-]{36})\.png/.exec(url)?.[1] ?? "";
  });
  expect(id).toMatch(/^[0-9a-f-]{36}$/);
  const files = ["png", "thumb.png"].map((suffix) => path.join(userData, "wallpapers", `${id}.${suffix}`));
  expect(files.map((file) => existsSync(file))).toEqual([true, true]);
  expect(await page.evaluate(() => document.documentElement.hasAttribute("data-wallpaper"))).toBe(true);
  await expect
    .poll(() => thumbnail.locator("img").evaluate((image: HTMLImageElement) => image.complete && image.naturalWidth))
    .toBe(64);
  await dropImage("Dunes again.png");
  await expect.poll(() => page.getByRole("status").filter({ hasText: "Skipped 1 file" }).count()).toBe(1);
  await savedState(`"light": "${id}"`);

  await stop(running);
  running = await launch();
  page = running.page;
  await page.getByRole("button", { name: "Use Dunes" }).waitFor();
  expect(await page.evaluate(() => document.querySelectorAll(".backdrop").length)).toBe(1);

  await page.getByRole("button", { name: "Use Dunes" }).hover();
  await page.getByRole("button", { name: "Remove" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
  await page.getByText("No wallpapers yet").waitFor();
  await expect.poll(() => files.map((file) => existsSync(file))).toEqual([false, false]);
  expect(await page.evaluate(() => document.documentElement.hasAttribute("data-wallpaper"))).toBe(false);
});

test("the window comes back with its view after a restart", async () => {
  await page.getByRole("link", { name: "About" }).click();
  await savedState('"view": "/settings/about"');
  await stop(running);
  running = await launch();
  page = running.page;
  expect(page.url()).toBe("app://dither/settings/about");
  await expect.poll(() => page.getByRole("heading", { name: "About" }).count()).toBe(1);
});

test("a language switches the window at once and is kept across a restart", async () => {
  const lang = (): Promise<string> => page.evaluate(() => document.documentElement.lang);
  const heading = (): Promise<string | null> => page.locator("main h1").textContent();
  await page.evaluate(() => {
    Reflect.set(window, "sameDocument", true);
  });
  await page.getByRole("link", { name: "General" }).click();
  await page.getByRole("combobox", { name: "Display language" }).click();
  await page.getByRole("option", { name: "简体中文", exact: true }).click();
  await expect.poll(lang).toBe("zh-Hans");
  await expect.poll(heading).toBe("通用");
  expect(await page.getByRole("link", { name: "外观" }).count()).toBe(1);
  expect(await page.evaluate(() => document.title)).toBe("设置");
  expect(await page.evaluate(() => Reflect.get(window, "sameDocument") as unknown)).toBe(true);
  await savedState('"language": "zh-Hans"');
  await stop(running);
  running = await launch();
  page = running.page;
  await expect.poll(lang).toBe("zh-Hans");
  await expect.poll(heading).toBe("通用");
  await page.getByRole("combobox", { name: "显示语言" }).click();
  await page.getByRole("option", { name: "English", exact: true }).click();
  await expect.poll(lang).toBe("en");
  await expect.poll(heading).toBe("General");
  await savedState('"language": "en"');
});
