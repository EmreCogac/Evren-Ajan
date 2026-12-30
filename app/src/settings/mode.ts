import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { providerPanel } from "./provider.ts";
import { actions, alert, heading, problem, type Section } from "./shared.ts";

/** Listed only in a build that has Open Mode. Going there needs the warning read. */
export function modeSection(section: Section): [string, Node[]] {
  const { doc, status, mode } = section;
  const text = tr.openMode;
  const body = el(doc, "div");
  const error = alert(doc);

  const ask = async () => {
    error.textContent = "";
    const answer = await openDialog(doc, {
      title: text.title,
      content: [...text.body, text.afterwards].map((line) => el(doc, "p", {}, line)),
      dismiss: text.stay,
      actions: [{ label: text.confirm, value: "yes" }],
    });
    if (answer !== "yes") return;
    try {
      await mode.enter();
    } catch (failure) {
      error.textContent = problem(failure);
    }
  };

  const paint = () => {
    const open = mode.current() === "open";
    const now = heading(doc, "h2", open ? text.openNow : text.secureNow);
    const provider = providerPanel(section, open);
    if (open) {
      body.replaceChildren(now, actions(doc, button(doc, text.leave, () => mode.leave(), "primary")), provider);
    } else if (status().openMode.locked) {
      const locked = notice(doc, text.locked);
      locked.setAttribute("id", "open-mode-locked");
      const enter = button(doc, text.enter, () => {});
      enter.setAttribute("disabled", "");
      enter.setAttribute("aria-describedby", "open-mode-locked");
      body.replaceChildren(now, locked, actions(doc, enter), provider);
    } else {
      body.replaceChildren(now, actions(doc, button(doc, text.enter, ask)), provider);
    }
    return now;
  };
  paint();
  mode.onChange = () => paint().focus();

  return [text.section[0], [body, error]];
}
