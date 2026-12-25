/** Small drawings made here, so that nothing is loaded and no logo is used. */
import { svg } from "../components/dom.ts";

export type PictureName = "welcome" | "getKey" | "paste" | "terms" | "memory" | "finish";

type Shape = [string, Record<string, string>];

const box = (x: number, y: number, width: number, height: number): Shape => [
  "rect",
  { x: `${x}`, y: `${y}`, width: `${width}`, height: `${height}`, rx: "4" },
];
const path = (d: string): Shape => ["path", { d }];
const circle = (cx: number, cy: number, r: number): Shape => ["circle", { cx: `${cx}`, cy: `${cy}`, r: `${r}` }];
const computer: Shape[] = [box(10, 20, 50, 36), path("M22 66h26M35 56v10")];
const cloud = path("M120 56h38a12 12 0 0 0 2-24a18 18 0 0 0-34-4a14 14 0 0 0-6 28z");

const SHAPES: Record<PictureName, Shape[]> = {
  welcome: [...computer, path("M70 42h38M100 34l8 8-8 8"), cloud],
  getKey: [box(20, 8, 160, 72), path("M20 24h160"), circle(30, 16, 2), circle(40, 16, 2), circle(78, 52, 12), path("M90 52h44M122 52v12M134 52v10")],
  paste: [box(14, 30, 120, 30), circle(34, 45, 4), circle(52, 45, 4), circle(70, 45, 4), circle(88, 45, 4), box(146, 42, 36, 28), path("M154 42v-8a10 10 0 0 1 20 0v8")],
  terms: [box(55, 6, 90, 78), path("M68 22h64M68 34h64M68 46h44"), box(68, 60, 14, 14), path("M71 67l4 4 9-11M90 67h40")],
  memory: [box(60, 8, 80, 74), path("M74 8v74M86 28h40M86 42h40M86 56h26")],
  finish: [...computer, path("M70 42h40"), cloud, circle(90, 68, 12), path("M84 68l4 4 8-9")],
};

export function picture(doc: Document, name: PictureName, text: string): SVGElement {
  return svg(
    doc,
    "svg",
    { class: "picture", viewBox: "0 0 200 90", role: "img", "aria-label": text },
    ...SHAPES[name].map(([tag, attributes]) => svg(doc, tag, attributes)),
  );
}
