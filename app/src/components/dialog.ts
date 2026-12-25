import { button, type ButtonKind } from "./button.ts";
import { el, nextId } from "./dom.ts";

export type DialogAction = { label: string; value: string; kind?: ButtonKind };

/**
 * A modal question. The dismiss button has the focus first, so a stray Enter
 * changes nothing. Resolves to the pressed action's value, or `null` when the
 * dialog is dismissed or closed in any other way. Focus returns afterwards.
 */
export function openDialog(
  doc: Document,
  options: { title: string; content: Node[]; dismiss: string; actions: DialogAction[]; signal?: AbortSignal },
): Promise<string | null> {
  const previous = doc.activeElement as HTMLElement | null;
  const titleId = nextId("dialog");
  const dialog = el(doc, "dialog", { "aria-labelledby": titleId });
  let chosen: string | null = null;

  const dismiss = button(doc, options.dismiss, () => dialog.close());
  const actions = options.actions.map((action) =>
    button(
      doc,
      action.label,
      () => {
        chosen = action.value;
        dialog.close();
      },
      action.kind ?? "primary",
    ),
  );
  dialog.appendChild(el(doc, "h2", { id: titleId }, options.title));
  for (const node of options.content) dialog.appendChild(node);
  dialog.appendChild(el(doc, "div", { class: "actions" }, dismiss, ...actions));

  return new Promise((resolve) => {
    dialog.addEventListener("close", () => {
      dialog.remove();
      previous?.focus();
      resolve(chosen);
    });
    doc.body.appendChild(dialog);
    dialog.showModal();
    dismiss.focus();
    options.signal?.addEventListener("abort", () => dialog.close(), { once: true });
  });
}
