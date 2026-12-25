import { el } from "../components/dom.ts";
import { openDialog } from "../components/dialog.ts";
import { tr } from "../i18n/tr.ts";
import { spell } from "./hidden.ts";

/** What can make an address look like something it is not. */
export function isDeceptive(written: string, href: string): boolean {
  const url = new URL(href);
  return (
    url.username !== "" ||
    url.password !== "" ||
    // Look-alike letters become punycode in the real host name.
    url.hostname.split(".").some((label) => label.startsWith("xn--")) ||
    spell(written) !== written ||
    // A backslash or an encoded host is rewritten before it is opened.
    written.includes("\\") ||
    !written.toLowerCase().includes(url.hostname)
  );
}

/** Asks before an address leaves the app. Resolves to true only for the open button. */
export async function confirmLink(doc: Document, href: string, written: string): Promise<boolean> {
  const url = new URL(href);
  const content: Node[] = [
    el(doc, "p", {}, tr.link.site(url.hostname)),
    el(doc, "p", {}, tr.link.address),
    el(doc, "p", { class: "address-full" }, spell(href)),
  ];
  if (isDeceptive(written, href)) {
    content.push(
      el(doc, "p", { class: "notice-warning" }, tr.link.deceptive),
      el(doc, "p", {}, tr.link.written),
      el(doc, "p", { class: "address-full" }, spell(written)),
    );
  }
  content.push(el(doc, "p", {}, tr.link.warning));
  const answer = await openDialog(doc, {
    title: tr.link.title,
    content,
    dismiss: tr.cancel,
    actions: [{ label: tr.link.open, value: "open" }],
  });
  return answer === "open";
}
