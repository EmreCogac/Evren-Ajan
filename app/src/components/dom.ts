/** Builds an element. Strings become text nodes, so they are never parsed as markup. */
export function el<K extends keyof HTMLElementTagNameMap>(
  doc: Document,
  tag: K,
  attributes: Record<string, string> = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const element = doc.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    element.setAttribute(name, value);
  }
  for (const child of children) {
    element.appendChild(typeof child === "string" ? doc.createTextNode(child) : child);
  }
  return element;
}

const SVG = "http://www.w3.org/2000/svg";

export function svg(doc: Document, tag: string, attributes: Record<string, string> = {}, ...children: Node[]): SVGElement {
  const element = doc.createElementNS(SVG, tag) as SVGElement;
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  for (const child of children) element.appendChild(child);
  return element;
}

let lastId = 0;

export function nextId(prefix: string): string {
  lastId += 1;
  return `${prefix}-${lastId}`;
}
