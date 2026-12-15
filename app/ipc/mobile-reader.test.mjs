import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { samples } from "./mobile-reader.test.ts";

test("mobile reader command samples match the Rust wire vectors", () => {
  const wire = JSON.parse(readFileSync(new URL("./mobile-reader-samples.json", import.meta.url), "utf8"));
  assert.deepEqual(samples, wire);
});
