import { tr } from "../i18n/tr.ts";
import type { Bridge, Status } from "../bridge.ts";
import { problem } from "../settings/shared.ts";
import { button } from "./button.ts";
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

export type ModeControl = {
  /** Goes above every screen: the Open Mode badge, and what to say after it. */
  banner: HTMLElement;
  /** Goes in the status bar: the Secure Mode badge, empty in Open Mode. */
  slot: HTMLElement;
  current(): Status["mode"];
  /** Takes over what the core reports. */
  show(status: Status): void;
  /** Call only after the user agreed to the warning. Rejects with the command's error. */
  enter(): Promise<void>;
  /** Back to Secure Mode; says itself what happened. */
  leave(): Promise<void>;
  /** The open screen that depends on the mode. */
  onChange: (() => void) | null;
  /** Who answers has changed: the conversation on the page is over. */
  onSide: (() => void) | null;
  /** The saved provider was replaced. */
  providerChanged(): void;
};

/** The one place that knows which mode is shown, so the two badges never both are. */
export function createModeControl(doc: Document, bridge: Bridge): ModeControl {
  let mode: Status["mode"] = "secure";
  let provider = false;
  /** Whether another provider answers. */
  let elsewhere = false;
  const info = el(doc, "div", { role: "status" });
  const way = el(doc, "div");
  const note = el(doc, "p", { class: "hint", role: "status", tabindex: "-1" });
  const banner = el(doc, "div", { class: "mode-banner" }, info, way, note);
  const slot = el(doc, "div", { class: "mode-slot" });
  const back = button(doc, tr.openMode.leave, () => control.leave());

  const paint = (next: Status["mode"]) => {
    mode = next;
    const open = mode === "open";
    banner.setAttribute("data-mode", mode);
    info.replaceChildren(
      ...(open
        ? [
            el(doc, "p", {}, el(doc, "strong", {}, tr.openMode.badge)),
            // Without a provider "goes to your provider" would not be true.
            el(doc, "p", {}, provider ? tr.openMode.badgeLine : tr.openMode.noProvider),
          ]
        : []),
    );
    way.replaceChildren(...(open ? [back] : []));
    const secure = modeBadge(doc, mode);
    slot.replaceChildren(...(secure ? [secure] : []));
    if (elsewhere !== (open && provider)) {
      elsewhere = !elsewhere;
      control.onSide?.();
    }
  };

  const control: ModeControl = {
    banner,
    slot,
    onChange: null,
    onSide: null,
    providerChanged() {
      if (elsewhere) control.onSide?.();
    },
    current: () => mode,
    show(status) {
      if (status.mode !== mode) note.textContent = "";
      provider = status.openMode.provider;
      paint(status.mode);
    },
    async enter() {
      await bridge.openModeOn(tr.openMode.version);
      // A provider saved earlier answers again.
      provider = await bridge.status().then(
        (status) => status.openMode.provider,
        () => false,
      );
      note.textContent = "";
      paint("open");
      control.onChange?.();
    },
    async leave() {
      note.textContent = "";
      try {
        const warning = await bridge.openModeOff();
        provider = false;
        paint("secure");
        control.onChange?.();
        note.textContent = warning ?? tr.openMode.returned;
        note.focus();
      } catch (error) {
        note.textContent = problem(error);
      }
    },
  };
  return control;
}
