import assert from "node:assert/strict";
import { test } from "node:test";
import { tr } from "../src/i18n/tr.ts";
import { open } from "./app.mjs";
import { settle } from "./dom.mjs";

const text = tr.provider;
const openBuild = { available: true, locked: false, provider: false };
const inOpen = { signedIn: true, accepted: true, openMode: openBuild, mode: "open" };
const saved = {
  kind: "anthropic",
  address: "https://api.ornek.test/v1",
  host: "api.ornek.test",
  lookalike: false,
  model: "model-bir",
  hasKey: true,
};

async function modeScreen(state, prepare) {
  const app = await open(state, prepare);
  await app.press(tr.settings.open);
  await app.press(tr.openMode.section[0]);
  return app;
}

const field = (app, label) => {
  const id = app.root.find("label").find((l) => l.textContent === label).getAttribute("for");
  return app.root.find("input").find((i) => i.getAttribute("id") === id);
};

async function answer(app, label) {
  app.doc.body.find("button").find((b) => b.textContent === label).click();
  await settle();
}

const fill = (app, address = saved.address, key = "gizli-anahtar") => {
  field(app, text.address).value = address;
  field(app, text.key).value = key;
};

test("nothing is tested or saved before the server name is confirmed", async () => {
  const app = await modeScreen(inOpen);
  fill(app);
  await app.press(text.test);
  const dialog = app.doc.body.find("dialog")[0];
  assert.ok(dialog.textContent.includes(saved.host));
  assert.ok(!dialog.textContent.includes(text.lookalike));
  await answer(app, tr.cancel);
  assert.equal(app.called("providerTest").length, 0);

  await app.press(text.test);
  await answer(app, text.confirm);
  const [, form] = app.called("providerTest")[0];
  assert.deepEqual(form, { kind: "openai", address: saved.address, key: "gizli-anahtar", host: saved.host });
  assert.ok(app.text().includes(text.tested(2)));
  assert.ok(!app.dump().includes("gizli-anahtar"));
});

test("a look-alike name is warned about", async () => {
  const app = await modeScreen(inOpen);
  fill(app, "https://xn--rnek-5qa.test/v1");
  await app.press(text.test);
  assert.ok(app.doc.body.find("dialog")[0].textContent.includes(text.lookalike));
});

test("saving shows the provider, empties the key field and names it in the badge", async () => {
  const app = await modeScreen(inOpen);
  fill(app);
  field(app, text.model).value = "model-iki";
  await app.press(text.save);
  await answer(app, text.confirm);
  assert.equal(app.called("providerSave")[0][2], "model-iki");
  assert.ok(app.text().includes(text.current(saved.host, "model-iki")));
  assert.ok(app.text().includes(text.saved));
  assert.ok(app.text().includes(tr.openMode.badgeLine));
  assert.equal(field(app, text.key).value, "");
});

test("deleting asks first", async () => {
  const app = await modeScreen(inOpen, (fake) => (fake.fake.provider = saved));
  await app.press(text.remove);
  await answer(app, tr.cancel);
  assert.equal(app.called("providerDelete").length, 0);
  await app.press(text.remove);
  await answer(app, text.remove);
  assert.equal(app.called("providerDelete").length, 1);
  assert.ok(app.text().includes(text.removed));
  assert.equal(app.button(text.remove), undefined);
});

test("in Secure Mode a saved provider can only be deleted", async () => {
  const app = await modeScreen({ ...inOpen, mode: "secure" }, (fake) => (fake.fake.provider = saved));
  assert.ok(app.text().includes(text.unused));
  assert.ok(app.button(text.remove));
  assert.equal(app.button(text.test), undefined);
  assert.equal(app.button(text.save), undefined);
});

test("in Secure Mode without a provider nothing of it shows", async () => {
  const app = await modeScreen({ ...inOpen, mode: "secure" });
  assert.ok(!app.text().includes(text.title));
});
