import assert from "node:assert/strict";
import { test } from "node:test";
import { createChat } from "../src/chat/chat.ts";
import { tr } from "../src/i18n/tr.ts";
import { open } from "./app.mjs";
import { fakeDocument, settle } from "./dom.mjs";
import { fakeBridge } from "./fake-bridge.mjs";

const text = tr.history;
const FOLDER = { name: "Belgeler", display: "Belgelerim/Belgeler" };
const ON = { enabled: true, locked: false, explanation: "Geçmiş açık." };
// Just after midnight, in this computer's time.
const NOW = new Date(2030, 2, 10, 0, 30).getTime();
const at = (day, hour) => new Date(2030, 2, day, hour, 0).getTime();
const chat = (id, title = `Sohbet ${id}`, updated = NOW) => ({ id, title, folder: null, updated });
const CHATS = [chat("a", "Birinci"), chat("b", "İkinci dilekçe")];

async function setup(state = {}, prepare) {
  const fake = fakeBridge({ folder: FOLDER, history: ON, chats: CHATS, ...state });
  prepare?.(fake);
  const doc = fakeDocument();
  const made = createChat(doc, {
    bridge: fake.bridge,
    onAnswered() {},
    onChangeKey() {},
    onReadTerms() {},
    frame: (run) => run(),
    now: () => NOW,
  });
  for (const node of [...made.sidebar, made.element]) doc.body.appendChild(node);
  await settle();
  const all = (tag) => doc.body.find(tag);
  const byClass = (name) => doc.body.all().filter((n) => n.getAttribute?.("class") === name);
  const ui = {
    ...fake,
    doc,
    made,
    all,
    byClass,
    field: all("textarea")[0],
    panel: byClass("history")[0],
    log: byClass("log")[0],
    note: () => byClass("note")[0].textContent,
    titles: () => byClass("history-open").map((b) => b.textContent),
    row: (title) => byClass("history-open").find((b) => b.textContent === title),
    button: (label) => all("button").find((b) => b.textContent === label),
    async press(label) {
      const found = ui.button(label);
      assert.ok(found, `no button "${label}"`);
      found.click();
      await settle();
    },
    async click(node) {
      node.click();
      await settle();
    },
    remove: (title) => ui.click(byClass("history-remove").find((b) => b.getAttribute("aria-label") === text.removeNamed(title))),
    async ask(question) {
      ui.field.value = question;
      ui.field.dispatch("keydown", ui.field, { key: "Enter", preventDefault() {} });
      await settle();
    },
    async answered(current) {
      fake.fake.current = current;
      fake.sends.at(-1).resolve({ ended: "done" });
      await settle();
    },
    dialog: () => all("dialog")[0],
  };
  return ui;
}

test("off: one line, and saving starts only after the explanation", async () => {
  const ui = await setup({ history: { enabled: false, locked: false, explanation: "Kapalı." } });
  assert.ok(ui.panel.textContent.includes(text.off));
  assert.equal(ui.called("chatList").length, 0);
  await ui.press(text.turnOn);
  for (const line of text.turnOnText) assert.ok(ui.dialog().textContent.includes(line), line);
  assert.equal(ui.doc.activeElement.textContent, tr.cancel);
  await ui.press(tr.cancel);
  assert.equal(ui.called("settingsSet").length, 0);
  await ui.press(text.turnOn);
  await ui.press(text.turnOnConfirm);
  assert.deepEqual(ui.called("settingsSet"), [["settingsSet", { history: true }]]);
  assert.deepEqual(ui.titles(), ["Birinci", "İkinci dilekçe"]);
});

test("locked: only the explanation, and nothing is listed", async () => {
  const ui = await setup({ history: { enabled: false, locked: true, explanation: "Yöneticin kapattı." } });
  assert.ok(ui.panel.textContent.includes("Yöneticin kapattı."));
  assert.equal(ui.panel.find("button").length, 0);
  assert.equal(ui.called("chatList").length, 0);
});

test("empty says so", async () => {
  const ui = await setup({ chats: [] });
  assert.ok(ui.panel.textContent.includes(text.empty));
});

test("conversations are grouped by calendar day, also across midnight", async () => {
  const chats = [
    chat("1", "şimdi", NOW),
    chat("2", "ileri saat", NOW + 3_600_000),
    chat("3", "bir saat önce", at(9, 23)),
    chat("4", "altı gün", at(4, 0)),
    chat("5", "yedi gün", at(3, 23)),
  ];
  const ui = await setup({ chats });
  const found = ui.panel.find("h3").map((h) => [h.textContent, h.parentNode.find("button").filter((b) => b.getAttribute("class") === "history-open").map((b) => b.textContent)]);
  assert.deepEqual(found, [
    [text.groups.today, ["şimdi", "ileri saat"]],
    [text.groups.yesterday, ["bir saat önce"]],
    [text.groups.week, ["altı gün"]],
    [text.groups.older, ["yedi gün"]],
  ]);
});

test("search appears above ten and filters titles with Turkish letters", async () => {
  const few = await setup({ chats: Array.from({ length: 10 }, (_, i) => chat(`c${i}`)) });
  const field = (ui) => ui.panel.find("input")[0];
  assert.equal(field(few).getAttribute("hidden"), "");

  const chats = [...Array.from({ length: 10 }, (_, i) => chat(`c${i}`)), chat("x", "İzin dilekçesi", at(9, 12))];
  const ui = await setup({ chats });
  assert.equal(field(ui).getAttribute("hidden"), null);
  const visible = () => ui.byClass("history-open").filter((b) => b.parentNode.getAttribute("hidden") === null).map((b) => b.textContent);
  field(ui).value = "izin";
  field(ui).dispatch("input");
  assert.deepEqual(visible(), ["İzin dilekçesi"]);
  const [today, yesterday] = ui.panel.find("h3").map((h) => h.parentNode);
  assert.equal(today.getAttribute("hidden"), "");
  assert.equal(yesterday.getAttribute("hidden"), null);
  field(ui).value = "yok böyle";
  field(ui).dispatch("input");
  assert.ok(ui.panel.textContent.includes(text.noMatch));
  field(ui).value = "";
  field(ui).dispatch("input");
  assert.equal(visible().length, 11);
});

test("opening shows the saved turns as text and marks the row", async () => {
  const EVIL = "<img src=x onerror=alert(1)>";
  const turns = [{ role: "user", text: EVIL }, { role: "assistant", text: "tamam" }];
  const ui = await setup({ opened: { turns, otherFolder: "Eski\u202Eklasör", oldFormat: true } });
  await ui.click(ui.row("Birinci"));
  assert.deepEqual(ui.called("chatOpen"), [["chatOpen", "a"]]);
  assert.equal(ui.dialog(), undefined);
  assert.ok(ui.log.textContent.includes(EVIL) && ui.log.textContent.includes("tamam"));
  assert.equal(ui.all("img").length, 0);
  assert.ok(ui.doc.body.textContent.includes(text.otherFolder("Eski<U+202E>klasör")));
  assert.ok(ui.doc.body.textContent.includes(text.hideList));
  assert.equal(ui.row("Birinci").getAttribute("aria-current"), "true");
  assert.equal(ui.row("İkinci dilekçe").getAttribute("aria-current"), null);

  // From a saved one to another nothing is lost, so nothing is asked.
  ui.fake.opened = { turns: [], otherFolder: null, oldFormat: false };
  await ui.click(ui.row("İkinci dilekçe"));
  assert.equal(ui.dialog(), undefined);
  assert.ok(!ui.doc.body.textContent.includes(text.hideList));
});

test("opening while an answer is written waits", async () => {
  const ui = await setup();
  await ui.ask("soru");
  await ui.click(ui.row("Birinci"));
  assert.equal(ui.note(), tr.chat.busy);
  await ui.remove("Birinci");
  assert.equal(ui.dialog(), undefined);
  assert.equal(ui.called("chatOpen").length + ui.called("chatDelete").length, 0);
});

test("a conversation that is not saved is replaced only after a question", async () => {
  const ui = await setup();
  await ui.ask("saklanmayan soru");
  await ui.answered(null);
  await ui.click(ui.row("Birinci"));
  assert.ok(ui.dialog().textContent.includes(text.replace));
  await ui.press(tr.cancel);
  assert.equal(ui.called("chatOpen").length, 0);
  assert.ok(ui.log.textContent.includes("saklanmayan soru"));
  await ui.click(ui.row("Birinci"));
  await ui.press(text.replaceConfirm);
  assert.equal(ui.called("chatOpen").length, 1);
});

test("a new chat never asks, and the list is read after each answer", async () => {
  const ui = await setup({ chats: [] });
  await ui.ask("soru");
  ui.fake.chats = [chat("n", "soru")];
  await ui.answered("n");
  assert.deepEqual(ui.titles(), ["soru"]);
  await ui.press(tr.chat.newChat);
  assert.equal(ui.dialog(), undefined);
  assert.equal(ui.called("chatNew").length, 1);
});

test("deleting asks first; deleting the open one empties the page", async () => {
  const ui = await setup();
  await ui.click(ui.row("Birinci"));
  await ui.ask("devam");
  await ui.answered("a");
  await ui.remove("Birinci");
  await ui.press(tr.cancel);
  assert.equal(ui.called("chatDelete").length, 0);
  await ui.remove("İkinci dilekçe");
  await ui.press(text.removeConfirm);
  assert.ok(ui.log.textContent.includes("devam"));
  await ui.remove("Birinci");
  await ui.press(text.removeConfirm);
  assert.ok(!ui.log.textContent.includes("devam"));
  assert.equal(ui.called("chatNew").length, 0);
  assert.equal(ui.note(), text.removed);
  assert.ok(ui.panel.textContent.includes(text.empty));
});

test("unreadable ones are counted and hidden characters are spelled", async () => {
  const ui = await setup({ unreadable: 2, chats: [chat("h", "a\u202Eb <b>x</b>"), chat("e", "")] });
  assert.ok(ui.panel.textContent.includes(text.unreadable(2)));
  assert.deepEqual(ui.titles(), ["a<U+202E>b <b>x</b>", text.unnamed]);
  assert.equal(ui.row("a<U+202E>b <b>x</b>").getAttribute("title"), "a<U+202E>b <b>x</b>");
  assert.equal(ui.all("b").length, 0);
});

test("500 conversations are all listed", async () => {
  const ui = await setup({ chats: Array.from({ length: 500 }, (_, i) => chat(`c${i}`)) });
  assert.equal(ui.byClass("history-open").length, 500);
});

test("a failing list says so without the raw error and can be read again", async () => {
  const ui = await setup({}, (fake) => (fake.fail.chatList = "unexpected"));
  assert.ok(ui.panel.textContent.includes(tr.connection.messages.unexpected));
  assert.ok(!ui.panel.textContent.includes("ham ayrıntı"));
  delete ui.fail.chatList;
  await ui.press(tr.settings.retry);
  assert.equal(ui.titles().length, 2);
});

test("a slow list says it is coming, and a late older answer changes nothing", async () => {
  const answers = [];
  const ui = await setup({}, (fake) => (fake.bridge.chatList = () => new Promise((resolve) => answers.push(resolve))));
  assert.ok(ui.panel.textContent.includes(tr.settings.loading));
  void ui.made.refresh();
  await settle();
  answers[1]({ chats: [chat("new", "yeni")], current: null, unreadable: 0 });
  await settle();
  answers[0]({ chats: [chat("old", "eski")], current: null, unreadable: 0 });
  await settle();
  assert.deepEqual(ui.titles(), ["yeni"]);
});

test("an opened conversation that arrives after the page moved on is dropped", async () => {
  const ui = await setup();
  let finish;
  ui.bridge.chatOpen = () => new Promise((resolve) => (finish = resolve));
  await ui.click(ui.row("Birinci"));
  await ui.ask("bu arada");
  assert.equal(ui.sends.length, 0);
  ui.made.reset(); // who answers changed
  finish({ turns: [{ role: "user", text: "eski konuşma" }], otherFolder: null, oldFormat: false });
  await settle();
  assert.ok(!ui.log.textContent.includes("eski konuşma"));
});

test("another folder drops a conversation that is still opening, also on an empty page", async () => {
  const ui = await setup({ picked: { name: "Diger", display: "Belgelerim/Diger" } });
  let finish;
  ui.bridge.chatOpen = () => new Promise((resolve) => (finish = resolve));
  await ui.click(ui.row("Birinci"));
  await ui.click(ui.all("button").find((b) => b.getAttribute("aria-label") === tr.folder.change));
  finish({ turns: [{ role: "user", text: "eski konuşma" }], otherFolder: null, oldFormat: false });
  await settle();
  assert.ok(!ui.log.textContent.includes("eski konuşma"));
});

test("retry waits while a saved conversation is opening", async () => {
  const ui = await setup();
  ui.fail.chatSend = "offline";
  await ui.ask("soru");
  delete ui.fail.chatSend;
  ui.bridge.chatOpen = () => new Promise(() => {});
  await ui.click(ui.row("Birinci"));
  await ui.press(text.replaceConfirm);
  await ui.press(tr.connection.retry);
  assert.equal(ui.sends.length, 0);
});

test("settings: the switch keeps what was saved and offers to delete it", async () => {
  const app = await open({ signedIn: true, accepted: true, history: ON, chats: CHATS });
  await app.press(tr.settings.open);
  await app.press(tr.settings.sections.privacy[0]);
  assert.ok(app.button(text.forgetAll));
  const box = app.root.find("input").filter((i) => i.getAttribute("type") === "checkbox")[1];
  box.checked = false;
  box.dispatch("change");
  await settle();
  assert.deepEqual(app.called("settingsSet"), [["settingsSet", { history: false }]]);
  assert.equal(app.called("chatForget").length, 0);
  assert.ok(app.text().includes(text.stillThere));
  await app.press(text.forgetToo);
  app.doc.body.find("button").find((b) => b.textContent === text.removeConfirm).click();
  await settle();
  assert.equal(app.called("chatForget").length, 1);
  assert.ok(app.text().includes(text.forgotten));

  await app.press(tr.back);
  await app.press(tr.back);
  assert.ok(app.text().includes(text.off), "the sidebar reads the switch again");
});

test("switching history on in the sidebar is what the settings show", async () => {
  const app = await open({ signedIn: true, accepted: true });
  await app.press(text.turnOn);
  app.doc.body.find("button").find((b) => b.textContent === text.turnOnConfirm).click();
  await settle();
  await app.press(tr.settings.open);
  await app.press(tr.settings.sections.privacy[0]);
  assert.equal(app.root.find("input").filter((i) => i.getAttribute("type") === "checkbox")[1].checked, true);
});
