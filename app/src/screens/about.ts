import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";

export function aboutScreen(doc: Document, options: { onBack: () => void }): Node[] {
  return [
    el(doc, "h1", {}, tr.about.title),
    notice(doc, tr.unofficial),
    el(doc, "p", {}, tr.about.purpose),
    el(doc, "p", {}, tr.about.privacy),
    el(doc, "p", {}, tr.about.free),
    el(doc, "p", {}, tr.about.licence),
    button(doc, tr.back, options.onBack),
  ];
}
