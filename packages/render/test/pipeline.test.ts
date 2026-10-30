import { expect, test } from "vitest";
import { renderText } from "../src/pipeline";

test("paragraphs split on blank lines", () => {
  expect(renderText("one\n\ntwo\n  \nthree")).toEqual([
    { kind: "text", text: "one" },
    { kind: "text", text: "two" },
    { kind: "text", text: "three" },
  ]);
});

test("streaming in pieces ends with the same blocks as one call", () => {
  const text = "first line\nstill first\n\nsecond\n\n\nthird";
  let streamed = "";
  let last = renderText("");
  for (const piece of text.match(/.{1,3}/gs) ?? []) {
    streamed += piece;
    last = renderText(streamed);
  }
  expect(last).toEqual(renderText(text));
});

test("empty text has no blocks", () => {
  expect(renderText("  \n\n ")).toEqual([]);
});
