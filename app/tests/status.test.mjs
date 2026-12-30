import assert from "node:assert/strict";
import { test } from "node:test";
import { modeBadge } from "../src/components/mode-badge.ts";
import { tr } from "../src/i18n/tr.ts";
import { createStatusBar } from "../src/status/status-bar.ts";
import { open } from "./app.mjs";
import { fakeDocument } from "./dom.mjs";
import { fakeBridge } from "./fake-bridge.mjs";

const ready = { signedIn: true, accepted: true };
const status = { mode: "secure" };

test("the badge shows the mode, explains itself and is not a switch", async () => {
  const app = await open(ready);
  const badge = app.root.find("details").find((d) => d.getAttribute("class") === "badge");
  assert.equal(badge.find("summary")[0].textContent, tr.status.badge);
  assert.ok(badge.textContent.includes(tr.status.about));
  assert.equal(badge.find("input").length + badge.find("button").length, 0);
  assert.equal(modeBadge(fakeDocument(), "open"), null);
});

test("the quota is updated on request and hidden when unknown or failing", async () => {
  const fake = fakeBridge({ remaining: 12345 });
  const bar = createStatusBar(fakeDocument(), fake.bridge, status);
  await bar.refresh();
  assert.ok(bar.element.textContent.includes(tr.status.remaining(12345)));
  fake.fake.remaining = 7;
  await bar.refresh();
  assert.ok(bar.element.textContent.includes(tr.status.remaining(7)));
  for (const value of [null, undefined, -1, 1.5, "9"]) {
    fake.fake.remaining = value;
    await bar.refresh();
    assert.ok(!bar.element.textContent.includes("belirteç"), String(value));
  }
  fake.fake.remaining = 5;
  fake.fail.quota = "offline";
  await bar.refresh();
  assert.ok(!bar.element.textContent.includes("belirteç"));
});

test("an older quota answer does not overwrite a newer one", async () => {
  const answers = [];
  const bar = createStatusBar(fakeDocument(), { quota: () => new Promise((resolve) => answers.push(resolve)) }, status);
  const first = bar.refresh();
  const second = bar.refresh();
  answers[1]({ remainingTokens: 2 });
  answers[0]({ remainingTokens: 99 });
  await Promise.all([first, second]);
  assert.ok(bar.element.textContent.includes(tr.status.remaining(2)));
});

test("the main screen has room for the chat and can change the key", async () => {
  const app = await open(ready);
  assert.ok(app.root.find("section").some((s) => s.getAttribute("id") === "chat"));
  assert.ok(app.text().includes(tr.status.remaining(1234)));
  await app.press(tr.settings.open);
  await app.press(tr.settings.sections.key[0]);
  await app.press(tr.settings.key.change);
  assert.equal(app.heading(), tr.wizard.paste.title);
  await app.press(tr.back);
  assert.equal(app.heading(), tr.wizard.getKey.title);
});
