import { tr } from "../i18n/tr.ts";
import type { Status } from "../bridge.ts";
import { el } from "./dom.ts";

/**
 * Shows the mode the core reports. It opens an explanation and nothing else:
 * there is no way to change the mode from here. Unknown modes show nothing.
 */
export function modeBadge(doc: Document, mode: Status["mode"]): HTMLElement | null {
  if (mode !== "secure") return null;
  return el(
    doc,
    "details",
    { class: "badge" },
    el(doc, "summary", {}, tr.status.badge),
    el(doc, "p", {}, tr.status.about),
  );
}
