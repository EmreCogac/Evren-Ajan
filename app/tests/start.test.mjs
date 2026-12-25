import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { createScreens } from "../src/components/screens.ts";
import { tr } from "../src/i18n/tr.ts";
import { aboutScreen } from "../src/screens/about.ts";
import { startScreen } from "../src/screens/start.ts";
import { fakeDocument, settle } from "./dom.mjs";

async function render(appInfo) {
  const doc = fakeDocument();
  const root = doc.createElement("main");
  createScreens(root)(startScreen(doc, { appInfo, onAbout() {} }));
  await settle();
  return root.childNodes.map((child) => child.textContent);
}

test("says the project is unofficial and shows the version from the bridge", async () => {
  const texts = await render(async () => ({ version: "1.2.3" }));
  assert.ok(texts.includes(tr.unofficial));
  assert.ok(texts.includes(tr.start.ready("1.2.3")));
});

test("a failing bridge gives a calm message without the raw error", async () => {
  const texts = await render(async () => {
    throw new Error("secret detail");
  });
  assert.ok(texts.includes(tr.start.failed));
  assert.ok(!texts.join(" ").includes("secret detail"));
  assert.ok(texts.includes(tr.unofficial));
});

test("a screen change moves focus to the new heading, the first screen does not", () => {
  const doc = fakeDocument();
  const root = doc.createElement("main");
  const show = createScreens(root);
  show(aboutScreen(doc, { onBack() {} }));
  assert.equal(doc.activeElement, null);
  show(aboutScreen(doc, { onBack() {} }));
  assert.equal(doc.activeElement, root.querySelector("h1"));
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
