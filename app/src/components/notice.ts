import { el } from "./dom.ts";

export type NoticeKind = "info" | "warning" | "error";

/** An error notice is announced by screen readers as soon as it appears. */
export function notice(doc: Document, text: string, kind: NoticeKind = "info"): HTMLElement {
  const attributes: Record<string, string> = { class: `notice-${kind}` };
  if (kind === "error") attributes.role = "alert";
  return el(doc, "p", attributes, text);
}
