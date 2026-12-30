/** Decides where to start from what the core says, and moves between the screens. */
import type { Bridge, ChatBridge, Status, Terms } from "./bridge.ts";
import { connectionError } from "./components/connection-error.ts";
import { el } from "./components/dom.ts";
import { createModeControl } from "./components/mode-badge.ts";
import { notice } from "./components/notice.ts";
import { openProxyDialog } from "./components/proxy-dialog.ts";
import { createScreenIndicator } from "./components/screen-indicator.ts";
import { createScreens } from "./components/screens.ts";
import { tr } from "./i18n/tr.ts";
import { aboutScreen } from "./screens/about.ts";
import { startScreen } from "./screens/start.ts";
import { openSettings } from "./settings/index.ts";
import { createWizard, type StepName } from "./wizard/wizard.ts";

export function startApp(doc: Document, root: HTMLElement, bridge: Bridge & ChatBridge): Promise<void> {
  const screens = createScreens(root);
  const mode = createModeControl(doc, bridge);
  const screen = createScreenIndicator(doc, bridge);
  // Above every screen, so that Open Mode is never out of sight; below every
  // screen, so that work in another program is always seen.
  const frame = (content: Node[]) => screens([mode.banner, ...content, screen.bar]);
  const show = (content: Node[]) =>
    frame([el(doc, "main", { class: "page" }, el(doc, "div", { class: "column" }, ...content))]);

  // Esc stops work in another program. In a dialog it only closes the dialog,
  // which answers an approval question with no.
  doc.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.repeat || !screen.active) return;
    if (!doc.body.querySelector("dialog")) screen.stop();
  });

  const wizard = (status: Status) =>
    createWizard(doc, { bridge, status, show, onDone: () => void boot() });

  // Built once, so that the conversation survives a visit to another screen.
  let home: Node[] | null = null;
  // The settings can change what the status says.
  let current: Status;
  let chat: { reset: () => void; refresh: () => void } | null = null;
  mode.onSide = () => chat?.reset();
  const main = (status: Status) => {
    current = status;
    const showMain = () => frame(home!);
    home ??= startScreen(doc, {
      bridge,
      status,
      modeSlot: mode.slot,
      register: (made) => (chat = made),
      onStatus: (next) => (current = next),
      screen,
      onSettings: () =>
        openSettings(doc, {
          bridge,
          status: current,
          mode,
          screen,
          show,
          onBack: (left) => {
            current = left;
            showMain();
            chat?.refresh();
          },
          onChangeKey: () => wizard(current).go("paste"),
          onSignedOut: () => {
            // Without a key nothing of the conversation stays on the screen.
            home = null;
            screen.end();
            void boot();
          },
        }),
      onAbout: () => show(aboutScreen(doc, { bridge, onBack: showMain })),
      onChangeKey: () => wizard(current).go("paste"),
      onReadTerms: () => wizard(current).go("terms"),
    });
    showMain();
    void screen.refresh();
  };

  const onProxy = (retry: () => void) => void openProxyDialog(doc, bridge).then((saved) => saved && retry());

  /** Rejects with the command's error. */
  async function resume(): Promise<void> {
    const status = await bridge.status();
    mode.show(status);
    if (!status.signedIn) return wizard(status).go("welcome");
    let terms: Terms;
    try {
      terms = await bridge.termsGet();
    } catch (error) {
      const go = (step: StepName) => () => wizard(status).go(step);
      show(
        connectionError(doc, error, { retry: resume, onChangeKey: go("paste"), onReadTerms: go("terms"), onProxy }),
      );
      return;
    }
    if (terms.accepted) main(status);
    else wizard(status).go("terms", terms);
  }

  const boot = () =>
    resume().catch((error) => show(connectionError(doc, error, { retry: resume, onProxy })));

  show([el(doc, "h1", {}, tr.appName), notice(doc, tr.unofficial), el(doc, "p", { role: "status" }, tr.start.opening)]);
  return boot();
}
