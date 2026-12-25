import { startApp } from "../src/app.ts";
import { fakeDocument, settle } from "./dom.mjs";
import { fakeBridge } from "./fake-bridge.mjs";

const FOCUSABLE = new Set(["BUTTON", "INPUT", "SUMMARY"]);

export async function open(state, prepare) {
  const fake = fakeBridge(state);
  prepare?.(fake);
  const doc = fakeDocument();
  const root = doc.createElement("main");
  await startApp(doc, root, fake.bridge);
  await settle();
  const app = {
    ...fake,
    doc,
    root,
    text: () => root.textContent,
    heading: () => root.querySelector("h1")?.textContent,
    button: (label) => root.find("button").find((b) => b.textContent === label),
    async press(label) {
      const found = app.button(label);
      if (!found) throw new Error(`no button "${label}" on "${app.heading()}"`);
      found.click();
      await settle();
    },
    box: () => root.find("input").find((i) => i.getAttribute("type") === "checkbox"),
    keyField: () => root.find("input").find((i) => i.getAttribute("type") !== "checkbox"),
    /** What the Tab key would visit, in order. */
    tabOrder: () =>
      root
        .all()
        .filter((n) => FOCUSABLE.has(n.tagName) || n.getAttribute?.("tabindex") === "0")
        .map((n) => (n.tagName === "INPUT" ? n.getAttribute("type") : n.getAttribute("aria-label") || n.textContent)),
    /** Every text and attribute on the page, where a secret must never be. */
    dump: () =>
      [doc.body, root]
        .flatMap((top) => [top, ...top.all()])
        .map((n) => (n.data ?? [...(n.attributes?.values() ?? [])].join(" ")))
        .join(" "),
  };
  return app;
}
