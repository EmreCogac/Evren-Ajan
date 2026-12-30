/** Line icons drawn here, so that nothing is loaded and no logo is used. */
import { svg } from "./dom.ts";

const PATHS = {
  plus: "M12 5v14M5 12h14",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  sliders: "M4 7h10M18 7h2M4 17h4M12 17h8M16 4v6M10 14v6",
  info: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18zM12 11v6M12 7.5v.5",
  key: "M8 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8zM12 12h9M18 12v4M21 12v3",
  menu: "M4 6h16M4 12h16M4 18h16",
  chevron: "M9 6l6 6-6 6",
  send: "M12 19V5M6 11l6-6 6 6",
  stop: "M7 7h10v10H7z",
  done: "M5 13l4 4 10-11",
  started: "M12 3a9 9 0 1 0 9 9M12 8v4l3 2",
  failed: "M6 6l12 12M18 6L6 18",
  denied: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18zM6 6l12 12",
  interrupted: "M9 6v12M15 6v12",
};

export type IconName = keyof typeof PATHS;

/** Decoration only: the words next to it say the same. */
export function icon(doc: Document, name: IconName): SVGElement {
  return svg(
    doc,
    "svg",
    { class: "icon", viewBox: "0 0 24 24", "aria-hidden": "true", focusable: "false" },
    svg(doc, "path", { d: PATHS[name] }),
  );
}
