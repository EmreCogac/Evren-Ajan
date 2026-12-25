/** Decides where to start from what the core says, and moves between the screens. */
import type { Bridge, Status, Terms } from "./bridge.ts";
import { connectionError } from "./components/connection-error.ts";
import { el } from "./components/dom.ts";
import { notice } from "./components/notice.ts";
import { createScreens } from "./components/screens.ts";
import { tr } from "./i18n/tr.ts";
import { aboutScreen } from "./screens/about.ts";
import { startScreen } from "./screens/start.ts";
import { openSettings } from "./settings/index.ts";
import { createWizard, type StepName } from "./wizard/wizard.ts";

export function startApp(doc: Document, root: HTMLElement, bridge: Bridge): Promise<void> {
  const show = createScreens(root);

  const wizard = (status: Status) =>
    createWizard(doc, { bridge, status, show, onDone: () => void boot() });

  const main = (status: Status) => {
    // The settings can change what the status says.
    let current = status;
    const showMain = () =>
      show(
        startScreen(doc, {
          bridge,
          status: current,
          onSettings: () =>
            openSettings(doc, {
              bridge,
              status: current,
              show,
              onBack: (left) => {
                current = left;
                showMain();
              },
              onChangeKey: () => wizard(current).go("paste"),
              onSignedOut: () => void boot(),
            }),
          onAbout: () => show(aboutScreen(doc, { onBack: showMain })),
          onChangeKey: () => wizard(current).go("paste"),
        }),
      );
    showMain();
  };

  /** Rejects with the command's error. */
  async function resume(): Promise<void> {
    const status = await bridge.status();
    if (!status.signedIn) return wizard(status).go("welcome");
    let terms: Terms;
    try {
      terms = await bridge.termsGet();
    } catch (error) {
      const go = (step: StepName) => () => wizard(status).go(step);
      show(connectionError(doc, error, { retry: resume, onChangeKey: go("paste"), onReadTerms: go("terms") }));
      return;
    }
    if (terms.accepted) main(status);
    else wizard(status).go("terms", terms);
  }

  const boot = () =>
    resume().catch((error) => show(connectionError(doc, error, { retry: resume })));

  show([el(doc, "h1", {}, tr.appName), notice(doc, tr.unofficial), el(doc, "p", { role: "status" }, tr.start.opening)]);
  return boot();
}
