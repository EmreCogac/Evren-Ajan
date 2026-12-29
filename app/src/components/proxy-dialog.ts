/** Asks for the user name and password of the institution's proxy. */
import type { Bridge } from "../bridge.ts";
import { tr } from "../i18n/tr.ts";
import { problem } from "../settings/shared.ts";
import { button } from "./button.ts";
import { el, nextId } from "./dom.ts";
import { textField, type Field } from "./field.ts";

/**
 * Stays open until the pair is saved or the user gives up. Resolves to whether
 * it was saved. The fields are emptied however it ends.
 */
export function openProxyDialog(doc: Document, bridge: Pick<Bridge, "proxySave">): Promise<boolean> {
  const text = tr.proxy;
  const previous = doc.activeElement as HTMLElement | null;
  const titleId = nextId("dialog");
  const dialog = el(doc, "dialog", { "aria-labelledby": titleId });
  const username = textField(doc, { label: text.username });
  const password = textField(doc, { label: text.password, secret: true });
  const error = el(doc, "p", { class: "field-error", role: "alert" });
  let saved = false;
  let saving: Promise<void> | null = null;

  const clear = () => {
    username.input.value = "";
    password.input.value = "";
  };

  const filled = (field: Field) => {
    const empty = !field.input.value;
    field.setError(empty ? text.empty : null);
    if (empty) field.input.focus();
    return !empty;
  };

  const save = (): Promise<void> | void => {
    if (saving || !filled(username) || !filled(password)) return;
    error.textContent = "";
    saving = bridge.proxySave(username.input.value, password.input.value).then(
      () => {
        saved = true;
        clear();
        dialog.close();
      },
      (failure) => {
        saving = null;
        error.textContent = problem(failure);
      },
    );
    return saving;
  };

  for (const { input } of [username, password]) {
    input.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || event.isComposing) return;
      event.preventDefault();
      if (!event.repeat) void save();
    });
  }

  dialog.appendChild(el(doc, "h2", { id: titleId }, text.title));
  for (const node of [el(doc, "p", {}, text.from), el(doc, "p", {}, text.kept), username.element, password.element, error]) {
    dialog.appendChild(node);
  }
  dialog.appendChild(
    el(
      doc,
      "div",
      { class: "actions" },
      button(doc, tr.cancel, () => dialog.close()),
      button(doc, text.save, save, "primary"),
    ),
  );

  return new Promise((resolve) => {
    dialog.addEventListener("close", () => {
      // A save under way still counts, so its end is awaited.
      const settled = saving ?? Promise.resolve();
      clear();
      dialog.remove();
      previous?.focus();
      void settled.then(() => resolve(saved));
    });
    doc.body.appendChild(dialog);
    dialog.showModal();
    username.input.focus();
  });
}
