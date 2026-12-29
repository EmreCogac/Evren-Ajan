/** Saving the conversation on this computer: off until the user turns it on. */
import type { ChatBridge, SavedTurn } from "../bridge.ts";
import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el, nextId } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";

export function createKeepPanel(
  doc: Document,
  options: {
    bridge: ChatBridge;
    busy: () => boolean;
    /** While on, no question may be sent. */
    hold: (on: boolean) => void;
    hasTurns: () => boolean;
    restore: (turns: SavedTurn[]) => void;
    note: (text: string) => void;
    failed: (error: unknown) => void;
  },
): { element: HTMLElement; reset: () => void } {
  const { bridge, note, failed } = options;
  const id = nextId("keep");
  const box = el(doc, "input", { type: "checkbox", id });
  const reminder = el(doc, "div");

  const confirm = async (title: string, text: string, label: string) =>
    (await openDialog(doc, {
      title,
      content: [el(doc, "p", {}, text)],
      dismiss: tr.cancel,
      actions: [{ label, value: "yes" }],
    })) === "yes";

  async function forget(): Promise<boolean> {
    if (!(await confirm(tr.keep.forgetTitle, tr.keep.forgetText, tr.keep.remove))) return false;
    try {
      await bridge.chatForget();
    } catch (error) {
      failed(error);
      return false;
    }
    box.checked = false;
    note(tr.keep.off);
    return true;
  }

  box.addEventListener("change", async () => {
    if (!box.checked) {
      // Turning the switch off deletes what was saved, so it is asked first.
      box.checked = true;
      await forget();
      return;
    }
    box.disabled = true;
    try {
      await bridge.chatKeep();
      note(tr.keep.on);
    } catch (error) {
      box.checked = false;
      failed(error);
    } finally {
      box.disabled = false;
    }
  });

  const resume = button(doc, tr.keep.resume, async () => {
    if (options.busy()) return note(tr.chat.busy);
    if (options.hasTurns() && !(await confirm(tr.keep.replaceTitle, tr.keep.replace, tr.keep.open))) return;
    options.hold(true);
    try {
      // The core goes on saving a continued conversation.
      const turns = await bridge.chatContinue();
      if (turns.length === 0) return note(tr.keep.none);
      options.restore(turns);
      box.checked = true;
      reminder.replaceChildren(notice(doc, tr.keep.hideList, "warning"));
      note(tr.keep.resumed);
    } catch (error) {
      if ((error as { code?: unknown } | null)?.code === "not_found") note(tr.keep.none);
      else failed(error);
    } finally {
      options.hold(false);
    }
  });

  /** A new conversation is not saved until the user asks again. */
  const reset = () => {
    box.checked = false;
    reminder.replaceChildren();
  };

  const element = el(
    doc,
    "div",
    { class: "keep" },
    reminder,
    el(
      doc,
      "details",
      {},
      el(doc, "summary", {}, tr.keep.title),
      el(doc, "p", { class: "hint" }, tr.keep.about),
      el(doc, "div", { class: "check" }, box, el(doc, "label", { for: id }, tr.keep.switch)),
      el(doc, "div", { class: "actions" }, resume, button(doc, tr.keep.forget, () => forget())),
    ),
  );
  return { element, reset };
}
