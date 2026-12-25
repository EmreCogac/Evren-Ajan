import { el } from "./dom.ts";

export type ButtonKind = "primary" | "secondary" | "link";

/**
 * A button that runs one action at a time. While it runs it is only marked
 * `aria-disabled`, because a really disabled button would lose keyboard focus.
 */
export function button(
  doc: Document,
  label: string,
  onPress: () => unknown,
  kind: ButtonKind = "secondary",
): HTMLButtonElement {
  const element = el(doc, "button", { type: "button", class: kind }, label);
  let running = false;
  element.addEventListener("click", () => {
    if (running) return;
    running = true;
    const release = () => {
      running = false;
      element.removeAttribute("aria-disabled");
    };
    const result = onPress();
    if (result instanceof Promise) {
      element.setAttribute("aria-disabled", "true");
      // The action shows its own errors.
      result.then(release, release);
    } else {
      release();
    }
  });
  return element;
}
