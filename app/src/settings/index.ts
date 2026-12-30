/** The settings: a list of sections, one level deep. */
import type { Status } from "../bridge.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import type { ModeControl } from "../components/mode-badge.ts";
import { icon } from "../components/icons.ts";
import type { ScreenIndicator } from "../components/screen-indicator.ts";
import { tr } from "../i18n/tr.ts";
import { aboutSection } from "./about.ts";
import { keySection } from "./key.ts";
import { memorySection } from "./memory.ts";
import { modeSection } from "./mode.ts";
import { privacySection } from "./privacy.ts";
import { proxySection } from "./proxy.ts";
import { screenSection } from "./screen.ts";
import { actions, type Section, type SettingsBridge } from "./shared.ts";
import { skillsSection } from "./skills.ts";

export type SettingsOptions = {
  bridge: SettingsBridge;
  status: Status;
  mode: ModeControl;
  screen: ScreenIndicator;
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
  screen: screenSection,
  key: keySection,
  about: aboutSection,
  proxy: proxySection,
  mode: modeSection,
};

export function openSettings(doc: Document, options: SettingsOptions): void {
  const { show } = options;
  let status = options.status;
  const context: Section = {
    doc,
    bridge: options.bridge,
    status: () => status,
    mode: options.mode,
    screen: options.screen,
    setStatus: (next) => (status = next),
    onChangeKey: options.onChangeKey,
    onSignedOut: options.onSignedOut,
  };

  const open = (name: keyof typeof SECTIONS) => {
    const [title, content] = SECTIONS[name](context);
    show([el(doc, "h1", {}, title), ...content, actions(doc, button(doc, tr.back, menu))]);
  };

  const item = (name: keyof typeof SECTIONS, [label, hint]: readonly string[]) => {
    const row = button(doc, label, () => open(name));
    row.appendChild(icon(doc, "chevron"));
    return el(doc, "li", {}, row, el(doc, "p", { class: "hint" }, hint));
  };

  const menu = () => {
    const names = Object.keys(tr.settings.sections) as (keyof typeof tr.settings.sections)[];
    const list = el(doc, "ul", { class: "menu" }, ...names.map((name) => item(name, tr.settings.sections[name])));
    // A public build has no such thing as Open Mode.
    if (status.openMode.available) list.appendChild(item("mode", tr.openMode.section));
    // Only where there is a proxy that takes a password, or one is still saved.
    const addProxy = () => list.appendChild(item("proxy", tr.proxy.section));
    options.bridge.proxyStatus().then(({ needed, saved }) => {
      if (needed || saved) addProxy();
    }, addProxy);
    show([
      el(doc, "h1", {}, tr.settings.title),
      list,
      actions(doc, button(doc, tr.back, () => options.onBack(status))),
    ]);
  };
  menu();
}
