import type { Bridge, ChatBridge, Status, Switch } from "../bridge.ts";
import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el, nextId } from "../components/dom.ts";
import type { ModeControl } from "../components/mode-badge.ts";
import type { ScreenIndicator } from "../components/screen-indicator.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";

/** Deleting the saved conversations is the one chat command the settings need. */
export type SettingsBridge = Bridge & Pick<ChatBridge, "chatForget">;

export type Section = {
  doc: Document;
  bridge: SettingsBridge;
  status: () => Status;
  mode: ModeControl;
  screen: ScreenIndicator;
  setStatus: (status: Status) => void;
  onChangeKey: () => void;
  onSignedOut: () => void;
};

/** These codes come with words of their own that say what happened. */
const EXPLAINED = ["refused", "locked", "not_found", "key_store", "busy_chat"];

/** The words for a failed command; which ones is decided by its code only. */
export function problem(error: unknown): string {
  const { code, message } = (error ?? {}) as { code?: unknown; message?: unknown };
  if (EXPLAINED.includes(String(code)) && typeof message === "string" && message) return message;
  const messages = tr.connection.messages as Record<string, string>;
  return Object.hasOwn(messages, String(code)) ? messages[String(code)] : messages.unexpected;
}

export const actions = (doc: Document, ...buttons: Node[]) => el(doc, "div", { class: "actions" }, ...buttons);

/** A paragraph that screen readers read when its text changes. */
export const live = (doc: Document) => el(doc, "p", { role: "status", class: "hint" });

export const alert = (doc: Document) => el(doc, "p", { role: "alert", class: "field-error" });

/** A heading that can take the focus after the thing that had it is gone. */
export const heading = (doc: Document, level: "h2" | "h3", text: string) =>
  el(doc, level, { tabindex: "-1" }, text);

export async function confirm(doc: Document, title: string, body: string[], action: string): Promise<boolean> {
  const answer = await openDialog(doc, {
    title,
    content: body.map((text) => el(doc, "p", {}, text)),
    dismiss: tr.cancel,
    actions: [{ label: action, value: "yes" }],
  });
  return answer === "yes";
}

/** Fills `body` with what `load` gives, or with the problem and a way to try again. */
export function load<T>(
  doc: Document,
  body: HTMLElement,
  read: () => Promise<T>,
  render: (value: T) => void,
  failed: Node[] = [],
): Promise<void> {
  body.replaceChildren(el(doc, "p", { role: "status" }, tr.settings.loading));
  return read().then(render, (error) =>
    body.replaceChildren(
      notice(doc, problem(error), "error"),
      actions(doc, button(doc, tr.settings.retry, () => load(doc, body, read, render, failed))),
      ...failed,
    ),
  );
}

/**
 * A checkbox for a setting the core owns. The box only moves once the core has
 * answered; a setting the administrator fixed says why and cannot be moved.
 */
export function switchField(
  doc: Document,
  options: {
    label: string;
    current: Switch;
    change: (enabled: boolean) => Promise<Switch>;
    confirmOff?: () => Promise<boolean>;
    after?: () => void;
  },
): HTMLElement {
  let current = options.current;
  let busy = false;
  const id = nextId("switch");
  const box = el(doc, "input", { type: "checkbox", id });
  const state = el(doc, "span", { class: "state" });
  const why = el(doc, "p", { class: "hint", id: `${id}-why` });
  const lock = el(doc, "p", { class: "notice-info", id: `${id}-lock` }, tr.settings.locked);
  const error = alert(doc);
  const progress = live(doc);
  const extra = el(doc, "div");
  const later = live(doc);

  const paint = () => {
    box.checked = current.enabled;
    state.textContent = current.enabled ? tr.settings.switchOn : tr.settings.switchOff;
    why.textContent = current.explanation;
    later.textContent = current.nextChat ? tr.settings.nextChat : "";
    if (current.locked) {
      box.setAttribute("disabled", "");
      box.setAttribute("aria-describedby", `${why.id} ${lock.id}`);
      extra.replaceChildren(lock);
    } else {
      box.removeAttribute("disabled");
      box.setAttribute("aria-describedby", why.id);
      extra.replaceChildren();
    }
  };
  paint();

  box.addEventListener("change", async () => {
    const wanted = box.checked;
    paint();
    if (busy || current.locked || wanted === current.enabled) return;
    busy = true;
    error.textContent = "";
    if (wanted || !options.confirmOff || (await options.confirmOff())) {
      progress.textContent = tr.settings.saving;
      try {
        current = await options.change(wanted);
        paint();
        options.after?.();
      } catch (failure) {
        error.textContent = problem(failure);
      }
      progress.textContent = "";
    }
    busy = false;
  });

  return el(
    doc,
    "div",
    { class: "switch" },
    el(doc, "p", { class: "check" }, box, el(doc, "label", { for: id }, options.label, " ", state)),
    why,
    extra,
    later,
    error,
    progress,
  );
}
