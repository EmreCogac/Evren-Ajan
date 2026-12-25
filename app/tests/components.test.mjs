import assert from "node:assert/strict";
import { test } from "node:test";
import { button } from "../src/components/button.ts";
import { openDialog } from "../src/components/dialog.ts";
import { textField } from "../src/components/field.ts";
import { fakeDocument, settle } from "./dom.mjs";

test("a button cannot start its action again while it is running", async () => {
  const doc = fakeDocument();
  let calls = 0;
  let finish;
  const element = button(doc, "a", () => {
    calls += 1;
    return new Promise((resolve, reject) => (finish = reject));
  });
  element.click();
  element.click();
  assert.equal(calls, 1);
  assert.equal(element.getAttribute("aria-disabled"), "true");
  finish(new Error("x"));
  await settle();
  assert.equal(element.getAttribute("aria-disabled"), null);
  element.click();
  assert.equal(calls, 2);
});

test("a field ties label, hint and error to its input", () => {
  const doc = fakeDocument();
  const field = textField(doc, { label: "Ad", hint: "ipucu", secret: true });
  const [label] = field.element.find("label");
  assert.equal(label.getAttribute("for"), field.input.id);
  assert.equal(field.input.getAttribute("type"), "password");
  assert.equal(field.input.getAttribute("aria-invalid"), null);
  field.setError("hata");
  assert.equal(field.input.getAttribute("aria-invalid"), "true");
  assert.equal(field.input.getAttribute("aria-describedby"), `${field.input.id}-hint ${field.input.id}-error`);
  field.setError(null);
  assert.equal(field.input.getAttribute("aria-describedby"), `${field.input.id}-hint`);
});

function ask(doc) {
  return openDialog(doc, {
    title: "t",
    content: [],
    dismiss: "hayır",
    actions: [{ label: "evet", value: "yes" }],
  });
}

test("a dialog focuses the dismiss button, returns the choice and restores focus", async () => {
  const doc = fakeDocument();
  const opener = doc.createElement("button");
  opener.focus();
  const answer = ask(doc);
  const [dismiss, accept] = doc.body.childNodes[0].find("button");
  assert.ok(doc.body.childNodes[0].open);
  assert.equal(doc.activeElement, dismiss);
  accept.click();
  assert.equal(await answer, "yes");
  assert.equal(doc.activeElement, opener);
  assert.equal(doc.body.childNodes.length, 0);
});

test("dismissing or closing a dialog in any way answers nothing", async () => {
  const doc = fakeDocument();
  const dismissed = ask(doc);
  doc.body.childNodes[0].find("button")[0].click();
  assert.equal(await dismissed, null);
  const escaped = ask(doc);
  doc.body.childNodes[0].close();
  assert.equal(await escaped, null);
});
