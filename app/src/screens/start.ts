/** The screen after setup, with the chat in the middle. */
import type { Bridge, ChatBridge, Status } from "../bridge.ts";
import { createChat } from "../chat/chat.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { openProxyDialog } from "../components/proxy-dialog.ts";
import type { ScreenIndicator } from "../components/screen-indicator.ts";
import { tr } from "../i18n/tr.ts";
import { createStatusBar } from "../status/status-bar.ts";

export function startScreen(
  doc: Document,
  options: {
    bridge: Bridge & ChatBridge;
    status: Status;
    modeSlot: HTMLElement;
    screen: ScreenIndicator;
    onAbout: () => void;
    onSettings: () => void;
    onChangeKey: () => void;
    onReadTerms: () => void;
    /** Gets the way to empty the conversation when who answers changes. */
    register: (reset: () => void) => void;
  },
): Node[] {
  const { bridge, status } = options;
  const version = el(doc, "p", { class: "hint", role: "status" });
  bridge.appInfo().then(
    (info) => (version.textContent = tr.start.ready(info.version)),
    () => (version.textContent = tr.start.failed),
  );
  const bar = createStatusBar(doc, bridge, status, options.modeSlot, options.screen.mark);
  void bar.refresh();
  const chat = createChat(doc, {
    bridge,
    onAnswered: () => void bar.refresh(),
    onChangeKey: options.onChangeKey,
    onReadTerms: options.onReadTerms,
    enterProxy: () => openProxyDialog(doc, bridge),
    screen: options.screen,
  });
  options.register(() => {
    chat.reset();
    void bar.refresh();
  });
  return [
    el(doc, "h1", {}, tr.appName),
    bar.element,
    notice(doc, tr.unofficial),
    ...(status.policyProblem ? [notice(doc, status.policyProblem, "warning")] : []),
    chat.element,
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
