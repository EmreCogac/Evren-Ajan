import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { portalBlock } from "../components/portal.ts";
import { tr } from "../i18n/tr.ts";
import { type Section } from "./shared.ts";

/** About the program, and how to support it. No forum or vote address is known, so none is given. */
export function aboutSection({ doc, bridge }: Section): [string, Node[]] {
  const text = tr.settings.about;
  const version = el(doc, "p", { class: "hint", role: "status" });
  bridge.appInfo().then(
    (info) => (version.textContent = text.version(info.version)),
    () => (version.textContent = tr.start.failed),
  );
  return [
    text.title,
    [
      notice(doc, tr.unofficial),
      ...[tr.about.purpose, tr.about.privacy, tr.about.free, tr.about.licence].map((line) => el(doc, "p", {}, line)),
      version,
      el(doc, "h2", {}, text.supportTitle),
      el(doc, "p", {}, text.unofficial),
      el(doc, "p", {}, text.how),
      el(doc, "ul", {}, ...text.places.map((place) => el(doc, "li", {}, place))),
      el(doc, "p", {}, text.missing),
      ...portalBlock(doc, bridge),
    ],
  ];
}
