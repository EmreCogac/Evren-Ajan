import { el, nextId } from "./dom.ts";

export type Field = {
  element: HTMLElement;
  input: HTMLInputElement;
  setError(text: string | null): void;
};

export function textField(
  doc: Document,
  options: { label: string; hint?: string; secret?: boolean },
): Field {
  const id = nextId("field");
  const input = el(doc, "input", {
    id,
    type: options.secret ? "password" : "text",
    autocomplete: "off",
    spellcheck: "false",
    autocapitalize: "off",
  });
  const error = el(doc, "p", { id: `${id}-error`, class: "field-error", role: "alert" });
  const element = el(doc, "div", { class: "field" }, el(doc, "label", { for: id }, options.label));
  const describedBy: string[] = [];
  if (options.hint) {
    element.appendChild(el(doc, "p", { id: `${id}-hint`, class: "hint" }, options.hint));
    describedBy.push(`${id}-hint`);
  }
  element.appendChild(input);
  element.appendChild(error);

  const setError = (text: string | null) => {
    error.textContent = text ?? "";
    if (text) {
      input.setAttribute("aria-invalid", "true");
      input.setAttribute("aria-describedby", [...describedBy, error.id].join(" "));
    } else {
      input.removeAttribute("aria-invalid");
      if (describedBy.length) input.setAttribute("aria-describedby", describedBy.join(" "));
      else input.removeAttribute("aria-describedby");
    }
  };
  setError(null);
  return { element, input, setError };
}
