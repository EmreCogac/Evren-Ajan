import assert from "node:assert/strict";
import { test } from "node:test";
import { connectionError } from "../src/components/connection-error.ts";
import { tr } from "../src/i18n/tr.ts";
import { fakeDocument, settle } from "./dom.mjs";

const { connection } = tr;

function show(error, actions = {}) {
  const doc = fakeDocument();
  const root = doc.createElement("main");
  root.replaceChildren(
    ...connectionError(doc, error, { retry: async () => {}, onChangeKey() {}, onReadTerms() {}, onProxy() {}, ...actions }),
  );
  const buttons = () => root.find("button").map((b) => b.textContent);
  const retry = () => root.find("button")[0];
  return { root, buttons, retry };
}

const nextSteps = {
  offline: connection.changeKey,
  not_signed_in: connection.addKey,
  key_rejected: connection.changeKey,
  wrong_key_type: connection.changeKey,
  invalid_key: connection.changeKey,
  key_store: null,
  terms_required: connection.readTerms,
  no_credit: null,
  model_gone: null,
  busy: null,
  proxy_auth: tr.proxy.open,
  policy: null,
  no_folder: null,
  busy_chat: null,
  locked: null,
  not_found: null,
  refused: null,
  unexpected: null,
};

test("every code of the contract has a message, a retry and its next step", () => {
  assert.deepEqual(Object.keys(connection.messages).sort(), Object.keys(nextSteps).sort());
  for (const [code, step] of Object.entries(nextSteps)) {
    const view = show({ code, message: "ham ayrıntı" });
    assert.ok(view.root.textContent.includes(connection.messages[code]), code);
    assert.deepEqual(view.buttons(), step ? [connection.retry, step] : [connection.retry], code);
    assert.equal(view.root.textContent.includes("ham ayrıntı"), code === "policy" || code === "refused", code);
  }
});

test("the offline message is the wording of AGENTS.md", () => {
  assert.equal(
    connection.messages.offline,
    "EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir.",
  );
});

test("unknown or malformed errors are shown as unexpected, without their text", () => {
  for (const error of [{ code: "toString", message: "sır" }, { code: "nope" }, new Error("sır"), null, undefined, "sır"]) {
    const view = show(error);
    assert.ok(view.root.textContent.includes(connection.messages.unexpected));
    assert.ok(!view.root.textContent.includes("sır"));
  }
});

test("retry cannot run twice at once and keeps the button usable", async () => {
  let calls = 0;
  let fail;
  const view = show(
    { code: "busy" },
    {
      retry: () => {
        calls += 1;
        return new Promise((_, reject) => (fail = reject));
      },
    },
  );
  const retry = view.retry();
  retry.click();
  retry.click();
  assert.equal(calls, 1);
  assert.equal(retry.getAttribute("aria-disabled"), "true");
  assert.ok(view.root.textContent.includes(connection.retrying));

  fail({ code: "key_rejected" });
  await settle();
  assert.equal(retry.getAttribute("aria-disabled"), null);
  assert.equal(view.retry(), retry, "the focused button must not be replaced");
  assert.ok(view.root.textContent.includes(connection.messages.key_rejected));
  assert.ok(view.root.textContent.includes(connection.stillFailing));
  assert.deepEqual(view.buttons(), [connection.retry, connection.changeKey]);
  retry.click();
  assert.equal(calls, 2);
});

test("the next step is offered only when the caller can do it, and it works", () => {
  assert.deepEqual(show({ code: "terms_required" }, { onReadTerms: undefined }).buttons(), [connection.retry]);
  let opened = 0;
  show({ code: "terms_required" }, { onReadTerms: () => (opened += 1) }).root.find("button")[1].click();
  assert.equal(opened, 1);
});
