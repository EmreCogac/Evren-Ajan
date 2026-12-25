import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";

export type AppInfo = { version: string };

export function startScreen(
  doc: Document,
  options: { appInfo: () => Promise<AppInfo>; onAbout: () => void },
): Node[] {
  const status = el(doc, "p", { role: "status" }, tr.start.checking);
  options.appInfo().then(
    (info) => (status.textContent = tr.start.ready(info.version)),
    () => (status.textContent = tr.start.failed),
  );
  return [
    el(doc, "h1", {}, tr.appName),
    notice(doc, tr.unofficial),
    el(doc, "p", {}, tr.start.intro),
    status,
    button(doc, tr.about.open, options.onAbout),
  ];
}
