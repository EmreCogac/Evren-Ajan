import type { Bridge } from "../bridge.ts";
import { confirmLink } from "../chat/link.ts";
import { tr } from "../i18n/tr.ts";
import { button } from "./button.ts";
import { el } from "./dom.ts";

/** The portal's address as text to copy, and a button that asks before opening it. */
export function portalBlock(doc: Document, bridge: Bridge): Node[] {
  const address = bridge.portalAddress;
  if (!address) return [];
  const error = el(doc, "p", { class: "field-error", role: "alert" });
  const open = button(doc, tr.portal.open, async () => {
    error.textContent = "";
    if (!(await confirmLink(doc, address, address))) return;
    await bridge.portalOpen().catch(() => (error.textContent = tr.portal.failed));
  });
  return [el(doc, "p", {}, tr.portal.address), el(doc, "p", { class: "copy" }, address), open, error];
}
