import assert from "node:assert/strict";
import { test } from "node:test";
import { createModeControl } from "../src/components/mode-badge.ts";
import { createScreenIndicator } from "../src/components/screen-indicator.ts";
import { createScreens } from "../src/components/screens.ts";
import { tr } from "../src/i18n/tr.ts";
import { openSettings } from "../src/settings/index.ts";
import { open } from "./app.mjs";
import { settle } from "./dom.mjs";

const s = tr.settings;
const titles = Object.fromEntries(Object.entries(s.sections).map(([name, [label]]) => [name, label]));

async function settings(state, prepare) {
  const app = await open({ signedIn: true, accepted: true, ...state }, prepare);
  const show = createScreens(app.root);
  show([]);
  app.seen = { back: [], changeKey: 0, signedOut: 0 };
  openSettings(app.doc, {
    bridge: app.bridge,
    status: {
      signedIn: true,
      mode: "secure",
      openMode: app.fake.openMode,
      masking: app.fake.masking,
      memory: app.fake.memory,
      history: app.fake.history,
      policyProblem: null,
    },
    mode: createModeControl(app.doc, app.bridge),
    screen: createScreenIndicator(app.doc, app.bridge),
    show,
    onBack: (status) => app.seen.back.push(status),
    onChangeKey: () => app.seen.changeKey++,
    onSignedOut: () => app.seen.signedOut++,
  });
  await settle();
  return app;
}

async function section(name, state, prepare) {
  const app = await settings(state, prepare);
  await app.press(titles[name]);
  return app;
}

/** Presses a button of the open dialog. */
async function answer(app, label) {
  app.doc.body.find("button").find((b) => b.textContent === label).click();
  await settle();
}
const dialog = (app) => app.doc.body.find("dialog")[0];
const labelled = (app, label) => app.root.find("button").find((b) => b.getAttribute("aria-label") === label);
const focused = (app) => app.doc.activeElement;
async function press(app, element) {
  element.click();
  await settle();
}
async function toggle(app, on) {
  const box = app.box();
  box.checked = on;
  box.dispatch("change");
  await settle();
}
async function type(app, input, value, key = "Enter") {
  input.value = value;
  input.dispatch("keydown", input, { key });
  await settle();
}

const record = (id, section, sectionTitle, text) => ({ id, section, sectionTitle, text, modified: 1_700_000_000_000 });
const records = [
  record("a".repeat(16), "about_me", "Hakkımda", "Öğretmenim."),
  record("b".repeat(16), "rules", "Kurallar", "Yazılar kısa olsun."),
];
const HOSTILE = '<img src=x onerror=alert(1)><script>x</script> "&\u202Egizli';

test("the menu has one entry per section and every section goes back to it", async () => {
  const app = await settings();
  assert.equal(app.heading(), s.title);
  for (const label of Object.values(titles)) {
    await app.press(label);
    assert.equal(focused(app), app.root.querySelector("h1"), label);
    assert.ok(app.button(tr.back));
    await app.press(tr.back);
    assert.equal(app.heading(), s.title);
  }
  await app.press(tr.back);
  assert.equal(app.seen.back.length, 1);
  assert.equal(app.seen.back[0].signedIn, true);
});

test("turning masking off asks first and says what will be sent", async () => {
  const app = await section("privacy");
  assert.equal(app.box().checked, true);
  await toggle(app, false);
  assert.equal(app.box().checked, true, "the box waits for the answer");
  assert.ok(dialog(app).textContent.includes(s.privacy.offBody[0]));
  await answer(app, tr.cancel);
  assert.equal(app.called("settingsSet").length, 0);
  await toggle(app, false);
  await answer(app, s.privacy.offConfirm);
  assert.deepEqual(app.called("settingsSet"), [["settingsSet", { masking: false }]]);
  assert.equal(app.box().checked, false);
  assert.ok(app.text().includes(s.privacy.inactive));
  await toggle(app, true);
  assert.equal(dialog(app), undefined, "turning it on needs no confirmation");
  assert.ok(!app.text().includes(s.privacy.inactive));
});

test("a locked switch says why and does not move", async () => {
  const explanation = "Maskeleme yöneticin tarafından açık tutuluyor.";
  const app = await section("privacy", { masking: { enabled: true, locked: true, explanation } });
  assert.equal(app.box().getAttribute("disabled"), "");
  assert.ok(app.text().includes(explanation));
  assert.ok(app.text().includes(s.locked));
  await toggle(app, false);
  assert.equal(app.box().checked, true);
  assert.equal(app.called("settingsSet").length, 0);
});

test("a refused change keeps the old position and shows the core's words", async () => {
  const app = await section("memory", {}, (fake) => {
    fake.bridge.settingsSet = () => Promise.reject({ code: "locked", message: "Yönetici kapattı." });
  });
  await toggle(app, true);
  assert.equal(app.box().checked, false);
  assert.ok(app.text().includes("Yönetici kapattı."));
});

test("the limits of masking are stated next to the switch", async () => {
  const app = await section("privacy");
  for (const line of [s.privacy.limits, s.privacy.remedy, s.privacy.listKept]) assert.ok(app.text().includes(line), line);
});

test("words are hidden, offered one by one, and removed", async () => {
  const app = await section("privacy", { notHiddenAlone: ["Ayşe", "Yılmaz"] });
  assert.ok(app.text().includes(s.privacy.empty));
  const input = () => app.root.find("input").find((i) => i.getAttribute("type") === "text");
  await type(app, input(), "   ");
  assert.ok(app.text().includes(s.privacy.addEmpty));
  assert.equal(app.called("hideAdd").length, 0);
  await type(app, input(), "Ayşe Yılmaz");
  assert.equal(input().value, "");
  assert.equal(focused(app), input());
  assert.ok(app.text().includes(s.privacy.added));
  app.fake.notHiddenAlone = [];
  await app.press(s.privacy.addAlone("Ayşe"));
  assert.deepEqual(app.fake.hidden, ["Ayşe Yılmaz", "Ayşe"]);
  assert.equal(app.button(s.privacy.addAlone("Ayşe")), undefined);
  assert.ok(app.button(s.privacy.addAlone("Yılmaz")));
  await app.press(s.privacy.addAlone("Yılmaz"));
  assert.ok(!app.text().includes(s.privacy.alone));
  await press(app, labelled(app, s.privacy.removeNamed("Ayşe")));
  assert.deepEqual(app.fake.hidden, ["Ayşe Yılmaz", "Yılmaz"]);
});

test("a refused word is explained at the field and the typing is kept", async () => {
  const app = await section("privacy", {}, (fake) => {
    fake.bridge.hideAdd = () => Promise.reject({ code: "refused", message: "Bu çok kısa." });
  });
  const input = app.root.find("input").find((i) => i.getAttribute("type") === "text");
  await type(app, input, "a");
  assert.ok(app.text().includes("Bu çok kısa."));
  assert.equal(input.getAttribute("aria-invalid"), "true");
  assert.equal(input.value, "a");
});

test("hidden words are never stored by the page", async () => {
  const written = [];
  const spy = new Proxy({}, { get: (_, key) => (...args) => written.push([key, ...args]) });
  for (const name of ["localStorage", "sessionStorage", "indexedDB"]) {
    Object.defineProperty(globalThis, name, { value: spy, configurable: true });
  }
  try {
    const app = await section("privacy");
    const input = app.root.find("input").find((i) => i.getAttribute("type") === "text");
    await type(app, input, "Gizliad Soyad");
    assert.equal(input.getAttribute("autocomplete"), "off");
    assert.deepEqual(written, []);
    assert.equal(app.doc.cookie, undefined);
  } finally {
    for (const name of ["localStorage", "sessionStorage", "indexedDB"]) delete globalThis[name];
  }
});

test("every note is listed under its section with the warning and the switch", async () => {
  const app = await section("memory", { records });
  assert.deepEqual(
    app.root.find("h3").map((h) => h.textContent),
    ["Hakkımda", "Kurallar"],
  );
  for (const text of ["Öğretmenim.", "Yazılar kısa olsun.", s.memory.warning, s.memory.stored, s.switchOff]) {
    assert.ok(app.text().includes(text), text);
  }
  assert.equal(app.box().checked, false);
  await toggle(app, true);
  assert.deepEqual(app.called("settingsSet"), [["settingsSet", { memory: true }]]);
  assert.ok(app.text().includes(s.switchOn));
});

test("an empty memory says so and can still be cleared", async () => {
  const app = await section("memory");
  assert.ok(app.text().includes(s.memory.empty));
  assert.ok(app.button(s.memory.clear));
});

test("a note is edited in place, a refusal stays at the field and Escape leaves", async () => {
  const app = await section("memory", { records });
  const edit = () => labelled(app, s.memory.editNamed("Öğretmenim."));
  await press(app, edit());
  const box = () => app.root.querySelector("textarea");
  assert.equal(focused(app), box());
  box().value = "değişti";
  box().dispatch("keydown", box(), { key: "Escape" });
  assert.equal(box(), null);
  assert.equal(focused(app), edit());

  await press(app, edit());
  app.fail.memoryReplace = "refused";
  box().value = "   ";
  await app.press(s.memory.save);
  assert.ok(box(), "the editor stays");
  assert.equal(box().getAttribute("aria-invalid"), "true");
  assert.ok(app.text().includes("ham ayrıntı"), "the core's words are shown");

  delete app.fail.memoryReplace;
  box().value = "Müdür yardımcısıyım.";
  await app.press(s.memory.save);
  assert.ok(app.text().includes("Müdür yardımcısıyım."));
  assert.ok(app.text().includes(s.memory.saved));
  assert.equal(box(), null);
});

test("saving an unchanged note sends nothing, hidden characters included", async () => {
  const app = await section("memory", { records: [record("c".repeat(16), "notes", "Serbest notlar", HOSTILE)] });
  await press(app, app.root.find("button").find((b) => b.textContent === s.memory.edit));
  await app.press(s.memory.save);
  assert.equal(app.called("memoryReplace").length, 0);
});

test("deleting one note and all notes both need a yes", async () => {
  const app = await section("memory", { records });
  const remove = () => labelled(app, s.memory.removeNamed("Öğretmenim."));
  await press(app, remove());
  await answer(app, tr.cancel);
  assert.equal(app.called("memoryDelete").length, 0);
  await press(app, remove());
  await answer(app, s.memory.deleteConfirm);
  assert.deepEqual(app.called("memoryDelete"), [["memoryDelete", "a".repeat(16)]]);
  assert.ok(!app.text().includes("Öğretmenim."));
  assert.equal(focused(app).textContent, s.memory.listTitle);
  await app.press(s.memory.clear);
  await answer(app, tr.cancel);
  assert.equal(app.called("memoryClear").length, 0);
  await app.press(s.memory.clear);
  await answer(app, s.memory.clearConfirm);
  assert.equal(app.called("memoryClear").length, 1);
  assert.ok(app.text().includes(s.memory.empty));
});

test("unreadable memory can still be deleted as a whole", async () => {
  const app = await section("memory", {}, (fake) => {
    fake.bridge.memoryList = () => Promise.reject({ code: "key_store", message: "Anahtar yok." });
  });
  assert.ok(app.text().includes("Anahtar yok."));
  assert.ok(app.button(s.retry));
  await app.press(s.memory.clear);
  await answer(app, s.memory.clearConfirm);
  assert.equal(app.called("memoryClear").length, 1);
});

test("two hundred long notes are all shown with their own buttons", async () => {
  const many = Array.from({ length: 200 }, (_, i) =>
    record(i.toString(16).padStart(16, "0"), "notes", "Serbest notlar", `${i} ${"uzun ".repeat(60)}`),
  );
  const app = await section("memory", { records: many });
  assert.equal(app.root.find("button").filter((b) => b.textContent === s.memory.edit).length, 200);
});

test("hostile text from the core stays text", async () => {
  const app = await section("memory", { records: [record("c".repeat(16), "notes", "Serbest notlar", HOSTILE)] });
  assert.equal(app.root.find("img").length + app.root.find("script").length, 0);
  assert.ok(app.text().includes("<U+202E>gizli"));
  assert.ok(!app.text().includes("\u202E"));
});

const skills = [
  { name: "dilekce", description: "Dilekçe yazar.", source: "builtIn", ignoredFields: [] },
  { name: "benim", description: HOSTILE, source: "user", ignoredFields: ["allowed-tools"] },
];
const preview = { name: "yeni", description: "Yeni iş.", body: `Satır 1\r\n${HOSTILE}`, ignoredFields: ["model"], exists: true };

test("skills are listed with their source and only the user's can be removed", async () => {
  const app = await section("skills", { skills, problems: ["bozuk: SKILL.md okunamadı."] });
  for (const text of ["dilekce", "benim", s.skills.builtIn, s.skills.user, "bozuk: SKILL.md okunamadı.", s.skills.ignored("allowed-tools")]) {
    assert.ok(app.text().includes(text), text);
  }
  assert.equal(labelled(app, s.skills.removeNamed("dilekce")), undefined);
  assert.equal(app.root.find("button").filter((b) => b.textContent === s.skills.remove).length, 1);
  await press(app, labelled(app, s.skills.removeNamed("benim")));
  await answer(app, tr.cancel);
  assert.equal(app.called("skillRemove").length, 0);
  await press(app, labelled(app, s.skills.removeNamed("benim")));
  await answer(app, s.skills.removeConfirm);
  assert.deepEqual(app.called("skillRemove"), [["skillRemove", "benim"]]);
  assert.ok(app.text().includes(s.skills.removed));
  assert.equal(app.root.find("img").length, 0);
});

test("adding shows the whole text and the warning before the button that adds", async () => {
  const app = await section("skills", { preview });
  await app.press(s.skills.pick);
  assert.equal(app.called("skillAdd").length, 0);
  assert.equal(focused(app).textContent, s.skills.preview);
  for (const text of [s.skills.trust, "Satır 1\n<img", "<U+202E>gizli", s.skills.ignored("model"), s.skills.exists]) {
    assert.ok(app.text().includes(text), text);
  }
  assert.equal(app.root.find("img").length, 0);
  const all = app.root.all();
  assert.ok(all.findIndex((n) => n.data === s.skills.trust) < all.indexOf(app.button(s.skills.add)));
  await app.press(tr.cancel);
  assert.ok(!app.text().includes(s.skills.trust));
  assert.equal(focused(app), app.button(s.skills.pick));
  await app.press(s.skills.pick);
  await app.press(s.skills.add);
  assert.deepEqual(app.called("skillAdd"), [["skillAdd", "yeni"]]);
  assert.ok(app.text().includes(s.skills.added));
  assert.ok(app.text().includes("Yeni iş."));
});

test("a cancelled choice shows nothing and a refused file says why", async () => {
  const app = await section("skills");
  await app.press(s.skills.pick);
  assert.ok(!app.text().includes(s.skills.preview));
  app.fail.skillPick = "refused";
  await app.press(s.skills.pick);
  assert.ok(app.text().includes("ham ayrıntı"));
});

test("the key can be replaced, and deleted only after a yes", async () => {
  const app = await section("key");
  assert.ok(app.text().includes(s.key.present));
  await app.press(s.key.change);
  assert.equal(app.seen.changeKey, 1);
  await app.press(s.key.remove);
  await answer(app, tr.cancel);
  assert.equal(app.called("keyDelete").length, 0);
  app.fail.keyDelete = "key_store";
  await app.press(s.key.remove);
  await answer(app, s.key.removeConfirm);
  assert.equal(app.seen.signedOut, 0);
  delete app.fail.keyDelete;
  await app.press(s.key.remove);
  await answer(app, s.key.removeConfirm);
  assert.equal(app.seen.signedOut, 1);
});

test("the support page says the project is unofficial and opens nothing by itself", async () => {
  const app = await section("about", {}, (fake) => (fake.bridge.portalAddress = "https://portal.ornek"));
  for (const text of [tr.unofficial, s.about.unofficial, s.about.how, s.about.version("1.2.3"), ...s.about.places]) {
    assert.ok(app.text().includes(text), text);
  }
  assert.equal(app.called("portalOpen").length, 0);
  await app.press(tr.portal.open);
  await answer(app, tr.link.open);
  assert.equal(app.called("portalOpen").length, 1);
});

test("everything in a section can be reached with the keyboard", async () => {
  const app = await section("privacy", { hidden: ["Ali"] });
  assert.deepEqual(app.tabOrder(), ["checkbox", "text", s.privacy.add, s.privacy.removeNamed("Ali"), "checkbox", tr.history.forgetAll, tr.back]);
  await app.press(tr.back);
  assert.deepEqual(app.tabOrder(), [...Object.values(titles), tr.back]);
});

test("the main screen opens the settings and gets back what they changed", async () => {
  const app = await open({ signedIn: true, accepted: true });
  await app.press(s.open);
  assert.equal(app.heading(), s.title);
  await app.press(titles.memory);
  await toggle(app, true);
  await app.press(tr.back);
  await app.press(tr.back);
  assert.equal(app.heading(), tr.appName);
  await app.press(s.open);
  await app.press(titles.memory);
  assert.equal(app.box().checked, true);
});

test("deleting the key from the settings starts the setup again", async () => {
  const app = await open({ signedIn: true, accepted: true });
  await app.press(s.open);
  await app.press(titles.key);
  await app.press(s.key.remove);
  await answer(app, s.key.removeConfirm);
  assert.equal(app.heading(), tr.wizard.welcome.title);
});

test("a second press while the file dialog is open does not open another", async () => {
  let asked = 0;
  const app = await section("skills", {}, (fake) => {
    fake.bridge.skillPick = () => {
      asked++;
      return new Promise(() => {});
    };
  });
  await app.press(s.skills.pick);
  await app.press(s.skills.pick);
  assert.equal(asked, 1);
});
