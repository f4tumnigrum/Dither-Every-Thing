import { spawn, type ChildProcess } from "node:child_process";
import { createRequire } from "node:module";
import path from "node:path";
import { build, createServer, type Rolldown } from "vite";

const root = path.resolve(import.meta.dirname, "..");
const configFile = path.join(root, "vite.config.ts");
const electron = createRequire(import.meta.url)("electron") as string;
const bundles = ["main-dev", "preload", "engine"] as const;

process.chdir(root);

function say(line: string): void {
  process.stdout.write(`[dev] ${line}\n`);
}

const server = await createServer({ configFile, mode: "development" });
await server.listen();
say(`renderer at ${server.resolvedUrls?.local[0] ?? "the dev server"}, served to the window as app://dither`);

let child: ChildProcess | null = null;
let restarting = false;
let closing = false;
let timer: NodeJS.Timeout | undefined;
const waiting = new Set<string>(bundles);
const watchers: Rolldown.RolldownWatcher[] = [];

function launch(): void {
  const started = spawn(electron, [".", ...process.argv.slice(2)], { cwd: root, stdio: "inherit" });
  child = started;
  started.once("exit", (code) => {
    child = null;
    if (closing) {
      return;
    }
    if (restarting) {
      restarting = false;
      say("restarted Electron");
      launch();
    } else {
      void close(code ?? 0);
    }
  });
}

function restart(): void {
  if (closing) {
    return;
  }
  if (child === null) {
    launch();
  } else if (!restarting) {
    restarting = true;
    child.kill();
  }
}

function built(bundle: string): void {
  waiting.delete(bundle);
  if (waiting.size > 0) {
    return;
  }
  clearTimeout(timer);
  timer = setTimeout(restart, 150);
}

async function close(code: number): Promise<void> {
  if (closing) {
    return;
  }
  closing = true;
  clearTimeout(timer);
  child?.kill();
  await Promise.all(watchers.map((watcher) => watcher.close()));
  await server.close();
  process.exit(code);
}

for (const bundle of bundles) {
  const result = await build({ configFile, mode: bundle, logLevel: "warn", build: { watch: {} } });
  if (!("on" in result)) {
    throw new Error(`${bundle} did not start watching`);
  }
  watchers.push(result);
  result.on("event", (event) => {
    if (event.code === "BUNDLE_END") {
      built(bundle);
    } else if (event.code === "ERROR") {
      say(`${bundle} failed to build; Electron keeps running the last build`);
    }
  });
}

process.on("SIGINT", () => {
  void close(0);
});
process.on("SIGTERM", () => {
  void close(0);
});
