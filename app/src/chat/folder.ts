/** The working folder: always visible, changed only on purpose, also by dropping. */
import type { ChatBridge, Drop, Folder } from "../bridge.ts";
import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el } from "../components/dom.ts";
import { icon } from "../components/icons.ts";
import { tr } from "../i18n/tr.ts";
import { spell } from "./hidden.ts";

export type FolderBar = {
  element: HTMLElement;
  /** The same folder as a small button next to the question field. */
  chip: HTMLButtonElement;
  readonly folder: Folder | null;
};

export function createFolderBar(
  doc: Document,
  options: {
    bridge: ChatBridge;
    /** An answer is being written, so the folder stays. */
    busy: () => boolean;
    /** An approval question is on the screen, so drops are ignored. */
    asking: () => boolean;
    insert: (name: string) => void;
    note: (text: string) => void;
    failed: (error: unknown) => void;
    changed: () => void;
  },
): FolderBar {
  const { bridge, note, failed } = options;
  let folder: Folder | null = null;
  let question: AbortController | null = null;

  const name = el(doc, "span", {});
  const summary = el(doc, "summary", {}, icon(doc, "folder"), name);
  const full = el(doc, "p", { class: "folder-name" });
  const path = el(doc, "p", { class: "folder-path" });
  const scope = el(doc, "p", { class: "hint" });
  const change = button(doc, tr.folder.pick, async () => {
    if (options.busy()) return note(tr.folder.busy);
    try {
      const picked = await bridge.folderPick();
      if (picked) set(picked, true);
    } catch (error) {
      failed(error);
    }
  });
  const chip = el(doc, "button", { type: "button", class: "chip" });
  chip.addEventListener("click", () => change.click());
  const more = el(doc, "details", { class: "folder-more" }, summary, full, path);
  const element = el(
    doc,
    "div",
    { class: "folder", role: "group", "aria-label": tr.folder.title },
    more,
    change,
    scope,
  );

  function render(next: Folder | null) {
    folder = next;
    name.textContent = next ? spell(next.name) : tr.folder.title;
    full.textContent = next ? tr.folder.changed(spell(next.name)) : "";
    path.textContent = next ? spell(next.display) : "";
    scope.textContent = next ? tr.folder.scope : tr.folder.none;
    // With a folder the details are there on demand; without one the reason stays in sight.
    if (next) more.appendChild(scope);
    else element.appendChild(scope);
    const action = next ? tr.folder.change : tr.folder.pick;
    change.textContent = next ? tr.folder.changeShort : tr.folder.pick;
    change.setAttribute("aria-label", action);
    change.setAttribute("title", action);
    if (next) summary.setAttribute("title", `${spell(next.display)}\n${tr.folder.scope}`);
    else summary.removeAttribute("title");
    chip.replaceChildren(icon(doc, "folder"), el(doc, "span", {}, next ? spell(next.name) : tr.folder.pick));
    chip.setAttribute("title", action);
  }

  function set(next: Folder, announce = false) {
    render(next);
    if (announce) note(tr.folder.changed(spell(next.name)));
    options.changed();
  }

  /** `drop_accept` takes the latest drop, so a newer drop replaces an older question. */
  async function dropped(drop: Drop) {
    if (options.asking()) return;
    question?.abort();
    question = null;
    if (drop.kind === "file" && drop.inside) {
      options.insert(spell(drop.name));
      return note(tr.folder.added(spell(drop.name)));
    }
    if (options.busy()) return note(tr.folder.busy);
    const mine = (question = new AbortController());
    const file = drop.kind === "file";
    const answer = await openDialog(doc, {
      title: file ? tr.folder.outsideTitle : tr.folder.dropTitle,
      content: [
        el(doc, "p", {}, file ? tr.folder.outside(spell(drop.name)) : tr.folder.dropFolder(spell(drop.name))),
      ],
      dismiss: tr.folder.keep,
      actions: [{ label: tr.folder.use, value: "use" }],
      signal: mine.signal,
    });
    if (answer !== "use" || mine.signal.aborted) return;
    if (options.busy()) return note(tr.folder.busy);
    try {
      set(await bridge.dropAccept(), true);
      if (file) options.insert(spell(drop.name));
    } catch (error) {
      failed(error);
    }
  }

  // `changed` is not called while the chat is still being built.
  render(null);
  bridge.folder().then(
    (current) => {
      if (current && !folder) set(current);
    },
    (error) => failed(error),
  );
  bridge.drops((drop) => void dropped(drop)).catch(failed);

  return {
    element,
    chip,
    get folder() {
      return folder;
    },
  };
}
