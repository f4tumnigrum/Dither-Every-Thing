import { MessageChannelMain, type MessagePortMain, type WebContents } from "electron";
import { channel } from "../../shared/channels";
import { log } from "../log";
import { checkMessage } from "./check";
import type { EngineHost } from "./engine";

const relays = new Map<number, MessagePortMain>();
let engine: EngineHost | null = null;
/** Windows whose sessions end with them. */
const watched = new WeakSet<WebContents>();

/** Routes windows that ask for a port from now on to `host`. */
export function routeToEngine(host: EngineHost): void {
  engine = host;
}

/**
 * Gives a window a fresh pair of ports. With an engine running, the far ends go straight to the
 * engine host and main sees no traffic; a window may ask again for another session. Without one,
 * main keeps the control end and only checks what arrives.
 */
export function openRelay(contents: WebContents): void {
  relays.get(contents.id)?.close();
  relays.delete(contents.id);
  const control = new MessageChannelMain();
  const frames = new MessageChannelMain();
  if (engine?.connect(contents.id, control.port1, frames.port1) === true) {
    const host = engine;
    if (!watched.has(contents)) {
      watched.add(contents);
      contents.once("destroyed", () => {
        host.disconnect(contents.id);
      });
    }
  } else {
    frames.port1.close();
    const port1 = control.port1;
    relays.set(contents.id, port1);
    port1.on("message", (event) => {
      const problem = checkMessage(event.data as unknown);
      if (problem !== null) {
        log("warn", `relay: dropped a message (${problem})`);
      }
    });
    port1.start();
    contents.once("destroyed", () => {
      if (relays.get(contents.id) === port1) {
        relays.delete(contents.id);
      }
      port1.close();
    });
  }
  contents.postMessage(channel.port, null, [control.port2]);
  contents.postMessage(channel.framePort, null, [frames.port2]);
}
