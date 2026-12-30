/**
 * Says where the screen helper is working and stops it. The bar stays at the
 * bottom of the window while scrolling, so it never covers the mode banner.
 */
import type { Bridge, ScreenUse } from "../bridge.ts";
import { tr } from "../i18n/tr.ts";
import { button } from "./button.ts";
import { el } from "./dom.ts";

export type ScreenIndicator = {
  /** Goes below every screen. Empty and hidden unless a screen tool is running. */
  bar: HTMLElement;
  /** Goes in the status bar: a mark while the helper is on and idle. */
  mark: HTMLElement;
  readonly active: boolean;
  /** Takes over what the core reports. */
  show(enabled: boolean): void;
  refresh(): Promise<void>;
  begin(use: ScreenUse, stop: () => void): void;
  /** A stop was asked for; the bar stays until the core confirms it. */
  stopping(): void;
  stopFailed(again: () => void): void;
  end(): void;
  /** As the Stop button. */
  stop(): void;
};

export function createScreenIndicator(doc: Document, bridge: Bridge): ScreenIndicator {
  const text = tr.screen.indicator;
  const info = el(doc, "div", { role: "status" });
  let onStop: (() => void) | null = null;
  let enabled = false;
  const stopButton = button(doc, text.stop, () => control.stop(), "primary");
  const bar = el(doc, "div", { class: "screen-bar", hidden: "" }, info);
  const mark = el(doc, "div", { class: "screen-slot" });

  const lines = (...parts: string[]) =>
    info.replaceChildren(
      el(doc, "p", {}, el(doc, "strong", {}, text.title)),
      ...parts.map((part) => el(doc, "p", {}, part)),
    );
  const paintMark = () =>
    mark.replaceChildren(...(enabled && !onStop ? [el(doc, "p", { class: "screen-mark" }, text.mark)] : []));
  const where = (program: string | null) => (program === null ? text.listing : text.program(program));

  const control: ScreenIndicator = {
    bar,
    mark,
    get active() {
      return onStop !== null;
    },
    show(next) {
      enabled = next;
      paintMark();
    },
    async refresh() {
      try {
        const status = await bridge.screenStatus();
        control.show(status.available && status.enabled);
      } catch {
        // Without an answer nothing is claimed.
      }
    },
    begin(use, stop) {
      onStop = stop;
      lines(where(use.program), use.kind === "act" ? text.acting : text.reading);
      bar.appendChild(stopButton);
      bar.removeAttribute("hidden");
      paintMark();
    },
    stopping() {
      if (onStop) lines(text.stopping);
    },
    stopFailed(again) {
      if (!onStop) return;
      onStop = again;
      lines(text.stopFailed);
    },
    end() {
      onStop = null;
      info.replaceChildren();
      stopButton.remove();
      bar.setAttribute("hidden", "");
      paintMark();
    },
    stop() {
      onStop?.();
    },
  };
  return control;
}
