/** Text is only ever set through `textContent`, never parsed as HTML. */
export function paragraph(doc: Document, text: string, className = ""): HTMLElement {
  const element = doc.createElement("p");
  element.textContent = text;
  element.className = className;
  return element;
}
