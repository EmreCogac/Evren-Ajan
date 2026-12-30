// A small DOM for tests. It has no HTML parser, so markup can never appear from a string.
class Node {
  parentNode = null;
  childNodes = [];

  appendChild(child) {
    return this.insertBefore(child, null);
  }

  insertBefore(child, reference) {
    child.remove();
    const at = reference ? this.childNodes.indexOf(reference) : this.childNodes.length;
    this.childNodes.splice(at, 0, child);
    child.parentNode = this;
    return child;
  }

  remove() {
    if (!this.parentNode) return;
    this.parentNode.childNodes.splice(this.parentNode.childNodes.indexOf(this), 1);
    this.parentNode = null;
  }

  replaceWith(node) {
    this.parentNode.insertBefore(node, this);
    this.remove();
  }

  replaceChildren(...children) {
    for (const child of [...this.childNodes]) child.remove();
    for (const child of children) this.appendChild(child);
  }

  get textContent() {
    return this.childNodes.map((child) => child.textContent).join("");
  }

  set textContent(value) {
    this.replaceChildren(...(value === "" ? [] : [new Text(value)]));
  }

  /** Every node below this one, depth first. */
  all() {
    return this.childNodes.flatMap((child) => [child, ...child.all()]);
  }
}

class Text extends Node {
  nodeType = 3;

  constructor(data) {
    super();
    this.data = String(data);
  }

  appendData(more) {
    this.data += more;
  }

  get textContent() {
    return this.data;
  }

  set textContent(value) {
    this.data = value;
  }
}

class Element extends Node {
  nodeType = 1;
  attributes = new Map();
  listeners = new Map();
  open = false;
  value = "";
  checked = false;

  constructor(tag, document) {
    super();
    this.tagName = tag.toUpperCase();
    this.ownerDocument = document;
  }

  get textContent() {
    return super.textContent;
  }

  set textContent(value) {
    super.textContent = value;
  }

  get id() {
    return this.getAttribute("id") ?? "";
  }

  setAttribute(name, value) {
    this.attributes.set(name, String(value));
  }

  getAttribute(name) {
    return this.attributes.get(name) ?? null;
  }

  removeAttribute(name) {
    this.attributes.delete(name);
  }

  addEventListener(type, listener) {
    this.listeners.set(type, [...(this.listeners.get(type) ?? []), listener]);
  }

  dispatch(type, target = this, more = {}) {
    for (let node = this; node; node = node.parentNode) {
      for (const listener of node.listeners?.get(type) ?? []) listener({ target, type, ...more });
      if (type !== "click") break;
    }
  }

  click() {
    this.dispatch("click");
  }

  focus() {
    this.ownerDocument.activeElement = this;
  }

  showModal() {
    this.open = true;
  }

  close() {
    this.open = false;
    this.dispatch("close");
  }

  querySelector(tag) {
    return this.find(tag)[0] ?? null;
  }

  find(tag) {
    return this.all().filter((node) => node.tagName === tag.toUpperCase());
  }
}

export function fakeDocument() {
  const document = {
    activeElement: null,
    createElement: (tag) => new Element(tag, document),
    createElementNS: (namespace, tag) => new Element(tag, document),
    createTextNode: (data) => new Text(data),
  };
  document.body = document.createElement("body");
  const listeners = [];
  document.addEventListener = (type, listener) => listeners.push([type, listener]);
  /** A key pressed somewhere in the window. */
  document.press = (key, more = {}) => {
    for (const [type, listener] of listeners) if (type === "keydown") listener({ type, key, ...more });
  };
  return document;
}

/** Lets pending promise callbacks run. */
export const settle = () => new Promise((resolve) => setImmediate(resolve));
