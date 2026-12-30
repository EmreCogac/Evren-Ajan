import type { HideList } from "../bridge.ts";
import { spell } from "../chat/hidden.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { textField } from "../components/field.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { actions, alert, confirm, heading, live, load, problem, switchField, type Section } from "./shared.ts";

/** What the user hides lives in the core's memory only; nothing is stored here. */
export function privacySection({ doc, bridge, status, setStatus }: Section): [string, Node[]] {
  const text = tr.settings.privacy;
  const list = el(doc, "div");
  const inactive = el(doc, "div", { role: "status" });
  const suggestions = el(doc, "div");
  const progress = live(doc);
  const field = textField(doc, { label: text.entry });
  const title = heading(doc, "h2", text.listTitle);
  let busy = false;

  const render = ({ entries, active }: HideList) => {
    inactive.replaceChildren(...(active ? [] : [notice(doc, text.inactive, "warning")]));
    if (!entries.length) return list.replaceChildren(el(doc, "p", {}, text.empty));
    const items = entries.map((entry) => {
      const remove = button(doc, text.remove, () => drop(entry));
      remove.setAttribute("aria-label", text.removeNamed(spell(entry)));
      return el(doc, "li", { class: "row" }, el(doc, "span", {}, spell(entry)), remove);
    });
    list.replaceChildren(el(doc, "p", { class: "hint" }, text.count(entries.length)), el(doc, "ul", { class: "records" }, ...items));
  };
  const refresh = () => load(doc, list, () => bridge.hideList(), render);

  const drop = async (entry: string) => {
    if (busy) return;
    busy = true;
    try {
      await bridge.hideRemove(entry);
      await refresh();
      progress.textContent = text.removed;
      title.focus();
    } catch (error) {
      field.setError(problem(error));
    }
    busy = false;
  };

  const suggest = (words: string[]) => {
    if (!words.length) return suggestions.replaceChildren();
    const offers = words.map((word) => {
      const offer: HTMLButtonElement = button(doc, text.addAlone(spell(word)), async () => {
        if (!(await add(word))) return;
        offer.remove();
        if (!suggestions.querySelector("button")) suggestions.replaceChildren();
        field.input.focus();
      });
      return offer;
    });
    suggestions.replaceChildren(el(doc, "p", {}, text.alone), actions(doc, ...offers));
  };

  /** Resolves to the words that stay readable on their own, or `null` if refused. */
  const add = async (entry: string): Promise<string[] | null> => {
    if (busy) return null;
    busy = true;
    field.setError(null);
    progress.textContent = "";
    let alone: string[] | null = null;
    try {
      alone = (await bridge.hideAdd(entry)).notHiddenAlone;
      await refresh();
      progress.textContent = text.added;
    } catch (error) {
      field.setError(problem(error));
    }
    busy = false;
    return alone;
  };

  const submit = async () => {
    const entry = field.input.value;
    if (!entry.trim()) {
      field.setError(text.addEmpty);
      field.input.focus();
      return;
    }
    const alone = await add(entry);
    if (alone) {
      field.input.value = "";
      suggest(alone);
    }
    field.input.focus();
  };
  field.input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") void submit();
  });

  const masking = switchField(doc, {
    label: tr.switches.masking,
    current: status().masking,
    confirmOff: () => confirm(doc, text.offTitle, text.offBody, text.offConfirm),
    change: async (enabled) => {
      const next = await bridge.settingsSet({ masking: enabled });
      setStatus(next);
      return next.masking;
    },
    after: () => void refresh(),
  });
  void refresh();

  const saved = tr.history;
  const savedDone = live(doc);
  const savedError = alert(doc);
  const forget: HTMLButtonElement = button(doc, saved.forgetAll, async () => {
    if (!(await confirm(doc, saved.forgetTitle, [saved.forgetText], saved.removeConfirm))) return;
    savedDone.textContent = savedError.textContent = "";
    await bridge.chatForget().then(
      () => (savedDone.textContent = saved.forgotten),
      (failure) => (savedError.textContent = problem(failure)),
    );
  });
  /** Switching off keeps what was saved, so deleting it is offered right then. */
  const offer = () => {
    savedDone.textContent = status().history.enabled ? "" : saved.stillThere;
    forget.textContent = status().history.enabled ? saved.forgetAll : saved.forgetToo;
  };
  const history = switchField(doc, {
    label: tr.switches.history,
    current: status().history,
    change: async (enabled) => {
      const next = await bridge.settingsSet({ history: enabled });
      setStatus(next);
      return next.history;
    },
    after: offer,
  });

  return [
    tr.settings.sections.privacy[0],
    [
      masking,
      el(doc, "h2", {}, text.limitsTitle),
      el(doc, "p", {}, text.limits),
      el(doc, "p", {}, text.remedy),
      title,
      el(doc, "p", { class: "hint" }, text.listKept),
      inactive,
      field.element,
      button(doc, text.add, submit),
      progress,
      suggestions,
      list,
      el(doc, "h2", {}, saved.title),
      history,
      el(doc, "p", {}, saved.turnOnText.join(" ")),
      savedDone,
      savedError,
      actions(doc, forget),
    ],
  ];
}
