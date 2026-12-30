/** The saved user name and password of the proxy: enter, replace or delete. */
import type { ProxyStatus } from "../bridge.ts";
import { button } from "../components/button.ts";
import { el } from "../components/dom.ts";
import { openProxyDialog } from "../components/proxy-dialog.ts";
import { tr } from "../i18n/tr.ts";
import { actions, alert, confirm, live, load, problem, type Section } from "./shared.ts";

export function proxySection({ doc, bridge }: Section): [string, Node[]] {
  const text = tr.proxy;
  const body = el(doc, "div");
  const done = live(doc);
  const error = alert(doc);

  const render = ({ needed, saved }: ProxyStatus) => {
    const buttons: Node[] = [];
    if (needed) {
      const enter = async () => {
        done.textContent = error.textContent = "";
        if (!(await openProxyDialog(doc, bridge))) return;
        done.textContent = text.saved;
        await refresh();
      };
      buttons.push(button(doc, saved ? text.change : text.open, enter, "primary"));
    }
    if (saved) {
      const remove = async () => {
        if (!(await confirm(doc, text.removeTitle, [text.removeBody], text.remove))) return;
        done.textContent = error.textContent = "";
        try {
          await bridge.proxyDelete();
        } catch (failure) {
          error.textContent = problem(failure);
          return;
        }
        done.textContent = text.removed;
        await refresh();
      };
      buttons.push(button(doc, text.remove, remove));
    }
    body.replaceChildren(
      el(doc, "p", {}, saved ? text.present : text.absent),
      ...(needed ? [el(doc, "p", { class: "hint" }, text.kept)] : [el(doc, "p", {}, text.unused)]),
      actions(doc, ...buttons),
    );
  };

  const refresh = () => load(doc, body, () => bridge.proxyStatus(), render);
  void refresh();

  return [text.section[0], [body, done, error]];
}
