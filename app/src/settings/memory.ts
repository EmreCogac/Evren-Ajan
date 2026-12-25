import type { MemoryRecord } from "../bridge.ts";
import { spell } from "../chat/hidden.ts";
import { button } from "../components/button.ts";
import { el, nextId } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { actions, alert, confirm, heading, live, load, problem, switchField, type Section } from "./shared.ts";

/** A few words of a note, to tell its buttons apart. */
const start = (text: string) => {
  const line = spell(text).replace(/\s+/g, " ").trim();
  return line.length > 40 ? `${line.slice(0, 40)}…` : line;
};

const day = (modified: number | string) => {
  const date = new Date(modified);
  return Number.isNaN(date.getTime()) ? null : date.toLocaleDateString("tr-TR");
};

export function memorySection({ doc, bridge, status, setStatus }: Section): [string, Node[]] {
  const text = tr.settings.memory;
  const body = el(doc, "div");
  const progress = live(doc);
  const error = alert(doc);
  const title = heading(doc, "h2", text.listTitle);

  const say = (message: string) => {
    error.textContent = "";
    progress.textContent = message;
  };
  const fail = (failure: unknown) => {
    progress.textContent = "";
    error.textContent = problem(failure);
  };

  // Offered also when the notes cannot be read: deleting them all is the way out.
  const clear = button(doc, text.clear, async () => {
    if (!(await confirm(doc, text.clearTitle, [text.clearBody], text.clearConfirm))) return;
    try {
      await bridge.memoryClear();
      await refresh();
      say(text.cleared);
      title.focus();
    } catch (failure) {
      fail(failure);
    }
  });

  function row(record: MemoryRecord) {
    const item = el(doc, "li", { class: "record" });
    const view = () => {
      const edit = button(doc, text.edit, () => editor());
      edit.setAttribute("aria-label", text.editNamed(start(record.text)));
      const remove = button(doc, text.remove, drop);
      remove.setAttribute("aria-label", text.removeNamed(start(record.text)));
      const when = day(record.modified);
      item.replaceChildren(
        el(doc, "p", { class: "note" }, spell(record.text)),
        ...(when ? [el(doc, "p", { class: "hint" }, text.modified(when))] : []),
        actions(doc, edit, remove),
      );
      return edit;
    };

    const editor = () => {
      const id = nextId("note");
      const shown = spell(record.text.replace(/\r\n?/g, "\n"));
      const box = el(doc, "textarea", { id, "aria-describedby": `${id}-error`, "rows": "4" });
      box.value = shown;
      const refused = el(doc, "p", { id: `${id}-error`, class: "field-error", role: "alert" });
      let saving = false;
      const leave = () => view().focus();
      const save = async () => {
        if (saving) return;
        if (box.value === shown) return leave();
        saving = true;
        refused.textContent = "";
        box.removeAttribute("aria-invalid");
        try {
          await bridge.memoryReplace(record.id, box.value);
          await refresh();
          say(text.saved);
          title.focus();
        } catch (failure) {
          refused.textContent = problem(failure);
          box.setAttribute("aria-invalid", "true");
          box.focus();
        }
        saving = false;
      };
      box.addEventListener("keydown", (event) => {
        if (event.key === "Escape") leave();
      });
      item.replaceChildren(
        el(doc, "label", { for: id }, text.text),
        box,
        refused,
        actions(doc, button(doc, tr.cancel, leave), button(doc, text.save, save, "primary")),
      );
      box.focus();
    };

    const drop = async () => {
      if (!(await confirm(doc, text.deleteTitle, [start(record.text)], text.deleteConfirm))) return;
      try {
        await bridge.memoryDelete(record.id);
        await refresh();
        say(text.deleted);
        title.focus();
      } catch (failure) {
        fail(failure);
      }
    };

    view();
    return item;
  }

  const render = (records: MemoryRecord[]) => {
    if (!records.length) return body.replaceChildren(el(doc, "p", {}, text.empty), clear);
    // The order of the core is kept, and so is the order within a section.
    const sections = new Map<string, MemoryRecord[]>();
    for (const record of records) {
      sections.set(record.section, [...(sections.get(record.section) ?? []), record]);
    }
    body.replaceChildren(
      ...[...sections.values()].flatMap((group) => [
        el(doc, "h3", {}, group[0].sectionTitle),
        el(doc, "ul", { class: "records" }, ...group.map(row)),
      ]),
      actions(doc, clear),
    );
  };
  const refresh = () => load(doc, body, () => bridge.memoryList(), render, [actions(doc, clear)]);

  const memory = switchField(doc, {
    label: tr.switches.memory,
    current: status().memory,
    change: async (enabled) => {
      const next = await bridge.settingsSet({ memory: enabled });
      setStatus(next);
      return next.memory;
    },
    after: () => void refresh(),
  });
  void refresh();

  return [
    text.title,
    [memory, notice(doc, text.warning, "warning"), el(doc, "p", {}, text.stored), progress, error, title, body],
  ];
}
