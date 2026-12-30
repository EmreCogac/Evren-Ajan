/** The screen helper: what it does, its switch and the programs it may work in. */
import type { ScreenStatus, ScreenWindow } from "../bridge.ts";
import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el } from "../components/dom.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { actions, alert, heading, load, problem, type Section } from "./shared.ts";

export function screenSection({ doc, bridge, screen }: Section): [string, Node[]] {
  const text = tr.screen;
  const body = el(doc, "div");
  const error = alert(doc);

  /** Runs a change and shows what the core says came of it. */
  const change = async (run: () => Promise<ScreenStatus | null>) => {
    error.textContent = "";
    try {
      const next = await run();
      if (next) render(next).focus();
    } catch (failure) {
      error.textContent = problem(failure);
    }
  };

  const turnOn = async () => {
    const answer = await openDialog(doc, {
      title: text.warningTitle,
      content: text.warning.map((line) => el(doc, "p", {}, line)),
      dismiss: tr.cancel,
      actions: [{ label: text.confirm, value: "yes" }],
    });
    if (answer === "yes") await change(() => bridge.screenSet(true));
  };

  const offer = (window: ScreenWindow) => {
    const add = button(doc, text.add, () => change(() => bridge.screenAdd(window.id)));
    add.setAttribute("aria-label", text.addNamed(window.program));
    return el(
      doc,
      "li",
      { class: "record" },
      el(doc, "h3", {}, window.program),
      el(doc, "p", { class: "note" }, window.title),
      window.refusal !== null
        ? el(doc, "p", { class: "hint" }, window.refusal)
        : window.added
          ? el(doc, "p", { class: "hint" }, text.added)
          : add,
    );
  };

  const choose = async (into: HTMLElement) => {
    error.textContent = "";
    await load(doc, into, () => bridge.screenWindowList(), (windows) =>
      into.replaceChildren(
        el(doc, "p", { class: "hint" }, windows.length ? text.windowsHint : text.noneOpen),
        el(doc, "ul", { class: "records" }, ...windows.map(offer)),
      ),
    );
  };

  function render(status: ScreenStatus): HTMLElement {
    screen.show(status.available && status.enabled);
    const title = heading(doc, "h2", status.enabled ? text.on : text.off);
    if (!status.available) {
      const none = heading(doc, "h2", text.unavailable);
      body.replaceChildren(none);
      return none;
    }
    const programs = status.programs.map(({ id, name, path }) => {
      const remove = button(doc, text.remove, () => change(() => bridge.screenRemove(id)));
      remove.setAttribute("aria-label", text.removeNamed(name));
      return el(
        doc,
        "li",
        { class: "row" },
        el(doc, "span", {}, el(doc, "strong", {}, name), el(doc, "span", { class: "folder-path" }, ` ${path}`)),
        remove,
      );
    });
    const windows = el(doc, "div");
    const toggle = status.enabled
      ? button(doc, text.turnOff, () => change(() => bridge.screenSet(false)), "primary")
      : button(doc, text.turnOn, turnOn);
    body.replaceChildren(
      title,
      status.locked ? notice(doc, status.explanation, "warning") : el(doc, "p", {}, status.explanation),
      ...(status.nextChat ? [el(doc, "p", { class: "hint" }, tr.settings.nextChat)] : []),
      ...(status.locked ? [] : [actions(doc, toggle)]),
      el(doc, "h2", {}, text.programs),
      programs.length ? el(doc, "ul", { class: "records" }, ...programs) : el(doc, "p", {}, text.noPrograms),
      ...(status.locked
        ? []
        : [
            actions(
              doc,
              button(doc, text.fromOpen, () => choose(windows)),
              button(doc, text.fromFile, () => change(() => bridge.screenPick())),
            ),
            windows,
          ]),
    );
    return title;
  }

  void load(doc, body, () => bridge.screenStatus(), render);

  return [tr.settings.sections.screen[0], [el(doc, "p", {}, text.intro), body, error]];
}
