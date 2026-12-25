/** The screen after setup. The chat goes into the `chat` section. */
import type { Bridge, Status } from "../bridge.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { createStatusBar } from "../status/status-bar.ts";

export function startScreen(
  doc: Document,
  options: {
    bridge: Bridge;
    status: Status;
    onSettings: () => void;
    onAbout: () => void;
    onChangeKey: () => void;
  },
): Node[] {
  const { bridge, status } = options;
  const version = el(doc, "p", { class: "hint", role: "status" });
  bridge.appInfo().then(
    (info) => (version.textContent = tr.start.ready(info.version)),
    () => (version.textContent = tr.start.failed),
  );
  const bar = createStatusBar(doc, bridge, status);
  void bar.refresh();
  return [
    el(doc, "h1", {}, tr.appName),
    bar.element,
    notice(doc, tr.unofficial),
    ...(status.policyProblem ? [notice(doc, status.policyProblem, "warning")] : []),
    el(doc, "section", { id: "chat", "aria-label": tr.start.chat }, el(doc, "p", {}, tr.start.done)),
    el(
      doc,
      "div",
      { class: "actions" },
      button(doc, tr.settings.open, options.onSettings),
      button(doc, tr.about.open, options.onAbout),
      button(doc, tr.start.changeKey, options.onChangeKey),
    ),
    version,
  ];
}
