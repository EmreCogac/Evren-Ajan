import assert from "node:assert/strict";
import { test } from "node:test";
import { tr } from "../src/i18n/tr.ts";
import { open } from "./app.mjs";
import { settle } from "./dom.mjs";

const { wizard: w, terms, connection } = tr;
const KEY = "evren_llm_test-0123456789";
const signedIn = { signedIn: true };
const ready = { signedIn: true, accepted: true };

/** The heading has the focus after every change of step. */
function at(app, title) {
  assert.equal(app.heading(), title);
  assert.equal(app.doc.activeElement, app.root.querySelector("h1"), `focus on ${title}`);
}

/** Presses a button of the open dialog. */
async function answer(app, label) {
  app.doc.body.find("button").find((b) => b.textContent === label).click();
  await settle();
}

async function toPaste(app) {
  await app.press(w.welcome.start);
  await app.press(w.getKey.done);
}

async function save(app, key = KEY) {
  app.keyField().value = key;
  await app.press(w.paste.save);
}

async function accept(app) {
  app.box().checked = true;
  await app.press(terms.submit);
}

test("a new user goes through every step, forwards and back", async () => {
  const app = await open();
  at(app, w.welcome.title);
  await app.press(w.welcome.start);
  at(app, w.getKey.title);
  await app.press(tr.back);
  at(app, w.welcome.title);
  await toPaste(app);
  at(app, w.paste.title);
  await app.press(tr.back);
  at(app, w.getKey.title);
  await app.press(w.getKey.done);
  await save(app);
  at(app, terms.title);
  await app.press(tr.back);
  at(app, w.paste.title);
  await app.press(w.paste.keep);
  await accept(app);
  at(app, w.memory.title);
  await app.press(tr.back);
  at(app, terms.title);
  assert.ok(app.text().includes(terms.already));
  await app.press(w.next);
  await app.press(w.memory.skip);
  at(app, w.finish.title);
  assert.ok(app.text().includes(w.finish.works));
  await app.press(tr.back);
  at(app, w.memory.title);
  await app.press(w.next);
  await app.press(w.finish.open);
  at(app, tr.appName);
  assert.ok(app.root.find("section").some((s) => s.getAttribute("id") === "chat"));
  assert.equal(app.called("setMemory").length, 0);
});

test("a restart continues at the step that is still open", async () => {
  assert.equal((await open()).heading(), w.welcome.title);
  const half = await open(signedIn);
  assert.equal(half.heading(), terms.title);
  assert.equal(half.called("termsGet").length, 1);
  const done = await open(ready);
  assert.equal(done.heading(), tr.appName);
  await done.press(tr.about.open);
  assert.ok(done.text().includes(tr.start.ready("1.2.3")));
});

test("every step has a picture with a description, help and a progress line", async () => {
  const app = await open();
  const seen = [];
  const check = () => {
    const [picture] = app.root.find("svg");
    assert.ok(picture.getAttribute("aria-label").length > 10, app.heading());
    assert.equal(picture.getAttribute("role"), "img");
    assert.equal(app.root.find("summary")[0].textContent, w.stuck);
    assert.ok(app.text().includes(w.progress(seen.length + 1, 6)), app.heading());
    seen.push(app.heading());
  };
  check();
  await app.press(w.welcome.start);
  check();
  await app.press(w.getKey.done);
  check();
  await save(app);
  check();
  await accept(app);
  check();
  await app.press(w.memory.skip);
  check();
  assert.equal(new Set(seen).size, 6);
});

test("the Tab order follows the page on every step", async () => {
  const app = await open();
  assert.deepEqual(app.tabOrder(), [w.welcome.start, w.stuck]);
  await app.press(w.welcome.start);
  assert.deepEqual(app.tabOrder(), [tr.back, w.getKey.done, w.stuck]);
  await app.press(w.getKey.done);
  assert.deepEqual(app.tabOrder(), ["password", w.paste.show, w.paste.clipboard, tr.back, w.paste.save, w.stuck]);
  await save(app);
  assert.deepEqual(app.tabOrder(), [terms.region, "checkbox", tr.back, terms.submit, w.stuck]);
  await accept(app);
  assert.deepEqual(app.tabOrder(), ["checkbox", tr.back, w.memory.skip, w.next, w.stuck]);
  await app.press(w.memory.skip);
  assert.deepEqual(app.tabOrder(), [tr.back, w.finish.open, w.stuck]);
  assert.ok(app.root.all().every((n) => Number(n.getAttribute?.("tabindex") ?? 0) <= 0));
});

test("welcome says it is unofficial, what leaves the computer and what the policy says", async () => {
  const app = await open({ policyProblem: "Yönetici ayarı okunamadı." });
  for (const text of [tr.unofficial, w.welcome.leaves, ...w.welcome.items, "Maskeleme açık.", "Yönetici ayarı okunamadı."]) {
    assert.ok(app.text().includes(text), text);
  }
});

test("getting the key never asks for e-Devlet data and opens the portal only after a confirmation", async () => {
  const app = await open();
  await app.press(w.welcome.start);
  assert.equal(app.root.find("input").length, 0);
  assert.ok(app.text().includes(w.getKey.never));
  assert.ok(app.text().includes(w.getKey.noAddress));
  app.bridge.portalAddress = "https://portal.ornek";
  await app.press(tr.back);
  await app.press(w.welcome.start);
  assert.ok(app.text().includes("https://portal.ornek"));
  assert.ok(!app.text().includes(w.getKey.noAddress));
  await app.press(tr.portal.open);
  assert.equal(app.called("portalOpen").length, 0);
  await answer(app, tr.cancel);
  assert.equal(app.called("portalOpen").length, 0);
  await app.press(tr.portal.open);
  await answer(app, tr.link.open);
  assert.equal(app.called("portalOpen").length, 1);
});

test("the clipboard is looked at only on a press and saved only after a yes", async () => {
  const app = await open({ clipboard: true });
  await toPaste(app);
  assert.equal(app.called("clipboardKeyFind").length, 0);
  await app.press(w.paste.clipboard);
  assert.equal(app.called("clipboardKeyFind").length, 1);
  assert.equal(app.called("clipboardKeySave").length, 0);
  await answer(app, tr.cancel);
  assert.equal(app.called("clipboardKeySave").length, 0);
  assert.equal(app.heading(), w.paste.title);
  await app.press(w.paste.clipboard);
  await answer(app, w.paste.foundSave);
  assert.equal(app.called("clipboardKeySave").length, 1);
  assert.equal(app.called("keySave").length, 0);
  assert.equal(app.heading(), terms.title);
});

test("an empty clipboard or a refused save is said at the field", async () => {
  const app = await open();
  await toPaste(app);
  await app.press(w.paste.clipboard);
  assert.ok(app.text().includes(w.paste.notFound));
  assert.equal(app.doc.body.find("dialog").length, 0);
  app.fake.clipboard = true;
  app.fail.clipboardKeySave = "key_store";
  await app.press(w.paste.clipboard);
  await answer(app, w.paste.foundSave);
  assert.equal(app.heading(), w.paste.title);
  assert.ok(app.text().includes(connection.messages.key_store));
  // The clipboard changed between the question and the save.
  app.fail.clipboardKeySave = "not_found";
  await app.press(w.paste.clipboard);
  await answer(app, w.paste.foundSave);
  assert.ok(app.text().includes(w.paste.notFound));
});

test("the key is hidden, can be shown, and is gone after saving", async () => {
  const app = await open();
  await toPaste(app);
  const field = app.keyField();
  assert.equal(field.getAttribute("type"), "password");
  field.value = KEY;
  await app.press(w.paste.show);
  assert.equal(field.getAttribute("type"), "text");
  await app.press(w.paste.hide);
  assert.equal(field.getAttribute("type"), "password");
  assert.ok(!app.dump().includes(KEY));
  field.dispatch("keydown", field, { key: "Enter" });
  assert.equal(field.value, "", "cleared before the core even answers");
  await settle();
  assert.deepEqual(app.called("keySave"), [["keySave", KEY]]);
  assert.equal(app.heading(), terms.title);
  assert.ok(!app.dump().includes(KEY));
});

test("an empty field saves nothing", async () => {
  const app = await open();
  await toPaste(app);
  await app.press(w.paste.save);
  assert.equal(app.called("keySave").length, 0);
  assert.ok(app.text().includes(w.paste.empty));
  assert.equal(app.doc.activeElement, app.keyField());
});

for (const code of ["wrong_key_type", "invalid_key", "key_store", "unexpected", "something_new"]) {
  test(`saving a key that fails with ${code} stays on the step and shows no key or raw text`, async () => {
    const app = await open({}, (fake) => (fake.fail.keySave = code));
    await toPaste(app);
    await save(app, "evren_plt_secret-value");
    assert.equal(app.heading(), w.paste.title);
    const shown = connection.messages[code] ?? connection.messages.unexpected;
    assert.ok(app.text().includes(shown));
    assert.equal(app.keyField().value, "");
    assert.equal(app.doc.activeElement, app.keyField());
    assert.ok(!app.dump().includes("secret-value"));
    assert.ok(!app.text().includes("ham ayrıntı"));
  });
}

test("the wrong key type is explained", () => {
  assert.match(connection.messages.wrong_key_type, /evren_plt_/);
  assert.match(connection.messages.wrong_key_type, /evren_llm_/);
});

test("a late answer to a saved key does not move a user who went back", async () => {
  const app = await open();
  await toPaste(app);
  let finish;
  app.bridge.keySave = () => new Promise((resolve) => (finish = resolve));
  app.keyField().value = KEY;
  await app.press(w.paste.save);
  await app.press(tr.back);
  finish();
  await settle();
  assert.equal(app.heading(), w.getKey.title);
});

test("the terms cannot be passed without ticking the box", async () => {
  const app = await open(signedIn);
  assert.equal(app.box().checked, false);
  assert.ok(app.text().includes("Madde 1\nMadde 2"), "the whole text, without spelled line breaks");
  await app.press(terms.submit);
  assert.equal(app.called("termsAccept").length, 0);
  assert.equal(app.heading(), terms.title);
  assert.ok(app.text().includes(terms.needed));
  assert.equal(app.doc.activeElement, app.box());
  assert.equal(app.button(w.next), undefined);
  await accept(app);
  assert.deepEqual(app.called("termsAccept"), [["termsAccept", 3]]);
  at(app, w.memory.title);
});

test("changed terms are shown again, unticked, and the new version is accepted", async () => {
  const app = await open(signedIn);
  app.fail.termsAccept = "terms_required";
  app.fake.version = 4;
  app.fake.text = "Yeni metin";
  await accept(app);
  assert.ok(app.text().includes(terms.changed));
  assert.ok(app.text().includes("Yeni metin"));
  assert.equal(app.box().checked, false);
  delete app.fail.termsAccept;
  await accept(app);
  assert.deepEqual(app.called("termsAccept").at(-1), ["termsAccept", 4]);
});

test("an accept that fails keeps the step and says why", async () => {
  for (const code of ["offline", "busy", "no_credit", "policy", "unexpected"]) {
    const app = await open(signedIn, (fake) => (fake.fail.termsAccept = code));
    await accept(app);
    assert.equal(app.heading(), terms.title);
    assert.ok(app.text().includes(connection.messages[code]), code);
    assert.ok(!app.text().includes("ham ayrıntı"));
  }
});

test("terms without a text offer no box", async () => {
  const app = await open({ signedIn: true, text: null });
  assert.equal(app.box(), undefined);
  assert.ok(app.text().includes(connection.messages.unexpected));
});

const nextSteps = {
  offline: connection.changeKey,
  key_rejected: connection.changeKey,
  not_signed_in: connection.addKey,
  terms_required: connection.readTerms,
  no_credit: null,
  busy: null,
  policy: null,
  key_store: null,
  unexpected: null,
};

for (const [code, step] of Object.entries(nextSteps)) {
  test(`${code} at start shows its message, retry and the way on`, async () => {
    const app = await open(signedIn, (fake) => (fake.fail.termsGet = code));
    at(app, connection.title);
    assert.ok(app.text().includes(connection.messages[code]));
    assert.equal(app.button(connection.changeKey) !== undefined, step === connection.changeKey);
    delete app.fail.termsGet;
    await app.press(connection.retry);
    assert.equal(app.heading(), terms.title);
  });

  test(`${code} in the connection test shows its message and has a way back`, async () => {
    const app = await open(signedIn);
    app.fail.models = code;
    await accept(app);
    await app.press(w.memory.skip);
    at(app, connection.title);
    assert.ok(app.text().includes(connection.messages[code]));
    await app.press(tr.back);
    at(app, w.memory.title);
    await app.press(w.memory.skip);
    delete app.fail.models;
    await app.press(connection.retry);
    assert.equal(app.heading(), w.finish.title);
  });
}

test("a status that cannot be read can be retried", async () => {
  const app = await open(ready, (fake) => (fake.fail.status = "key_store"));
  assert.ok(app.text().includes(connection.messages.key_store));
  delete app.fail.status;
  await app.press(connection.retry);
  assert.equal(app.heading(), tr.appName);
});

test("the test says so when no model can be used, and can run again", async () => {
  const app = await open({ signedIn: true, models: [] });
  await accept(app);
  await app.press(w.memory.skip);
  assert.ok(app.text().includes(w.finish.noModels));
  assert.equal(app.button(w.finish.open), undefined);
  app.fake.models = [{ id: "m" }];
  await app.press(w.finish.again);
  assert.ok(app.button(w.finish.open));
});

async function toMemory(state, prepare) {
  const app = await open({ signedIn: true, ...state }, prepare);
  await accept(app);
  return app;
}

test("memory is off, never pre-ticked, skippable and only turned on by a tick", async () => {
  const app = await toMemory();
  assert.equal(app.box().checked, false);
  await app.press(w.next);
  assert.equal(app.called("settingsSet").length, 0);
  await app.press(tr.back);
  app.box().checked = true;
  await app.press(w.memory.skip);
  assert.equal(app.called("settingsSet").length, 0, "skip ignores the tick");
  await app.press(tr.back);
  app.box().checked = true;
  await app.press(w.next);
  assert.deepEqual(app.called("settingsSet"), [["settingsSet", { memory: true }]]);
  assert.equal(app.heading(), w.finish.title);
});

test("a locked memory setting offers no choice", async () => {
  const locked = { enabled: false, locked: true, explanation: "Hafıza yöneticin tarafından kapatıldı." };
  const app = await toMemory({ memory: locked });
  assert.equal(app.box(), undefined);
  assert.ok(app.text().includes(locked.explanation));
  assert.equal(app.button(w.memory.skip), undefined);
  await app.press(w.next);
  assert.equal(app.called("settingsSet").length, 0);
  assert.equal(app.heading(), w.finish.title);
});

test("a memory choice that cannot be saved stays and says so", async () => {
  const app = await toMemory({}, (fake) => (fake.fail.settingsSet = "unexpected"));
  app.box().checked = true;
  await app.press(w.next);
  assert.equal(app.heading(), w.memory.title);
  assert.ok(app.text().includes(connection.messages.unexpected));
});

test("nothing is kept in the browser", async () => {
  const { readdirSync, readFileSync } = await import("node:fs");
  const src = new URL("../src/", import.meta.url);
  for (const name of readdirSync(src, { recursive: true })) {
    if (!/\.(ts|html)$/.test(name)) continue;
    const text = readFileSync(new URL(name.replaceAll("\\", "/"), src), "utf8");
    assert.doesNotMatch(text, /localStorage|sessionStorage|indexedDB|document\.cookie|console\./, name);
  }
});
