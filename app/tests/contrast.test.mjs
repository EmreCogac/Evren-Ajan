import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const css = readFileSync(join(import.meta.dirname, "../src/styles.css"), "utf8");

/** The colour variables of each `:root` block: first the light one, then the dark one. */
const blocks = [...css.matchAll(/:root\s*\{([^}]*)\}/g)].map(([, body]) =>
  Object.fromEntries([...body.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})\s*;/gi)].map(([, name, hex]) => [name, hex])),
);
const themes = { light: blocks[0], dark: { ...blocks[0], ...blocks[1] } };

function luminance(hex) {
  const [r, g, b] = [1, 3, 5].map((at) => {
    const c = parseInt(hex.slice(at, at + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function ratio(one, other) {
  const [high, low] = [luminance(one), luminance(other)].sort((a, b) => b - a);
  return (high + 0.05) / (low + 0.05);
}

const GROUNDS = ["bg", "side", "surface", "hover"];
const TILES = ["blue", "purple", "cyan", "green"];
const on = (names, grounds, least) => names.flatMap((name) => grounds.map((ground) => [name, ground, least]));
// Text needs 4.5:1; control borders, marks and the focus ring need 3:1.
const PAIRS = [
  ...on(["text", "muted", "accent", "warning", "error"], GROUNDS, 4.5),
  ...on(["text"], ["bubble", "warning-bg", "error-bg"], 4.5),
  ...on(["primary-text"], ["primary", "primary-hover"], 4.5),
  ...on(["selected-text"], ["selected"], 4.5),
  ...on(["ok"], ["ok-bg", "side"], 4.5),
  ...on(["warning"], ["warning-bg"], 4.5),
  ...on(["error"], ["error-bg"], 4.5),
  ...TILES.map((tile) => [`${tile}-text`, `${tile}-bg`, 4.5]),
  ...on(["border", "accent", "warning", "error", "ok", "primary"], GROUNDS, 3),
  ...on(["accent"], ["selected", "bubble"], 3),
];

for (const [theme, colours] of Object.entries(themes)) {
  test(`${theme} colours have enough contrast`, () => {
    const low = [];
    for (const [name, ground, least] of PAIRS) {
      assert.ok(colours[name] && colours[ground], `${name} on ${ground}`);
      const found = ratio(colours[name], colours[ground]);
      if (found < least) low.push(`${name} on ${ground}: ${found.toFixed(2)} < ${least}`);
    }
    assert.deepEqual(low, []);
  });
}

test("the dark theme sets every colour of its own", () => {
  assert.equal(blocks.length, 2);
  assert.deepEqual(Object.keys(blocks[1]).sort(), Object.keys(blocks[0]).sort());
});
