/**
 * Shows one model answer that arrives piece by piece. Finished blocks are never
 * touched again and the last one is patched in place, so nothing jumps and a
 * selection or a focused link survives the next piece.
 */
import { el } from "../components/dom.ts";
import { confirmLink } from "./link.ts";
import { parseBlocks, type VNode } from "./markdown.ts";

export type MarkdownView = {
  element: HTMLElement;
  append(piece: string): void;
  /** Renders what is still waiting. */
  finish(): void;
};

export function createMarkdownView(
  doc: Document,
  options: {
    /** Called only after the user confirmed the address, always `http` or `https`. */
    openLink: (href: string) => void;
    schedule?: (render: () => void) => void;
  },
): MarkdownView {
  const element = el(doc, "div", { class: "markdown" });
  const schedule = options.schedule ?? ((render) => void requestAnimationFrame(render));
  let source = "";
  let committed = 0; // characters of `source` whose blocks are final
  let done = 0; // blocks in the DOM for those characters
  let tail: VNode[] = [];
  let waiting = false;

  element.addEventListener("click", (event) => {
    for (let node = event.target as HTMLElement | null; node && node !== element; node = node.parentNode as HTMLElement) {
      const href = node.getAttribute?.("data-href");
      if (!href) continue;
      void confirmLink(doc, href, node.getAttribute("data-written") ?? href).then((open) => {
        if (open) options.openLink(href);
      });
      return;
    }
  });

  function render() {
    waiting = false;
    const lines = source.slice(committed).split("\n");
    const complete = lines.length - 1;
    const blocks = parseBlocks(lines.map((line) => (line.endsWith("\r") ? line.slice(0, -1) : line)));
    for (let i = 0; i < blocks.length; i++) {
      const node = blocks[i].node;
      if (i < tail.length) patch(doc, element.childNodes[done + i], tail[i], node);
      else element.appendChild(create(doc, node));
    }
    while (element.childNodes.length > done + blocks.length) (element.childNodes[element.childNodes.length - 1] as ChildNode).remove();

    // A block is final once the next one has begun. That needs the next block's
    // first line and the line after it, which could still make it a table.
    let keep = blocks.length - 1;
    while (keep > 0 && blocks[keep].line + 1 >= complete) keep--;
    if (keep > 0) {
      for (let line = 0; line < blocks[keep].line; line++) committed += lines[line].length + 1;
      done += keep;
    }
    tail = blocks.slice(Math.max(keep, 0)).map((block) => block.node);
  }

  return {
    element,
    append(piece) {
      source += piece;
      if (waiting) return;
      waiting = true;
      schedule(() => {
        if (waiting) render();
      });
    },
    finish: render,
  };
}

function create(doc: Document, node: VNode | string): Node {
  if (typeof node === "string") return doc.createTextNode(node);
  const element = doc.createElement(node.tag);
  for (const [name, value] of Object.entries(node.attrs)) element.setAttribute(name, value);
  for (const child of node.children) element.appendChild(create(doc, child));
  return element;
}

function patch(doc: Document, dom: Node, before: VNode | string, after: VNode | string): void {
  if (typeof before === "string" && typeof after === "string") {
    if (before === after) return;
    const text = dom as Text;
    if (after.startsWith(before)) text.appendData(after.slice(before.length));
    else text.data = after;
    return;
  }
  if (typeof before === "string" || typeof after === "string" || before.tag !== after.tag) {
    (dom as ChildNode).replaceWith(create(doc, after));
    return;
  }
  const element = dom as Element;
  for (const name of Object.keys(before.attrs)) if (!(name in after.attrs)) element.removeAttribute(name);
  for (const [name, value] of Object.entries(after.attrs)) {
    if (before.attrs[name] !== value) element.setAttribute(name, value);
  }
  for (let i = 0; i < after.children.length; i++) {
    if (i < before.children.length) patch(doc, element.childNodes[i], before.children[i], after.children[i]);
    else element.appendChild(create(doc, after.children[i]));
  }
  while (element.childNodes.length > after.children.length) element.childNodes[element.childNodes.length - 1].remove();
}
