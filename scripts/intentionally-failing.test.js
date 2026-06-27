import { expect, test } from "bun:test";

test("intentional PR failure", () => {
  expect(true).toBe(false);
});
