import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { tr } from "../i18n/tr.ts";
import { actions, alert, confirm, problem, type Section } from "./shared.ts";

export function keySection({ doc, bridge, status, onChangeKey, onSignedOut }: Section): [string, Node[]] {
  const text = tr.settings.key;
  const signedIn = status().signedIn;
  const error = alert(doc);
  const remove = button(doc, text.remove, async () => {
    if (!(await confirm(doc, text.removeTitle, [text.removeBody], text.removeConfirm))) return;
    error.textContent = "";
    await bridge.keyDelete().then(onSignedOut, (failure) => (error.textContent = problem(failure)));
  });
  return [
    text.title,
    [
      el(doc, "p", {}, signedIn ? text.present : text.absent),
      error,
      actions(doc, button(doc, text.change, onChangeKey, "primary"), ...(signedIn ? [remove] : [])),
    ],
  ];
}
