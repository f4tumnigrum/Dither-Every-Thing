import "@dither/ui/globals.css";
import { mount } from "@dither/ui";
import { PortFrames, PortTransport, type EngineLink } from "@dither/client";
import { channel } from "../shared/channels";
import type { DitherShell } from "../shared/shell";
import { desktopPlatform } from "./platform";

declare global {
  interface Window {
    readonly ditherShell: DitherShell;
  }
}

function portType(data: unknown): unknown {
  return typeof data === "object" && data !== null && "type" in data ? data.type : null;
}

/**
 * Asks main for a fresh pair of ports and waits for both: the control channel and the frame
 * channel. Main answers every request, with or without an engine behind it.
 */
function requestLink(shell: DitherShell): Promise<EngineLink> {
  return new Promise((resolve) => {
    let control: MessagePort | null = null;
    let frames: MessagePort | null = null;
    const receive = (event: MessageEvent<unknown>): void => {
      const port = event.ports[0];
      if (event.source !== window || event.origin !== window.location.origin || port === undefined) {
        return;
      }
      const type = portType(event.data);
      if (type === channel.port) {
        control?.close();
        control = port;
      } else if (type === channel.framePort) {
        frames?.close();
        frames = port;
      } else {
        return;
      }
      if (control !== null && frames !== null) {
        window.removeEventListener("message", receive);
        resolve({ control: new PortTransport(control), frames: new PortFrames(frames) });
      }
    };
    window.addEventListener("message", receive);
    shell.requestPort();
  });
}

const root = document.getElementById("root");
if (root !== null) {
  const shell = window.ditherShell;
  void Promise.all([shell.appearance(), shell.shellInfo()]).then(([preferences, info]) => {
    mount(
      root,
      desktopPlatform(shell, () => requestLink(shell), preferences, info),
    );
  });
}
