/** The chip next to the question field that says which model answers. */
import type { Bridge, ChatBridge, ModelChoice } from "../bridge.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { icon } from "../components/icons.ts";
import { tr } from "../i18n/tr.ts";
import { spell } from "./hidden.ts";

/** Longer names are cut in the list; the whole one is in the title. */
const LIST_CHARS = 60;

export type ModelChip = {
  element: HTMLElement;
  /** Asks the core again. */
  refresh(): Promise<void>;
};

export function createModelChip(
  doc: Document,
  options: {
    bridge: Bridge & ChatBridge;
    /** An answer is being written, so a change counts from the next message. */
    busy: () => boolean;
    note: (text: string) => void;
    failed: (error: unknown) => void;
  },
): ModelChip {
  const { bridge, note, failed } = options;
  const text = tr.model;
  let latest = 0;
  let saving: Promise<unknown> = Promise.resolve();

  // The native list gives keyboard and screen reader support. It lies unseen
  // over the chip, which shows a shorter text than the list does.
  const shown = el(doc, "span", { class: "model-name", "aria-hidden": "true" }, text.automatic);
  const list = el(doc, "select", { "aria-label": text.label });
  const chip = el(doc, "div", { class: "model-chip" }, shown, icon(doc, "chevron"), list);
  const retry = button(doc, text.retry, () => refresh(), "link");
  retry.setAttribute("title", text.listFailed);
  retry.setAttribute("hidden", "");
  const element = el(doc, "div", { class: "model" }, chip, retry);

  function show(chosen: string | null, automatic: string | null) {
    shown.textContent = chosen === null ? text.automatic : spell(chosen);
    const full = chosen ?? automatic;
    chip.setAttribute("title", full === null ? text.label : `${text.label}: ${spell(full)}`);
  }

  function render({ chosen, automatic, models }: ModelChoice) {
    const option = (value: string, label: string, title: string) =>
      el(doc, "option", { value, title }, label);
    const ids = models.map((model) => model.id);
    // Without the list the saved choice stays, and can still be given up.
    if (chosen !== null && !ids.includes(chosen)) ids.unshift(chosen);
    list.replaceChildren(
      option("", text.recommended, automatic === null ? text.recommended : spell(automatic)),
      ...ids.map((id) => {
        const full = spell(id);
        return option(id, full.length > LIST_CHARS ? `${full.slice(0, LIST_CHARS)}…` : full, full);
      }),
    );
    list.value = chosen ?? "";
    show(chosen, automatic);
    if (models.length) retry.setAttribute("hidden", "");
    else retry.removeAttribute("hidden");
  }

  /** Another provider has its model in its own settings. */
  function fixed(model: string) {
    const name = spell(model);
    shown.textContent = name;
    chip.setAttribute("title", `${text.label}: ${name}`);
    chip.replaceChildren(el(doc, "span", { class: "icon-label" }, `${text.label}: `), shown);
    shown.removeAttribute("aria-hidden");
    retry.setAttribute("hidden", "");
  }

  function choosable() {
    shown.setAttribute("aria-hidden", "true");
    chip.replaceChildren(shown, icon(doc, "chevron"), list);
  }

  async function refresh(): Promise<void> {
    const mine = ++latest;
    try {
      await saving;
      const status = await bridge.status();
      if (status.openMode.provider) {
        const provider = await bridge.providerGet();
        if (mine === latest) fixed(provider?.model ?? "");
        return;
      }
      const choice = await bridge.modelChoice();
      if (mine !== latest) return;
      choosable();
      const { chosen, models } = choice;
      if (chosen !== null && models.length && !models.some((model) => model.id === chosen)) {
        await bridge.modelSet(null);
        if (mine !== latest) return;
        note(text.gone);
        render({ ...choice, chosen: null });
      } else {
        render(choice);
      }
    } catch {
      // Sending still works and says what is wrong.
      if (mine === latest) retry.removeAttribute("hidden");
    }
  }

  list.addEventListener("change", () => {
    const id = list.value || null;
    latest++; // an older answer must not put the old choice back
    show(id, null);
    if (options.busy()) note(text.fromNext);
    // One after another, so that the last pick is the one that stays.
    saving = saving.then(() =>
      bridge.modelSet(id).catch((error) => {
        failed(error);
        // Not awaited: `refresh` waits for this very chain.
        void refresh();
      }),
    );
  });

  render({ chosen: null, automatic: null, models: [] });
  retry.setAttribute("hidden", "");
  return { element, refresh };
}
