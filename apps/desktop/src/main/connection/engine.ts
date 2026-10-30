import { app, utilityProcess, type MessagePortMain, type UtilityProcess } from "electron";
import path from "node:path";
import { hostMessage, type EngineMessage } from "../../shared/engine";
import { log } from "../log";

/** Crashes within this long count towards giving up. */
const crashWindow = 60_000;
/** After this many crashes within the window, the app runs without an engine until restarted. */
const maxCrashes = 3;

function hostScript(): string {
  return path.join(app.getAppPath(), "dist", "engine", "host.cjs");
}

/** The engine binary sits outside the app archive: in resources when packaged, else where it builds. */
function binaryDirectory(): string {
  return app.isPackaged
    ? path.join(process.resourcesPath, "engine")
    : path.join(app.getAppPath(), "..", "..", "packages", "engine-native");
}

/** Starts the engine host and starts it again when it crashes. */
export class EngineHost {
  #child: UtilityProcess | null = null;
  #failed = false;
  #stopping = false;
  #crashes: number[] = [];

  start(): void {
    if (this.#child !== null || this.#stopping) {
      return;
    }
    const child = utilityProcess.fork(hostScript(), [binaryDirectory()], {
      serviceName: "Dither Engine",
      stdio: "inherit",
    });
    this.#child = child;
    this.#failed = false;
    child.on("message", (data: unknown) => {
      const message = hostMessage(data);
      if (message?.type === "ready") {
        log(
          "info",
          `engine: ${message.version} (protocol ${String(message.protocol)}) ready in process ${String(child.pid)}`,
        );
      } else if (message?.type === "failed") {
        this.#failed = true;
        log("error", `engine: could not load: ${message.reason}`);
      }
    });
    child.once("exit", (code) => {
      if (this.#child === child) {
        this.#child = null;
      }
      if (this.#stopping) {
        return;
      }
      const now = Date.now();
      this.#crashes = [...this.#crashes.filter((at) => now - at < crashWindow), now];
      if (this.#crashes.length >= maxCrashes) {
        log("error", `engine: exited with ${String(code)}; ${String(maxCrashes)} crashes in a minute, giving up`);
        return;
      }
      const delay = 250 * 2 ** (this.#crashes.length - 1);
      log("warn", `engine: exited with ${String(code)}; starting again in ${String(delay)} ms`);
      setTimeout(() => {
        this.start();
      }, delay);
    });
  }

  /**
   * Hands a window's ports to the engine. False when no engine runs; the ports are then untouched
   * and still the caller's.
   */
  connect(window: number, control: MessagePortMain, frames: MessagePortMain): boolean {
    if (this.#child === null || this.#failed) {
      return false;
    }
    const message: EngineMessage = { type: "connect", window };
    this.#child.postMessage(message, [control, frames]);
    return true;
  }

  disconnect(window: number): void {
    const message: EngineMessage = { type: "disconnect", window };
    this.#child?.postMessage(message);
  }

  stop(): void {
    this.#stopping = true;
    this.#child?.kill();
    this.#child = null;
  }
}
