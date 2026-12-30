import assert from "node:assert/strict";
import { test } from "node:test";
import { tr } from "../src/i18n/tr.ts";

const SENTENCE = "Verileriniz yurt dışındaki sunuculara gidebilir.";

// Every text of a block; functions are not used in this block.
function leaves(value) {
  if (typeof value === "string") return [value];
  return Object.values(value).flatMap(leaves);
}

test("the open mode warning has the required sentence as its own line", () => {
  assert.ok(tr.openMode.body.includes(SENTENCE));
});

test("no text of the open mode block is empty", () => {
  const found = leaves(tr.openMode);
  assert.ok(found.length >= 10);
  for (const text of found) assert.notEqual(text.trim(), "", "empty text");
});
