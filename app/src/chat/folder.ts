/** The working folder: always visible, changed only on purpose, also by dropping. */
import type { ChatBridge, Drop, Folder } from "../bridge.ts";
import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el } from "../components/dom.ts";
import { tr } from "../i18n/tr.ts";
import { spell } from "./hidden.ts";

export type FolderBar = { element: HTMLElement; readonly folder: Folder | null };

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

  const name = el(doc, "p", { class: "folder-name" });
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
  const element = el(
    doc,
    "div",
    { class: "folder", role: "group", "aria-label": tr.folder.title },
    el(doc, "div", { class: "folder-text" }, name, path, scope),
    change,
  );

  function render(next: Folder | null) {
    folder = next;
    name.textContent = next ? tr.folder.changed(spell(next.name)) : tr.folder.title;
    path.textContent = next ? spell(next.display) : "";
    scope.textContent = next ? tr.folder.scope : tr.folder.none;
    change.textContent = next ? tr.folder.change : tr.folder.pick;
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
    get folder() {
      return folder;
    },
  };
}
