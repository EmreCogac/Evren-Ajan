import assert from "node:assert/strict";
import { test } from "node:test";
import { ARM_DELAY_MS } from "../src/approval/approval.ts";
import { tr } from "../src/i18n/tr.ts";
import { open } from "./app.mjs";
import { settle } from "./dom.mjs";

const text = tr.screen;
const words = text.indicator;
const signedIn = (more) => ({ signedIn: true, accepted: true, ...more });
const status = (more) => ({
  available: true,
  enabled: false,
  locked: false,
  explanation: "Kapalı.",
  programs: [],
  nextChat: false,
  ...more,
});
const byClass = (app, name) => app.root.all().find((n) => n.getAttribute?.("class") === name);
const bar = (app) => byClass(app, "screen-bar");
const shown = (app) => bar(app).getAttribute("hidden") === null;
const mark = (app) => byClass(app, "screen-slot")?.textContent ?? "";
const dialog = (app) => app.doc.body.find("dialog")[0];

async function answer(app, label) {
  app.doc.body.find("button").find((b) => b.textContent === label).click();
  await settle();
}

async function section(state, prepare) {
  const app = await open(signedIn(state), prepare);
  await app.press(tr.settings.open);
  await app.press(tr.settings.sections.screen[0]);
  return app;
}

async function running(state) {
  const app = await open(signedIn({ folder: { name: "B", display: "Belgeler" }, ...state }));
  const field = app.root.find("textarea")[0];
  field.value = "pencereyi oku";
  field.dispatch("keydown", field, { key: "Enter", preventDefault() {} });
  await settle();
  app.step = async (stepState, screen = { kind: "read", program: "defter.exe" }) => {
    app.sends[0].send({ type: "tool", id: 1, title: "Pencere", target: "defter.exe", state: stepState, screen });
    await settle();
  };
  return app;
}

test("switching on needs the explanation read, and the safe answer has the focus", async () => {
  const app = await section();
  await app.press(text.turnOn);
  for (const line of [text.warningTitle, ...text.warning]) assert.ok(dialog(app).textContent.includes(line), line);
  assert.equal(app.doc.activeElement.textContent, tr.cancel);
  await answer(app, tr.cancel);
  assert.equal(app.called("screenSet").length, 0);

  await app.press(text.turnOn);
  await answer(app, text.confirm);
  assert.deepEqual(app.called("screenSet"), [["screenSet", true]]);
  assert.ok(app.text().includes(text.on));
  await app.press(text.turnOff);
  assert.equal(dialog(app), undefined);
  assert.deepEqual(app.called("screenSet").at(-1), ["screenSet", false]);
});

test("the status bar carries a mark only while the helper is on", async () => {
  const off = await open(signedIn());
  assert.equal(mark(off), "");
  const on = await open(signedIn({ screen: status({ enabled: true }) }));
  assert.equal(mark(on), words.mark);
  assert.ok(!shown(on));
});

test("programs are chosen by handle, and a refused one says why and cannot be added", async () => {
  const windows = [
    { id: 4, program: "defter.exe", title: "Notlar", refusal: null, added: false },
    { id: 5, program: "chrome.exe", title: "Banka", refusal: "Tarayıcılarda çalışmaz.", added: false },
  ];
  const app = await section({ windows });
  await app.press(text.fromOpen);
  assert.ok(app.text().includes("Tarayıcılarda çalışmaz."));
  const adds = app.root.find("button").filter((b) => b.textContent === text.add);
  assert.equal(adds.length, 1);
  adds[0].click();
  await settle();
  assert.deepEqual(app.called("screenAdd"), [["screenAdd", 4]]);
  await app.press(text.remove);
  assert.deepEqual(app.called("screenRemove"), [["screenRemove", 4]]);
  await app.press(text.fromFile);
  assert.equal(app.called("screenPick").length, 1);
});

test("a locked helper offers no switch and no way to add a program", async () => {
  const app = await section({ screen: status({ locked: true, explanation: "Yöneticin kapattı." }) });
  assert.ok(app.text().includes("Yöneticin kapattı."));
  for (const label of [text.turnOn, text.turnOff, text.fromOpen, text.fromFile]) {
    assert.equal(app.button(label), undefined, label);
  }
});

test("on a system without the helper the section says so", async () => {
  const app = await section({ screen: status({ available: false }) });
  assert.ok(app.text().includes(text.unavailable));
  assert.equal(app.button(text.turnOn), undefined);
  assert.equal(app.button(text.fromOpen), undefined);
});

test("the bar names the program while a screen tool runs and goes when it ends", async () => {
  const app = await running();
  assert.ok(!shown(app));
  await app.step("started", { kind: "act", program: "defter.exe" });
  assert.ok(shown(app));
  assert.ok(bar(app).textContent.includes(words.program("defter.exe")));
  assert.ok(bar(app).textContent.includes(words.acting));
  assert.equal(bar(app).childNodes[0].getAttribute("role"), "status");
  assert.equal(app.root.childNodes.at(-1), bar(app));
  await app.step("done");
  assert.ok(!shown(app));
  await app.step("started", { kind: "read", program: null });
  assert.ok(bar(app).textContent.includes(words.listing));
});

test("the bar goes when the run fails or ends by itself", async () => {
  for (const finish of [(send) => send.reject({ code: "offline" }), (send) => send.resolve({ ended: "stopped" })]) {
    const app = await running();
    await app.step("started");
    finish(app.sends[0]);
    await settle();
    assert.ok(!shown(app));
  }
});

test("one click stops, and the bar stays until the core confirms it", async () => {
  const app = await running();
  await app.step("started");
  app.fail.chatStop = "unexpected";
  await app.press(words.stop);
  assert.ok(shown(app));
  assert.ok(bar(app).textContent.includes(words.stopFailed));
  delete app.fail.chatStop;
  await app.press(words.stop);
  assert.equal(app.called("chatStop").length, 2);
  assert.ok(!shown(app));
});

test("before the answer the bar says it waits, and a late stop says to look at the window", async () => {
  const app = await running();
  await app.step("started", { kind: "act", program: "defter.exe" });
  app.sends[0].send({ type: "approval", id: 1, title: "Pencere", target: "defter.exe", level: "command", details: null });
  await settle();
  assert.ok(bar(app).textContent.includes(words.waiting));
  const allow = app.doc.body.find("button").find((b) => b.textContent === tr.approval.allowCommand);
  await new Promise((resolve) => setTimeout(resolve, ARM_DELAY_MS + 50));
  allow.click();
  await settle();
  assert.ok(bar(app).textContent.includes(words.acting));
  await app.press(words.stop);
  assert.ok(app.text().includes(words.lookAtWindow));
});

test("a stop before the approval does not say anything may have happened", async () => {
  const app = await running();
  await app.step("started", { kind: "act", program: "defter.exe" });
  app.sends[0].send({ type: "approval", id: 1, title: "Pencere", target: "defter.exe", level: "command", details: null });
  await settle();
  await app.press(words.stop);
  assert.ok(!app.text().includes(words.lookAtWindow));
});

test("Esc stops screen work, and only that", async () => {
  const app = await running();
  app.doc.press("Escape");
  assert.equal(app.called("chatStop").length, 0);
  await app.step("started");
  app.doc.press("Enter");
  app.doc.press("Escape", { repeat: true });
  assert.equal(app.called("chatStop").length, 0);
  app.doc.press("Escape");
  await settle();
  assert.equal(app.called("chatStop").length, 1);
  assert.ok(!shown(app));
});

test("Esc on an approval question refuses it and never approves", async () => {
  const app = await running();
  await app.step("started");
  app.sends[0].send({ type: "approval", id: 1, title: "Pencere", target: "defter.exe", level: "command", details: null });
  await settle();
  app.doc.press("Escape");
  assert.equal(app.called("chatStop").length, 0);
  // What the browser does with the same key in a modal dialog.
  dialog(app).close();
  await settle();
  assert.deepEqual(app.called("approvalAnswer"), [["approvalAnswer", 1, false]]);
});

test("the Open Mode banner stays on top and the bar at the bottom", async () => {
  const app = await running({ mode: "open", openMode: { available: true, locked: false, provider: false } });
  await app.step("started");
  assert.equal(app.root.childNodes[0], byClass(app, "mode-banner"));
  assert.equal(app.root.childNodes.at(-1), bar(app));
});
