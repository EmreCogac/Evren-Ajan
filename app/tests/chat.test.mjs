import assert from "node:assert/strict";
import { test } from "node:test";
import { ARM_DELAY_MS } from "../src/approval/approval.ts";
import { createChat } from "../src/chat/chat.ts";
import { tr } from "../src/i18n/tr.ts";
import { fakeDocument, settle } from "./dom.mjs";
import { fakeBridge } from "./fake-bridge.mjs";

const FOLDER = { name: "Belgeler", display: "Belgelerim/Belgeler" };
const EVIL = '<img src=x onerror="alert(1)"><script>alert(2)</script>';

async function setup(state = {}) {
  const fake = fakeBridge({ folder: FOLDER, ...state });
  const doc = fakeDocument();
  const seen = { answered: 0 };
  const chat = createChat(doc, {
    bridge: fake.bridge,
    onAnswered: () => seen.answered++,
    onChangeKey() {},
    onReadTerms() {},
    frame: (run) => run(),
  });
  for (const node of [...chat.sidebar, chat.element]) doc.body.appendChild(node);
  await settle();

  const all = (tag) => doc.body.find(tag);
  const byClass = (name) => doc.body.all().filter((n) => n.getAttribute?.("class") === name);
  const field = all("textarea")[0];
  const ui = {
    ...fake,
    doc,
    seen,
    field,
    all,
    byClass,
    log: byClass("log")[0],
    text: () => doc.body.textContent,
    note: () => byClass("note")[0].textContent,
    announced: () => byClass("sr-only")[0].textContent,
    buttons: (label) => all("button").filter((b) => b.textContent === label),
    async press(label) {
      const [found] = ui.buttons(label);
      assert.ok(found, `no button "${label}"`);
      found.click();
      await settle();
    },
    async enter(value, more = {}) {
      if (value !== null) field.value = value;
      let prevented = false;
      field.dispatch("keydown", field, { key: "Enter", preventDefault: () => (prevented = true), ...more });
      await settle();
      return prevented;
    },
    dialog: () => all("dialog").at(-1),
    async say(message, at = fake.sends.length - 1) {
      fake.sends[at].send(message);
      await settle();
    },
    async end(ended = "done", at = fake.sends.length - 1) {
      fake.sends[at].resolve({ ended });
      await settle();
    },
  };
  return ui;
}

const stopShown = (ui) => ui.buttons(tr.chat.stop)[0].getAttribute("hidden") === null;
const approval = (id, more = {}) => ({
  type: "approval",
  id,
  title: "Dosya yazılacak",
  target: "liste.xlsx",
  level: "write",
  details: "A1: 1 -> 2",
  ...more,
});

test("nothing is sent before a folder is chosen", async () => {
  const ui = await setup({ folder: null });
  assert.ok(ui.text().includes(tr.folder.none));
  assert.equal(ui.buttons(tr.chat.send)[0].getAttribute("aria-disabled"), "true");
  await ui.enter("merhaba");
  assert.equal(ui.sends.length, 0);
  assert.equal(ui.note(), tr.chat.needsFolder);
  assert.equal(ui.field.value, "merhaba");

  await ui.press(tr.folder.pick);
  assert.ok(ui.text().includes(FOLDER.display));
  assert.ok(ui.text().includes(tr.folder.scope));
  await ui.enter(null);
  assert.deepEqual(ui.sends.map((s) => s.text), ["merhaba"]);
});

test("Enter sends; Shift, a held key and composing do not", async () => {
  const ui = await setup();
  assert.equal(await ui.enter("a", { shiftKey: true }), false);
  await ui.enter("a", { isComposing: true });
  await ui.enter("a", { repeat: true });
  await ui.enter("   ");
  assert.equal(ui.sends.length, 0);
  assert.equal(await ui.enter("a"), true);
  assert.equal(ui.sends.length, 1);
  assert.equal(ui.field.value, "");
});

test("the field grows with long text", async () => {
  const ui = await setup();
  ui.field.value = "a\n".repeat(30);
  ui.field.dispatch("input");
  assert.equal(ui.field.getAttribute("rows"), "10");
});

test("an example only fills the field", async () => {
  const ui = await setup();
  assert.equal(tr.chat.examples.length, 4);
  await ui.press(tr.chat.examples[1]);
  assert.equal(ui.field.value, tr.chat.examples[1]);
  assert.equal(ui.doc.activeElement, ui.field);
  assert.equal(ui.sends.length, 0);
});

test("a second fast question waits and keeps its text", async () => {
  const ui = await setup();
  await ui.enter("bir");
  await ui.enter("iki");
  assert.equal(ui.sends.length, 1);
  assert.equal(ui.field.value, "iki");
  assert.equal(ui.note(), tr.chat.busy);
});

const permutations = (list) =>
  list.length < 2
    ? [list]
    : list.flatMap((item, i) => permutations(list.toSpliced(i, 1)).map((rest) => [item, ...rest]));

test("a stream in any order ends in a consistent answer", async () => {
  const messages = [
    { type: "reasoning", text: "düşünce" },
    { type: "text", text: "cevap" },
    { type: "tool", id: 1, title: "Dosya okundu", target: "liste.xlsx", state: "started" },
    { type: "tool", id: 1, title: "Dosya okundu", target: "liste.xlsx", state: "done" },
    { type: "quota", remainingTokens: 5 },
  ];
  for (const order of permutations(messages)) {
    const ui = await setup();
    await ui.enter("soru");
    for (const message of order) ui.sends[0].send(message);
    await ui.end();
    const [answer] = ui.byClass("answer");
    assert.equal(answer.childNodes[1].getAttribute("class"), "thinking");
    assert.equal(ui.byClass("tool").length, 1);
    assert.ok(answer.textContent.includes("cevap"));
    assert.ok(answer.textContent.includes("Dosya okundu: liste.xlsx"));
    assert.equal(ui.announced(), tr.chat.announce("cevap"));
    assert.ok(!stopShown(ui));
    assert.equal(ui.seen.answered, 1);
  }
});

test("thinking is one closed line and is filled only when opened", async () => {
  const ui = await setup();
  await ui.enter("soru");
  await ui.say({ type: "reasoning", text: "gizli düşünce" });
  const [box] = ui.all("details").filter((d) => d.getAttribute("class") === "thinking");
  assert.equal(box.open, false);
  assert.ok(!box.textContent.includes("gizli düşünce"));
  box.open = true;
  box.dispatch("toggle");
  assert.ok(box.textContent.includes("gizli düşünce"));
  await ui.say({ type: "reasoning", text: " devamı" });
  assert.ok(box.textContent.includes("gizli düşünce devamı"));
});

test("pieces are not announced one by one and a long answer is shortened", async () => {
  const ui = await setup();
  await ui.enter("soru");
  await ui.say({ type: "text", text: "x".repeat(4000) });
  assert.equal(ui.announced(), tr.chat.working);
  assert.equal(ui.log.getAttribute("aria-live"), null);
  await ui.end();
  assert.ok(ui.announced().length < 1700);
});

test("scrolls along only while the user is at the end", async () => {
  const ui = await setup();
  await ui.enter("soru");
  Object.assign(ui.log, { scrollHeight: 1000, clientHeight: 200, scrollTop: 100 });
  ui.log.dispatch("scroll");
  await ui.say({ type: "text", text: "a" });
  assert.equal(ui.log.scrollTop, 100);
  ui.log.scrollTop = 790;
  ui.log.dispatch("scroll");
  await ui.say({ type: "text", text: "b" });
  assert.equal(ui.log.scrollTop, 1000);
});

test("stop during text ignores late messages and a late failure", async () => {
  const ui = await setup();
  await ui.enter("soru");
  await ui.say({ type: "text", text: "yarım" });
  ui.buttons(tr.chat.stop)[0].focus();
  await ui.press(tr.chat.stop);
  assert.equal(ui.called("chatStop").length, 1);
  assert.equal(ui.doc.activeElement, ui.field);
  assert.equal(ui.announced(), tr.chat.stopped);
  await ui.say({ type: "text", text: " geç kalan" });
  await ui.say(approval(9));
  assert.ok(!ui.text().includes("geç kalan"));
  assert.equal(ui.all("dialog").length, 0);
  ui.sends[0].reject({ code: "unexpected" });
  await settle();
  assert.ok(!ui.text().includes(tr.chat.failed));
});

test("an old run's messages never reach the next answer", async () => {
  const ui = await setup();
  await ui.enter("bir");
  await ui.press(tr.chat.stop);
  await ui.enter("iki");
  await ui.say({ type: "text", text: "eski" }, 0);
  await ui.end("stopped", 0);
  assert.ok(!ui.text().includes("eski"));
  assert.ok(stopShown(ui));
});

test("stop during a tool step marks it as interrupted", async () => {
  const ui = await setup();
  await ui.enter("soru");
  await ui.say({ type: "tool", id: "t", title: "Dosya okunuyor", target: "a.txt", state: "started" });
  await ui.press(tr.chat.stop);
  assert.ok(ui.text().includes(tr.chat.toolStopped(tr.chat.tool("Dosya okunuyor", "a.txt"))));
});

test("a stop that fails says so and can be repeated", async () => {
  const ui = await setup();
  ui.fail.chatStop = "unexpected";
  await ui.enter("soru");
  await ui.press(tr.chat.stop);
  assert.ok(ui.text().includes(tr.chat.stopFailed));
  delete ui.fail.chatStop;
  await ui.press(tr.chat.stopAgain);
  assert.equal(ui.called("chatStop").length, 2);
  assert.ok(!ui.text().includes(tr.chat.stopFailed));
});

test("an approval starts on deny and cannot be allowed by a double click or a held key", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const ui = await setup();
  await ui.enter("soru");
  await ui.say(approval("q1"));
  const dialog = ui.dialog();
  assert.ok(dialog.open);
  assert.equal(ui.doc.activeElement.textContent, tr.approval.deny);
  assert.ok(dialog.textContent.includes("liste.xlsx"));
  assert.ok(dialog.textContent.includes("A1: 1 -> 2"));

  const [allow] = ui.buttons(tr.approval.allow);
  allow.click(); // not armed yet
  t.mock.timers.tick(ARM_DELAY_MS);
  allow.dispatch("click", allow, { detail: 2 });
  let prevented = 0;
  for (const key of ["Enter", " "]) dialog.dispatch("keydown", dialog, { key, repeat: true, preventDefault: () => prevented++ });
  assert.equal(prevented, 2);
  assert.equal(ui.called("approvalAnswer").length, 0);

  allow.dispatch("click", allow, { detail: 0 }); // a fresh key press
  assert.deepEqual(ui.called("approvalAnswer"), [["approvalAnswer", "q1", true]]);
  assert.equal(ui.all("dialog").length, 0);
});

test("deny, escape and closing mean no, one question at a time, for the id on screen", async () => {
  const ui = await setup();
  await ui.enter("soru");
  await ui.say(approval("a", { target: "birinci.txt" }));
  await ui.say(approval("b", { target: "ikinci.txt" }));
  assert.equal(ui.all("dialog").length, 1);
  assert.ok(ui.dialog().textContent.includes("birinci.txt"));
  await ui.press(tr.approval.deny);
  assert.ok(ui.dialog().textContent.includes("ikinci.txt"));
  ui.dialog().close(); // what Escape does
  await settle();
  assert.deepEqual(ui.called("approvalAnswer"), [["approvalAnswer", "a", false], ["approvalAnswer", "b", false]]);
  assert.equal(ui.all("dialog").length, 0);
});

test("deleting and commands are worded more strongly", async () => {
  for (const [level, title, allow, warning] of [
    ["delete", tr.approval.deleteTitle, tr.approval.allowDelete, tr.approval.deleteWarning],
    ["command", tr.approval.commandTitle, tr.approval.allowCommand, tr.approval.commandWarning],
  ]) {
    const ui = await setup();
    await ui.enter("soru");
    await ui.say(approval(1, { level }));
    const text = ui.dialog().textContent;
    assert.ok(text.includes(title) && text.includes(warning));
    assert.equal(ui.buttons(allow).length, 1);
  }
});

test("a 300 line change is shown in full with hidden characters spelled out", async () => {
  const ui = await setup();
  await ui.enter("soru");
  const details = Array.from({ length: 300 }, (_, i) => `satır ${i}`).join("\n") + "\nson\u202Egnp.exe";
  await ui.say(approval(1, { details }));
  const [shown] = ui.byClass("details");
  assert.ok(shown.textContent.includes("satır 299"));
  assert.ok(shown.textContent.includes("son<U+202E>gnp.exe"));
  assert.equal(shown.getAttribute("tabindex"), "0");
});

test("a question that becomes invalid closes and says so, without an answer", async () => {
  for (const invalidate of [
    (ui) => ui.say({ type: "tool", id: 1, title: "Yaz", target: "a", state: "denied" }),
    (ui) => ui.end(),
    (ui) => ui.press(tr.approval.stop),
    (ui) => ui.press(tr.chat.stop),
  ]) {
    const ui = await setup();
    await ui.enter("soru");
    await ui.say(approval(1));
    await invalidate(ui);
    assert.equal(ui.all("dialog").length, 0);
    assert.equal(ui.note(), tr.approval.invalid);
    assert.equal(ui.called("approvalAnswer").length, 0);
  }
});

test("an answer the core no longer knows says the question was not valid", async () => {
  const ui = await setup();
  ui.fail.approvalAnswer = "not_found";
  await ui.enter("soru");
  await ui.say(approval(1));
  await ui.press(tr.approval.deny);
  assert.equal(ui.note(), tr.approval.invalid);
});

test("each error code is shown, keeps the text and can be retried", async () => {
  for (const code of Object.keys(tr.connection.messages)) {
    const ui = await setup();
    ui.fail.chatSend = code;
    await ui.enter("uzun soru");
    assert.ok(ui.text().includes(tr.connection.messages[code]), code);
    assert.equal(ui.field.value, "uzun soru", code);
    assert.equal(ui.byClass("answer").length, 0, code);
    delete ui.fail.chatSend;
    await ui.press(tr.connection.retry);
    assert.deepEqual(ui.sends.map((s) => s.text), ["uzun soru"], code);
    assert.equal(ui.field.value, "", code);
    assert.equal(ui.byClass("question").length, 1, code);
  }
});

test("a failure does not overwrite what was typed meanwhile", async () => {
  const ui = await setup();
  await ui.enter("bir");
  ui.field.value = "yeni yazı";
  ui.sends[0].reject({ code: "offline" });
  await settle();
  assert.equal(ui.field.value, "yeni yazı");
});

test("a dropped file from the folder goes into the message", async () => {
  const ui = await setup();
  ui.field.value = "Şunu oku:";
  ui.drop({ kind: "file", name: "liste.xlsx", inside: true });
  await settle();
  assert.equal(ui.field.value, "Şunu oku: liste.xlsx");
  assert.equal(ui.called("dropAccept").length, 0);
});

test("a dropped folder or outside file asks first", async () => {
  for (const kind of ["folder", "file"]) {
    const ui = await setup({ picked: { name: "Yeni", display: "Yeni" } });
    ui.drop({ kind, name: "x", inside: false });
    await settle();
    await ui.press(tr.folder.keep);
    assert.equal(ui.called("dropAccept").length, 0);
    ui.drop({ kind, name: "x", inside: false });
    await settle();
    assert.equal(ui.doc.activeElement.textContent, tr.folder.keep);
    await ui.press(tr.folder.use);
    assert.equal(ui.called("dropAccept").length, 1);
    assert.ok(ui.text().includes(tr.folder.changed("Yeni")));
    assert.equal(ui.field.value, kind === "file" ? "x" : "");
  }
});

test("a newer drop replaces the question; drops wait during an answer", async () => {
  const ui = await setup();
  ui.drop({ kind: "folder", name: "eski", inside: false });
  ui.drop({ kind: "folder", name: "yeni", inside: false });
  await settle();
  assert.equal(ui.all("dialog").length, 1);
  assert.ok(ui.dialog().textContent.includes("yeni"));
  await ui.press(tr.folder.keep);

  await ui.enter("soru");
  ui.drop({ kind: "folder", name: "x", inside: false });
  await settle();
  assert.equal(ui.all("dialog").length, 0);
  assert.equal(ui.note(), tr.folder.busy);
  await ui.press(tr.folder.changeShort);
  assert.equal(ui.called("folderPick").length, 0);

  await ui.say(approval(1));
  ui.drop({ kind: "file", name: "y", inside: true });
  await settle();
  assert.equal(ui.field.value, "");
});

test("undo names the file, runs once and reports what was undone", async () => {
  const ui = await setup();
  await ui.enter("soru");
  ui.fake.undoable = "liste.xlsx";
  await ui.end();
  assert.ok(ui.text().includes(tr.chat.changed("liste.xlsx")));
  const [undo] = ui.buttons(tr.chat.undo);
  undo.click();
  undo.click();
  await settle();
  assert.equal(ui.called("undo").length, 1);
  assert.equal(ui.note(), tr.chat.undone("liste.xlsx"));
  assert.equal(ui.byClass("undo")[0].getAttribute("hidden"), "");
});

test("undo is not offered while an answer is written, and is after a stop", async () => {
  const ui = await setup({ undoable: "a.txt" });
  await ui.press(tr.folder.changeShort);
  assert.equal(ui.buttons(tr.chat.undo).length, 1);
  await ui.enter("soru");
  assert.equal(ui.byClass("undo")[0].getAttribute("hidden"), "");
  await ui.press(tr.chat.stop);
  assert.equal(ui.byClass("undo")[0].getAttribute("hidden"), null);
});

test("markup from any source stays text", async () => {
  const ui = await setup({ folder: { name: EVIL, display: EVIL } });
  await ui.enter(EVIL);
  await ui.say({ type: "text", text: EVIL });
  await ui.say({ type: "tool", id: 1, title: EVIL, target: EVIL, state: "done" });
  await ui.say(approval(2, { title: EVIL, target: EVIL, details: EVIL }));
  await ui.press(tr.approval.deny);
  await ui.end();
  ui.drop({ kind: "folder", name: EVIL, inside: false });
  await settle();
  assert.equal(ui.all("img").length + ui.all("script").length, 0);
  assert.ok(ui.dialog().textContent.includes(EVIL));
});

test("a link in an answer opens only after it is confirmed", async () => {
  const ui = await setup();
  await ui.enter("soru");
  await ui.say({ type: "text", text: "[site](https://ornek.test/a)" });
  await ui.end();
  const link = ui.log.all().find((n) => n.getAttribute?.("data-href"));
  link.click();
  await settle();
  assert.equal(ui.called("linkOpen").length, 0);
  await ui.press(tr.link.open);
  assert.deepEqual(ui.called("linkOpen"), [["linkOpen", "https://ornek.test/a"]]);
});

test("a notice of the core is shown with the answer", async () => {
  const ui = await setup();
  await ui.enter("Listeyi düzenle");
  await ui.say({ type: "notice", text: "Sohbet kaydedilemedi: disk dolu." });
  await ui.end();
  assert.ok(ui.log.textContent.includes("Sohbet kaydedilemedi"));
});

test("a stop tells what could not be saved", async () => {
  const ui = await setup({ stopNotice: "Sohbet kaydedilemedi: disk dolu." });
  await ui.enter("Listeyi düzenle");
  await ui.press(tr.chat.stop);
  assert.equal(ui.note(), "Sohbet kaydedilemedi: disk dolu.");
});

test("a new chat empties the page and asks the core", async () => {
  const ui = await setup();
  await ui.enter("Listeyi düzenle");
  await ui.end();
  await ui.press(tr.chat.newChat);
  assert.equal(ui.called("chatNew").length, 1);
  assert.ok(!ui.log.textContent.includes("Listeyi düzenle"));
});

const chip = (ui) => ({
  list: ui.all("select")[0],
  name: () => ui.byClass("model-name")[0].textContent,
  async pick(id) {
    const [list] = ui.all("select");
    list.value = id;
    list.dispatch("change");
    await settle();
  },
});

test("the model chip shows the choice and saves a new one", async () => {
  const long = `uzun-${"x".repeat(200)}`;
  const ui = await setup({ models: [{ id: "a" }, { id: long }, { id: EVIL }] });
  const model = chip(ui);
  assert.equal(model.name(), tr.model.automatic);
  assert.equal(model.list.getAttribute("aria-label"), tr.model.label);
  const options = () => model.list.childNodes;
  assert.deepEqual(
    options().map((o) => o.getAttribute("value")),
    ["", "a", long, EVIL],
  );
  assert.equal(options()[0].textContent, tr.model.recommended);
  assert.ok(options()[2].textContent.endsWith("…") && options()[2].textContent.length < 70);
  assert.equal(options()[2].getAttribute("title"), long);
  assert.equal(ui.all("img").length + ui.all("script").length, 0);

  await model.pick("a");
  assert.equal(model.name(), "a");
  assert.equal(ui.note(), "");
  // Also while an answer is being written; it counts from the next message.
  await ui.enter("merhaba");
  await model.pick("");
  assert.equal(ui.note(), tr.model.fromNext);
  assert.deepEqual(ui.called("modelSet"), [["modelSet", "a"], ["modelSet", null]]);
});

test("a saved model that left the list is given up with one sentence", async () => {
  const ui = await setup({ chosen: "eski", models: [{ id: "a" }] });
  assert.equal(chip(ui).name(), tr.model.automatic);
  assert.equal(ui.note(), tr.model.gone);
  assert.deepEqual(ui.called("modelSet"), [["modelSet", null]]);
});

test("without the list the saved model is shown with a retry and sending works", async () => {
  const ui = await setup({ chosen: "a", models: [] });
  assert.equal(chip(ui).name(), "a");
  assert.equal(ui.called("modelSet").length, 0);
  const [retry] = ui.buttons(tr.model.retry);
  assert.equal(retry.getAttribute("hidden"), null);
  await ui.enter("merhaba");
  assert.equal(ui.sends.length, 1);
  ui.fake.models = [{ id: "a" }];
  await ui.press(tr.model.retry);
  assert.equal(retry.getAttribute("hidden"), "");
});

test("a model that is refused updates the chip and nothing is sent again", async () => {
  const ui = await setup({ chosen: "a", models: [{ id: "a" }, { id: "b" }] });
  await ui.enter("merhaba");
  ui.fake.chosen = null;
  await ui.say({ type: "modelReset", text: tr.model.gone });
  assert.ok(ui.text().includes(tr.model.gone));
  assert.equal(chip(ui).name(), tr.model.automatic);

  ui.fake.chosen = "b";
  ui.sends[0].reject({ code: "model_gone", message: "x" });
  await settle();
  assert.ok(ui.text().includes(tr.connection.messages.model_gone));
  assert.equal(chip(ui).name(), "b");
  assert.equal(ui.sends.length, 1);
});

test("another provider's model is shown and cannot be changed here", async () => {
  const ui = await setup({
    openMode: { available: true, locked: false, provider: true },
    provider: { model: "model-bir" },
  });
  assert.equal(chip(ui).name(), "model-bir");
  assert.equal(ui.all("select").length, 0);
  assert.equal(ui.called("modelChoice").length, 0);
});
