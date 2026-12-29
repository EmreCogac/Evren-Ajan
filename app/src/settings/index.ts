/** The settings: a list of sections, one level deep. */
import type { Bridge, Status } from "../bridge.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { tr } from "../i18n/tr.ts";
import { aboutSection } from "./about.ts";
import { keySection } from "./key.ts";
import { memorySection } from "./memory.ts";
import { privacySection } from "./privacy.ts";
import { actions, type Section } from "./shared.ts";
import { skillsSection } from "./skills.ts";

export type SettingsOptions = {
  bridge: Bridge;
  status: Status;
  show: (content: Node[]) => void;
  /** Gets the status as the settings left it. */
  onBack: (status: Status) => void;
  onChangeKey: () => void;
  /** The key was deleted. */
  onSignedOut: () => void;
};

const SECTIONS = {
  privacy: privacySection,
  memory: memorySection,
  skills: skillsSection,
  key: keySection,
  about: aboutSection,
};

export function openSettings(doc: Document, options: SettingsOptions): void {
  const { show } = options;
  let status = options.status;
  const context: Section = {
    doc,
    bridge: options.bridge,
    status: () => status,
    setStatus: (next) => (status = next),
    onChangeKey: options.onChangeKey,
    onSignedOut: options.onSignedOut,
  };

  const open = (name: keyof typeof SECTIONS) => {
    const [title, content] = SECTIONS[name](context);
    show([el(doc, "h1", {}, title), ...content, actions(doc, button(doc, tr.back, menu))]);
  };

  const menu = () => {
    const names = Object.keys(SECTIONS) as (keyof typeof SECTIONS)[];
    const items = names.map((name) => {
      const [label, hint] = tr.settings.sections[name];
      return el(doc, "li", {}, button(doc, label, () => open(name)), el(doc, "p", { class: "hint" }, hint));
    });
    show([
      el(doc, "h1", {}, tr.settings.title),
      el(doc, "ul", { class: "menu" }, ...items),
      actions(doc, button(doc, tr.back, () => options.onBack(status))),
    ]);
  };
  menu();
}
