import { expect, test } from "vitest";
import { attentionCount, copiedText, externalUrl, maxCopiedText } from "../src/main/bridge/checks";

test("only https, http and mailto links open outside", () => {
  expect(externalUrl("https://example.com/a?b")).toBe("https://example.com/a?b");
  expect(externalUrl("http://example.com")).toBe("http://example.com/");
  expect(externalUrl("mailto:someone@example.com")).toBe("mailto:someone@example.com");
  expect(externalUrl("file:///etc/passwd")).toBeNull();
  expect(externalUrl("javascript:alert(1)")).toBeNull();
  expect(externalUrl("app://dither/index.html")).toBeNull();
  expect(externalUrl("not a url")).toBeNull();
  expect(externalUrl(7)).toBeNull();
});

test("the attention count is a non-negative integer", () => {
  expect(attentionCount(0)).toBe(0);
  expect(attentionCount(3)).toBe(3);
  expect(attentionCount(-1)).toBeNull();
  expect(attentionCount(1.5)).toBeNull();
  expect(attentionCount(Number.NaN)).toBeNull();
  expect(attentionCount("2")).toBeNull();
});

test("only text of bounded length is copied", () => {
  expect(copiedText(":root {}")).toBe(":root {}");
  expect(copiedText("x".repeat(maxCopiedText))).toHaveLength(maxCopiedText);
  expect(copiedText("x".repeat(maxCopiedText + 1))).toBeNull();
  expect(copiedText(42)).toBeNull();
});
