import { expect, test } from "vitest";
import { utf8Length } from "../src/transport";

const samples = ["", "plain", "é", "中文", "😀", "a😀b", "\ud800", "\udc00", "x\ud800y", "😀\ud800", "€".repeat(1000)];

test("utf8Length matches TextEncoder", () => {
  const encoder = new TextEncoder();
  for (const sample of samples) {
    expect(utf8Length(sample), JSON.stringify(sample)).toBe(encoder.encode(sample).length);
  }
});
