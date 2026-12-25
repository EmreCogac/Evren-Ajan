/**
 * The question before the assistant changes, deletes or sends something. Only a
 * deliberate press of the allow button says yes; every other way out says no.
 */
import type { ApprovalRequest, Id } from "../bridge.ts";
import { button } from "../components/button.ts";
import { el, nextId } from "../components/dom.ts";
import { spell } from "../chat/hidden.ts";
import { tr } from "../i18n/tr.ts";

/** How long the allow button ignores presses, so that a double click cannot reach it. */
export const ARM_DELAY_MS = 600;

export type Approvals = {
  readonly open: boolean;
  /** Questions are shown one after the other. */
  ask(request: ApprovalRequest): void;
  /** The question with this id is no longer valid. Nothing is answered. True if it was on the screen. */
  withdraw(id: Id): boolean;
  /** Closes everything without answering, which the core treats as no. True if a question was there. */
  clear(): boolean;
};

export function createApprovals(
  doc: Document,
  options: { answer: (id: Id, allow: boolean) => void; stop: () => void },
): Approvals {
  const waiting: ApprovalRequest[] = [];
  let shown: { id: Id; close: () => void } | null = null;
  let previous: HTMLElement | null = null;

  function next() {
    const request = waiting.shift();
    if (request) return show(request);
    previous?.focus();
    previous = null;
  }

  function show(request: ApprovalRequest) {
    let settled = false;
    let armed = false;
    const titleId = nextId("approval");
    const dialog = el(doc, "dialog", { class: "approval", "aria-labelledby": titleId });

    const close = () => {
      if (settled) return false;
      settled = true;
      clearTimeout(timer);
      shown = null;
      dialog.close();
      dialog.remove();
      return true;
    };
    const decide = (allow: boolean) => {
      if (!close()) return;
      options.answer(request.id, allow);
      next();
    };

    const stronger = request.level !== "write";
    const title =
      request.level === "delete"
        ? tr.approval.deleteTitle
        : stronger
          ? tr.approval.commandTitle
          : tr.approval.title;
    const warning = request.level === "delete" ? tr.approval.deleteWarning : tr.approval.commandWarning;
    const allowLabel =
      request.level === "delete"
        ? tr.approval.allowDelete
        : stronger
          ? tr.approval.allowCommand
          : tr.approval.allow;

    const deny = button(doc, tr.approval.deny, () => decide(false), "primary");
    const allow = el(doc, "button", { type: "button", class: "secondary", "aria-disabled": "true" }, allowLabel);
    allow.addEventListener("click", (event) => {
      // `detail` counts the clicks of a double click; a key press reports 0.
      if (armed && !(event.detail > 1)) decide(true);
    });
    const timer = setTimeout(() => {
      armed = true;
      allow.removeAttribute("aria-disabled");
    }, ARM_DELAY_MS);

    const fact = (name: string, value: string) =>
      el(doc, "p", { class: "fact" }, el(doc, "strong", {}, name), el(doc, "span", {}, spell(value)));

    dialog.appendChild(el(doc, "h2", { id: titleId }, title));
    if (stronger) dialog.appendChild(el(doc, "p", { class: "notice-warning" }, warning));
    dialog.appendChild(fact(tr.approval.action, request.title));
    dialog.appendChild(fact(tr.approval.target, request.target));
    if (request.details) {
      const headingId = nextId("approval");
      dialog.appendChild(el(doc, "h3", { id: headingId }, tr.approval.change));
      dialog.appendChild(
        el(doc, "pre", { class: "details", tabindex: "0", "aria-labelledby": headingId }, spell(request.details)),
      );
    } else dialog.appendChild(el(doc, "p", {}, tr.approval.noDetails));
    dialog.appendChild(
      el(
        doc,
        "div",
        { class: "actions" },
        deny,
        allow,
        button(doc, tr.approval.stop, () => options.stop(), "link"),
      ),
    );

    // A key that is still held from the chat must not press anything here.
    dialog.addEventListener("keydown", (event) => {
      if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault();
    });
    // The escape key and every other way of closing mean no.
    dialog.addEventListener("close", () => decide(false));

    shown = { id: request.id, close };
    doc.body.appendChild(dialog);
    dialog.showModal();
    deny.focus();
  }

  return {
    get open() {
      return shown !== null;
    },
    ask(request) {
      if (shown) return void waiting.push(request);
      previous = doc.activeElement as HTMLElement | null;
      show(request);
    },
    withdraw(id) {
      const at = waiting.findIndex((request) => request.id === id);
      if (at >= 0) waiting.splice(at, 1);
      if (shown?.id !== id) return false;
      shown.close();
      next();
      return true;
    },
    clear() {
      const had = shown !== null || waiting.length > 0;
      waiting.length = 0;
      if (shown) {
        shown.close();
        next();
      }
      return had;
    },
  };
}
