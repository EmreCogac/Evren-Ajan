import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { createScreens } from "../src/components/screens.ts";
import { tr } from "../src/i18n/tr.ts";
import { aboutScreen } from "../src/screens/about.ts";
import { open } from "./app.mjs";
import { fakeDocument } from "./dom.mjs";

test("says the project is unofficial and shows the version from the bridge", async () => {
  const app = await open({ signedIn: true, accepted: true });
  assert.ok(app.text().includes(tr.unofficialShort));
  await app.press(tr.about.open);
  assert.ok(app.text().includes(tr.unofficial));
  assert.ok(app.text().includes(tr.start.ready("1.2.3")));
});

test("a failing bridge gives a calm message without the raw error", async () => {
  const app = await open({ signedIn: true, accepted: true }, (fake) => (fake.fail.appInfo = "unexpected"));
  assert.ok(app.text().includes(tr.start.failed));
  assert.ok(!app.text().includes("ham ayrıntı"));
  assert.ok(app.text().includes(tr.unofficialShort));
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
    // The SVG namespace is a name, not an address: nothing is loaded from it.
    // The one exception is the portal address, shown to the user and opened only by the core.
    const allowed = name === "bridge.ts" ? text.replace('"https://evren.ssyz.org.tr"', '""') : text;
    assert.doesNotMatch(allowed.replace('"http://www.w3.org/2000/svg"', '""'), /(https?|wss?|ftp):|["'(]\/\//i, name);
    assert.doesNotMatch(text, /innerHTML|outerHTML|insertAdjacentHTML|\beval\(|new Function/, name);
  }
});

test("the page has no inline script or style, which the CSP would block", () => {
  const html = readFileSync(join(import.meta.dirname, "../src/index.html"), "utf8");
  assert.doesNotMatch(html, /<style|\sstyle=|\son[a-z]+=|<script(?![^>]*\ssrc=)/i);
});
