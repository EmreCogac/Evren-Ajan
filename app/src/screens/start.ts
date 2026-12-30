/** The screen after setup, with the chat in the middle. */
import type { Bridge, ChatBridge, Status } from "../bridge.ts";
import { createChat } from "../chat/chat.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { icon, type IconName } from "../components/icons.ts";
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
    onStatus: (status: Status) => void;
    /** Gets the ways to empty the conversation when who answers changes, and to read the saved ones again. */
    register: (chat: { reset: () => void; refresh: () => void }) => void;
  },
): Node[] {
  const { bridge, status } = options;
  // The version is under "Hakkında"; a part that does not answer is told here.
  const broken = el(doc, "p", { class: "version", role: "status" });
  bridge.appInfo().catch(() => (broken.textContent = tr.start.failed));
  const bar = createStatusBar(doc, bridge, status, options.modeSlot, options.screen.mark);
  void bar.refresh();
  const chat = createChat(doc, {
    bridge,
    onAnswered: () => void bar.refresh(),
    onChangeKey: options.onChangeKey,
    onReadTerms: options.onReadTerms,
    enterProxy: () => openProxyDialog(doc, bridge),
    screen: options.screen,
    onStatus: options.onStatus,
    onOpened: () => close(),
  });
  options.register({
    reset: () => {
      chat.reset();
      void bar.refresh();
    },
    refresh: () => void chat.refresh(),
  });
  const nav = el(doc, "nav", { class: "sidebar", "aria-label": tr.start.menuLabel });
  const menu = button(doc, tr.start.menu, () => {
    const open = nav.getAttribute("data-open") === null;
    if (open) nav.setAttribute("data-open", "");
    else nav.removeAttribute("data-open");
    menu.setAttribute("aria-expanded", String(open));
  });
  menu.setAttribute("class", "menu-toggle");
  menu.setAttribute("aria-expanded", "false");
  menu.replaceChildren(icon(doc, "menu"), el(doc, "span", {}, tr.start.menu));

  const entry = (label: string, name: IconName, onPress: () => void) => {
    const element = button(doc, label, onPress);
    element.replaceChildren(icon(doc, name), el(doc, "span", {}, label));
    element.setAttribute("class", "entry");
    return element;
  };
  const [newChat, folder, history] = chat.sidebar;
  // On a narrow window the menu has done its work once a conversation starts.
  function close() {
    nav.removeAttribute("data-open");
    menu.setAttribute("aria-expanded", "false");
  }
  newChat.addEventListener("click", close);

  nav.appendChild(el(doc, "div", { class: "side-head" }, el(doc, "h1", {}, tr.appName), menu));
  nav.appendChild(
    el(
      doc,
      "div",
      { class: "side-body" },
      newChat,
      folder,
      history,
      el(
        doc,
        "div",
        { class: "side-links" },
        entry(tr.settings.open, "sliders", options.onSettings),
        entry(tr.about.open, "info", options.onAbout),
      ),
    ),
  );
  nav.appendChild(
    el(
      doc,
      "div",
      { class: "side-foot" },
      bar.element,
      el(doc, "p", { class: "unofficial" }, tr.unofficialShort),
      broken,
    ),
  );

  return [
    nav,
    el(
      doc,
      "main",
      { class: "chat-area" },
      ...(status.policyProblem ? [notice(doc, status.policyProblem, "warning")] : []),
      chat.element,
    ),
  ];
}
