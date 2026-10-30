import { expect, test } from "vitest";
import { PortTransport, type Dropped } from "../src/port";
import { MAX_MESSAGE_BYTES, MessageTooLarge } from "../src/transport";

function next(transport: PortTransport): Promise<string> {
  return new Promise((resolve) => {
    const stop = transport.onMessage((text) => {
      stop();
      resolve(text);
    });
  });
}

test("text messages pass through in order", async () => {
  const { port1, port2 } = new MessageChannel();
  const transport = new PortTransport(port1);
  const received: string[] = [];
  const done = new Promise<void>((resolve) => {
    transport.onMessage((text) => {
      received.push(text);
      if (received.length === 2) {
        resolve();
      }
    });
  });
  port2.postMessage('{"id":1}');
  port2.postMessage('{"id":2}');
  await done;
  expect(received).toEqual(['{"id":1}', '{"id":2}']);
  transport.close();
  port2.close();
});

test("messages that are not text are dropped", async () => {
  const { port1, port2 } = new MessageChannel();
  const dropped: Dropped[] = [];
  const transport = new PortTransport(port1, (reason) => dropped.push(reason));
  const text = next(transport);
  port2.postMessage({ id: 1 });
  port2.postMessage("after");
  expect(await text).toBe("after");
  expect(dropped).toEqual(["not_text"]);
  transport.close();
  port2.close();
});

test("sending more than the limit throws", () => {
  const { port1, port2 } = new MessageChannel();
  const transport = new PortTransport(port1);
  expect(() => {
    transport.send("x".repeat(MAX_MESSAGE_BYTES + 1));
  }).toThrow(MessageTooLarge);
  transport.close();
  port2.close();
});

test("closing calls the close handlers once", () => {
  const { port1, port2 } = new MessageChannel();
  const transport = new PortTransport(port1);
  let closed = 0;
  transport.onClose(() => {
    closed++;
  });
  transport.close();
  transport.close();
  expect(closed).toBe(1);
  port2.close();
});
