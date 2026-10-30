import { expect, test } from "vitest";
import { Store } from "../src/store";

function manual(): { schedule: (flush: () => void) => void; run: () => void } {
  const queue: (() => void)[] = [];
  return {
    schedule: (flush) => queue.push(flush),
    run: () => {
      for (const flush of queue.splice(0)) {
        flush();
      }
    },
  };
}

test("listeners hear once per flush and read the latest value", () => {
  const clock = manual();
  const store = new Store(0, clock.schedule);
  const seen: number[] = [];
  store.subscribe(() => seen.push(store.get()));
  store.set(1);
  store.set(2);
  expect(seen).toEqual([]);
  clock.run();
  expect(seen).toEqual([2]);
});

test("setting the same value notifies nobody", () => {
  const clock = manual();
  const value = { a: 1 };
  const store = new Store(value, clock.schedule);
  let calls = 0;
  store.subscribe(() => calls++);
  store.set(value);
  clock.run();
  expect(calls).toBe(0);
});

test("an unsubscribed listener hears nothing", () => {
  const clock = manual();
  const store = new Store("a", clock.schedule);
  let calls = 0;
  const stop = store.subscribe(() => calls++);
  stop();
  store.set("b");
  clock.run();
  expect(calls).toBe(0);
});
