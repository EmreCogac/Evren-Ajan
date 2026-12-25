import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { tr } from "../src/i18n/tr.ts";
import { showStart } from "../src/screens/start.ts";

// Just enough of the DOM; it has no `innerHTML`, so markup cannot be parsed.
function element() {
  return {
    textContent: "",
    className: "",
    children: [],
    setAttribute() {},
    replaceChildren(...children) {
      this.children = children;
    },
  };
}

async function render(appInfo) {
  const root = element();
  await showStart({ createElement: element }, root, appInfo);
  return root.children.map((child) => child.textContent);
}

test("says the project is unofficial and shows the version from the bridge", async () => {
  const texts = await render(async () => ({ version: "1.2.3" }));
  assert.ok(texts.includes(tr.unofficial));
  assert.match(tr.unofficial, /resmi değildir/);
  assert.equal(texts.at(-1), tr.ready("1.2.3"));
});

test("a failing bridge gives a calm message without the raw error", async () => {
  const texts = await render(async () => {
    throw new Error("secret detail");
  });
  assert.equal(texts.at(-1), tr.failed);
  assert.ok(!texts.join(" ").includes("secret detail"));
  assert.ok(texts.includes(tr.unofficial));
});

const sources = readdirSync(join(import.meta.dirname, "../src"), { recursive: true })
  .filter((name) => /\.(ts|html|css)$/.test(name))
  .map((name) => [name, readFileSync(join(import.meta.dirname, "../src", name), "utf8")]);

test("the frontend names no remote address and parses no HTML", () => {
  assert.ok(sources.length >= 6);
  for (const [name, text] of sources) {
    assert.doesNotMatch(text, /(https?|wss?|ftp):|["'(]\/\//i, name);
    assert.doesNotMatch(text, /innerHTML|outerHTML|insertAdjacentHTML|\beval\(|new Function/, name);
  }
});

test("the page has no inline script or style, which the CSP would block", () => {
  const html = readFileSync(join(import.meta.dirname, "../src/index.html"), "utf8");
  assert.doesNotMatch(html, /<style|\sstyle=|\son[a-z]+=|<script(?![^>]*\ssrc=)/i);
});
