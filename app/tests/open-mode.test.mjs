import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { tr } from "../src/i18n/tr.ts";
import { open } from "./app.mjs";
import { settle } from "./dom.mjs";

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

// Raise `version` with any change to the warning and pin the new text here.
const PINNED = { 1: "ccb24ba3992d41f441b685d06cfe7d7f715aa449b49a97ad0a46b55a30f93cad" };

test("a changed warning needs a new version, so that everyone is asked again", () => {
  const { title, body, confirm, version } = tr.openMode;
  const hash = createHash("sha256").update(JSON.stringify([title, body, confirm])).digest("hex");
  assert.equal(hash, PINNED[version]);
});

const text = tr.openMode;
const openBuild = { available: true, locked: false, provider: false };
const signedIn = (more) => ({ signedIn: true, accepted: true, ...more });
const banner = (app) => app.root.find("div").find((d) => d.getAttribute("class")?.startsWith("mode-banner"));
const secureBadges = (app) => app.root.find("summary").filter((s) => s.textContent === tr.status.badge);

/** Never both badges, on whatever screen. */
function shows(app, mode) {
  assert.equal(banner(app).getAttribute("class").includes("open"), mode === "open");
  assert.equal(banner(app).textContent.includes(text.badge + text.noProvider), mode === "open");
  if (mode === "open") assert.equal(secureBadges(app).length, 0);
  assert.equal(app.root.childNodes[0], banner(app), "the banner stays above the screen");
}

async function modeScreen(state) {
  const app = await open(signedIn(state));
  await app.press(tr.settings.open);
  await app.press(text.section[0]);
  return app;
}

async function answer(app, label) {
  app.doc.body.find("button").find((b) => b.textContent === label).click();
  await settle();
}

test("a public build has no entry for the mode", async () => {
  const app = await open(signedIn());
  shows(app, "secure");
  assert.equal(secureBadges(app).length, 1);
  await app.press(tr.settings.open);
  assert.equal(app.button(text.section[0]), undefined);
});

test("where the administrator locked it, the entry says so and cannot be used", async () => {
  const app = await modeScreen({ openMode: { ...openBuild, locked: true } });
  assert.ok(app.text().includes(text.locked));
  assert.equal(app.button(text.enter).getAttribute("disabled"), "");
  await app.press(text.enter);
  assert.equal(app.doc.body.find("dialog").length, 0);
  assert.equal(app.called("openModeOn").length, 0);
});

test("the switch needs the warning, and one click goes back from any screen", async () => {
  const app = await modeScreen({ openMode: openBuild });
  await app.press(text.enter);
  const dialog = app.doc.body.find("dialog")[0];
  for (const line of [text.title, ...text.body, text.noProvider]) assert.ok(dialog.textContent.includes(line), line);
  await answer(app, text.stay);
  assert.equal(app.called("openModeOn").length, 0);
  shows(app, "secure");

  await app.press(text.enter);
  await answer(app, text.confirm);
  assert.deepEqual(app.called("openModeOn"), [["openModeOn", text.version]]);
  shows(app, "open");
  await app.press(tr.back);
  shows(app, "open");
  await app.press(tr.back);
  shows(app, "open");

  await app.press(text.leave);
  assert.equal(app.called("openModeOff").length, 1);
  shows(app, "secure");
  assert.equal(secureBadges(app).length, 1);
  assert.ok(banner(app).textContent.includes(text.returned));
});

test("a refused switch changes nothing and says why", async () => {
  const app = await modeScreen({ openMode: openBuild });
  app.fail.openModeOn = "locked";
  await app.press(text.enter);
  await answer(app, text.confirm);
  shows(app, "secure");
  assert.ok(app.text().includes("ham ayrıntı"));
});

test("going back during a run is refused and the badge stays", async () => {
  const app = await open(signedIn({ openMode: openBuild, mode: "open" }));
  shows(app, "open");
  app.fail.openModeOff = "busy_chat";
  await app.press(text.leave);
  shows(app, "open");
  assert.ok(banner(app).textContent.includes("ham ayrıntı"));
  delete app.fail.openModeOff;
  app.fake.modeWarning = "Kaydedilemedi.";
  await app.press(text.leave);
  shows(app, "secure");
  assert.ok(banner(app).textContent.includes("Kaydedilemedi."));
});

test("with a provider the badge says where the data goes", async () => {
  const app = await open(signedIn({ openMode: { ...openBuild, provider: true }, mode: "open" }));
  assert.ok(banner(app).textContent.includes(text.badge + text.badgeLine));
  assert.ok(!banner(app).textContent.includes(text.noProvider));
});
