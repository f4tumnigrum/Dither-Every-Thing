// The engine host: a utility process that runs the Rust engine for every window.
//
// Main forks it with the directory holding the engine binary, then hands it a pair of ports per
// window. Every window's session shares one engine, and so its cache and assets. A crash here
// takes no window down; main starts the host again.
import { binaryName, loadEngine, type Engine } from "@dither/engine-native";
import type { MessagePortMain } from "electron";
import path from "node:path";
import { engineMessage, type HostMessage } from "../shared/engine";
import { Session, type Port } from "./session";

function port(main: MessagePortMain): Port {
  return {
    postMessage: (message) => {
      main.postMessage(message);
    },
    onMessage: (listener) => {
      main.on("message", (event) => {
        listener(event.data);
      });
    },
    onClose: (listener) => {
      main.on("close", listener);
    },
    close: () => {
      main.close();
    },
  };
}

function tell(message: HostMessage): void {
  process.parentPort.postMessage(message);
}

const directory = process.argv[2];
let engine: Engine | null = null;
try {
  if (directory === undefined) {
    throw new Error("no engine directory given");
  }
  engine = loadEngine(path.join(directory, binaryName()));
  const info = engine.engineInfo();
  tell({ type: "ready", version: info.version, protocol: info.protocol });
} catch (error) {
  tell({ type: "failed", reason: error instanceof Error ? error.message : String(error) });
}

/** A window may hold a few sessions at once, such as its studio and a tool; past this the oldest goes. */
const maxPerWindow = 4;
const sessions = new Map<number, Session[]>();

function drop(window: number, session: Session): void {
  const left = (sessions.get(window) ?? []).filter((other) => other !== session);
  if (left.length === 0) {
    sessions.delete(window);
  } else {
    sessions.set(window, left);
  }
}

process.parentPort.on("message", (event) => {
  const message = engineMessage(event.data);
  if (message === null) {
    return;
  }
  if (message.type === "disconnect") {
    for (const session of sessions.get(message.window) ?? []) {
      session.close();
    }
    sessions.delete(message.window);
    return;
  }
  const [control, frames] = event.ports;
  if (control === undefined || frames === undefined) {
    return;
  }
  if (engine === null) {
    control.close();
    frames.close();
    return;
  }
  const session = new Session(engine, { control: port(control), frames: port(frames) });
  const open = [...(sessions.get(message.window) ?? []), session];
  for (const old of open.splice(0, Math.max(0, open.length - maxPerWindow))) {
    old.close();
  }
  sessions.set(message.window, open);
  // A reloaded or closed page drops its end, which ends its session (see Session).
  control.on("close", () => {
    drop(message.window, session);
  });
  control.start();
  frames.start();
});
