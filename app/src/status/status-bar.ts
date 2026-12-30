import type { Bridge, Status } from "../bridge.ts";
import { el } from "../components/dom.ts";
import { modeBadge } from "../components/mode-badge.ts";
import { tr } from "../i18n/tr.ts";

export type StatusBar = {
  element: HTMLElement;
  /** Call after each answer. */
  refresh(): Promise<void>;
};

/** Only values with a known source are shown: no quota number means no quota line. */
export function createStatusBar(
  doc: Document,
  bridge: Bridge,
  status: Status,
  slot?: HTMLElement,
  mark?: HTMLElement,
): StatusBar {
  const quota = el(doc, "p", { class: "quota", role: "status" });
  // With a slot the mode can change while the bar stays.
  const badge = slot ?? modeBadge(doc, status.mode);
  const element = el(doc, "div", { class: "status-bar", role: "group", "aria-label": tr.status.label });
  if (badge) element.appendChild(badge);
  if (mark) element.appendChild(mark);
  element.appendChild(quota);
  let latest = 0;

  return {
    element,
    async refresh() {
      const mine = ++latest;
      let remaining: number | null = null;
      try {
        remaining = (await bridge.quota()).remainingTokens;
      } catch {
        // An old number would be wrong, so the line goes.
      }
      if (mine !== latest) return;
      const known = typeof remaining === "number" && Number.isSafeInteger(remaining) && remaining >= 0;
      quota.textContent = known ? tr.status.remaining(remaining!) : "";
    },
  };
}
