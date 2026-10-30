import { expect, test } from "vitest";
import { checkMessage, MAX_MESSAGE_BYTES } from "../src/main/connection/check";

test("requests, notifications and responses pass", () => {
  expect(checkMessage('{"id":1,"method":"core/hello","params":{}}')).toBeNull();
  expect(checkMessage('{"method":"session/delta","params":{}}')).toBeNull();
  expect(checkMessage('{"id":1,"result":{}}')).toBeNull();
});

test("malformed messages are named", () => {
  expect(checkMessage(42)).toBe("not_text");
  expect(checkMessage("{")).toBe("not_json");
  expect(checkMessage("[1]")).toBe("not_an_object");
  expect(checkMessage("null")).toBe("not_an_object");
  expect(checkMessage('{"method":7}')).toBe("no_method_or_id");
  expect(checkMessage('{"params":{}}')).toBe("no_method_or_id");
});

test("a message over the limit is too large", () => {
  const padding = "x".repeat(MAX_MESSAGE_BYTES);
  expect(checkMessage(`{"method":"m","pad":"${padding}"}`)).toBe("too_large");
});
