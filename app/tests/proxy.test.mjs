import assert from "node:assert/strict";
import { test } from "node:test";
import { openProxyDialog } from "../src/components/proxy-dialog.ts";
import { tr } from "../src/i18n/tr.ts";
import { open } from "./app.mjs";
import { fakeDocument, settle } from "./dom.mjs";
import { fakeBridge } from "./fake-bridge.mjs";

const USER = "kurum-kullanicisi";
const PASSWORD = "cok-gizli-parola";
const ready = { signedIn: true, accepted: true, folder: { name: "B", display: "B" } };
const needed = { proxy: { needed: true, saved: false } };

const inDialog = (app, tag) => app.doc.body.find("dialog")[0]?.find(tag) ?? [];
const fields = (app) => inDialog(app, "input");
async function choose(app, label) {
  const found = app.doc.body.find("dialog")[0].find("button").find((b) => b.textContent === label);
  found.click();
  await settle();
}
async function fill(app) {
  const [username, password] = fields(app);
  username.value = USER;
  password.value = PASSWORD;
  return [username, password];
}

test("the dialog saves once, empties its fields and gives the focus back", async () => {
  const fake = fakeBridge(needed);
  const doc = fakeDocument();
  const app = { doc, ...fake };
  const opener = doc.createElement("button");
  doc.body.appendChild(opener);
  opener.focus();
  const result = openProxyDialog(doc, fake.bridge);
  const [username, password] = fields(app);
  assert.equal(password.getAttribute("type"), "password");
  assert.equal(doc.activeElement, username);

  await choose(app, tr.proxy.save);
  assert.equal(fake.called("proxySave").length, 0);

  await fill(app);
  password.dispatch("keydown", password, { key: "Enter", preventDefault() {} });
  assert.equal(await result, true);
  assert.deepEqual(fake.called("proxySave"), [["proxySave", USER, PASSWORD]]);
  assert.deepEqual([username.value, password.value], ["", ""]);
  assert.equal(doc.activeElement, opener);
});

test("giving up saves nothing and empties the fields", async () => {
  for (const close of [(app) => choose(app, tr.cancel), (app) => app.doc.body.find("dialog")[0].close()]) {
    const fake = fakeBridge(needed);
    const app = { doc: fakeDocument(), ...fake };
    const result = openProxyDialog(app.doc, fake.bridge);
    const inputs = await fill(app);
    await close(app);
    assert.equal(await result, false);
    assert.deepEqual(inputs.map((input) => input.value), ["", ""]);
    assert.equal(fake.called("proxySave").length, 0);
  }
});

test("a save that fails keeps the dialog open and says why", async () => {
  const fake = fakeBridge(needed);
  const app = { doc: fakeDocument(), ...fake };
  fake.fail.proxySave = "refused";
  void openProxyDialog(app.doc, fake.bridge);
  await fill(app);
  await choose(app, tr.proxy.save);
  assert.ok(app.doc.body.textContent.includes("ham ayrıntı"));
  assert.ok(!app.doc.body.textContent.includes(PASSWORD));
});

test("the wizard offers the dialog and tests the connection again after a save", async () => {
  const app = await open(needed, (fake) => (fake.fail.models = "proxy_auth"));
  await app.press(tr.wizard.welcome.start);
  await app.press(tr.wizard.getKey.done);
  app.keyField().value = "evren_llm_x";
  await app.press(tr.wizard.paste.save);
  app.box().checked = true;
  await app.press(tr.terms.submit);
  await app.press(tr.wizard.memory.skip);
  assert.ok(app.text().includes(tr.connection.messages.proxy_auth));

  await app.press(tr.proxy.open);
  delete app.fail.models;
  const before = app.called("models").length;
  await fill(app);
  await choose(app, tr.proxy.save);
  await settle();
  assert.ok(app.called("models").length > before);
  assert.ok(app.text().includes(tr.wizard.finish.works));
  assert.ok(!app.dump().includes(PASSWORD));
});

test("the chat offers the dialog and does not send again by itself", async () => {
  const app = await open({ ...ready, ...needed });
  const field = app.root.find("textarea")[0];
  field.value = "Listeyi düzenle";
  field.dispatch("keydown", field, { key: "Enter", preventDefault() {} });
  await settle();
  app.sends[0].reject({ code: "proxy_auth", message: "x" });
  await settle();

  await app.press(tr.proxy.open);
  await fill(app);
  await choose(app, tr.proxy.save);
  assert.equal(app.called("proxySave").length, 1);
  assert.equal(app.called("chatSend").length, 1);
  assert.ok(app.text().includes(tr.proxy.savedRetry));
});

test("the settings show the proxy only when it is needed or saved, and delete it", async () => {
  const plain = await open(ready);
  await plain.press(tr.settings.open);
  assert.ok(!plain.button(tr.proxy.section[0]));

  const app = await open({ ...ready, proxy: { needed: false, saved: true } });
  await app.press(tr.settings.open);
  await app.press(tr.proxy.section[0]);
  assert.ok(!app.button(tr.proxy.open) && !app.button(tr.proxy.change));
  await app.press(tr.proxy.remove);
  await choose(app, tr.proxy.remove);
  assert.equal(app.called("proxyDelete").length, 1);
  assert.ok(app.text().includes(tr.proxy.removed));
});
