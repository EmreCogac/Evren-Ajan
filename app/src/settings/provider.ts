/** The one other provider of Open Mode: add, test, delete. The key only goes to the core. */
import type { ProviderForm, ProviderInfo, ProviderKind } from "../bridge.ts";
import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el, nextId } from "../components/dom.ts";
import { textField } from "../components/field.ts";
import { tr } from "../i18n/tr.ts";
import { actions, alert, confirm, heading, live, problem, type Section } from "./shared.ts";

/** Outside Open Mode only a saved provider shows, so that it can be deleted. */
export function providerPanel(section: Section, open: boolean): HTMLElement {
  const { doc, bridge, mode } = section;
  const text = tr.provider;
  const panel = el(doc, "div");
  const body = el(doc, "div");
  const done = live(doc);
  const error = alert(doc);
  panel.appendChild(body);
  panel.appendChild(done);
  panel.appendChild(error);

  const say = (message = "", failure = "") => {
    done.textContent = message;
    error.textContent = failure;
  };

  /** Takes over what the core now does, and shows the saved provider again. */
  const changed = async (message: string) => {
    const status = await bridge.status();
    section.setStatus(status);
    mode.show(status);
    mode.providerChanged();
    await refresh();
    say(message);
  };

  const remove = button(doc, text.remove, async () => {
    if (!(await confirm(doc, text.removeTitle, [text.removeBody], text.remove))) return;
    say();
    try {
      await bridge.providerDelete();
      await changed(text.removed);
    } catch (failure) {
      say("", problem(failure));
    }
  });

  const current = (saved: ProviderInfo) => el(doc, "p", {}, text.current(saved.host, saved.model));

  const form = (saved: ProviderInfo | null): Node[] => {
    const group = nextId("kind");
    const radio = (kind: ProviderKind) => {
      const id = `${group}-${kind}`;
      const input = el(doc, "input", { type: "radio", name: group, id, value: kind });
      input.checked = kind === (saved?.kind ?? "openai");
      return { input, row: el(doc, "p", { class: "check" }, input, el(doc, "label", { for: id }, text.kinds[kind])) };
    };
    const first = radio("openai");
    const second = radio("anthropic");
    const kinds = el(doc, "fieldset", {}, el(doc, "legend", {}, text.kind), first.row, second.row);

    const address = textField(doc, { label: text.address, hint: text.addressHint });
    const key = textField(doc, {
      label: text.key,
      hint: saved?.hasKey ? `${text.keyHint} ${text.keyKept}` : text.keyHint,
      secret: true,
    });
    const model = textField(doc, { label: text.model, hint: text.modelHint });
    address.input.value = saved?.address ?? "";
    model.input.value = saved?.model ?? "";

    const listId = nextId("models");
    const list = el(doc, "select", { id: listId });
    const found = el(doc, "div", { class: "field" }, el(doc, "label", { for: listId }, text.found), list);
    found.setAttribute("hidden", "");
    list.addEventListener("change", () => {
      if (list.value) model.input.value = list.value;
    });

    /** What was typed, once the user has seen and confirmed where it goes. */
    const confirmed = async (): Promise<ProviderForm | null> => {
      say();
      address.setError(address.input.value.trim() ? null : text.empty);
      if (!address.input.value.trim()) return null;
      const typed = address.input.value;
      const { host, lookalike } = await bridge.providerPreview(typed);
      const answer = await openDialog(doc, {
        title: text.confirmTitle,
        content: [
          el(doc, "p", {}, text.confirmBody),
          el(doc, "p", {}, el(doc, "strong", {}, host)),
          ...(lookalike ? [el(doc, "p", { class: "field-error" }, text.lookalike)] : []),
        ],
        dismiss: tr.cancel,
        actions: [{ label: text.confirm, value: "yes" }],
      });
      if (answer !== "yes") return null;
      const kind: ProviderKind = second.input.checked ? "anthropic" : "openai";
      return { kind, address: typed, key: key.input.value, host };
    };

    let busy = false;
    const once = async (work: () => Promise<void>) => {
      if (busy) return;
      busy = true;
      try {
        await work();
      } catch (failure) {
        say("", problem(failure));
      }
      busy = false;
    };

    const test = () =>
      once(async () => {
        const typed = await confirmed();
        if (!typed) return;
        say(text.testing);
        const models = await bridge.providerTest(typed);
        list.replaceChildren(
          el(doc, "option", { value: "" }, text.pick),
          ...models.map((name) => el(doc, "option", { value: name }, name)),
        );
        if (models.length) found.removeAttribute("hidden");
        say(text.tested(models.length));
      });

    const save = () =>
      once(async () => {
        const name = model.input.value.trim();
        model.setError(name ? null : text.empty);
        if (!name) return;
        const typed = await confirmed();
        if (!typed) return;
        await bridge.providerSave(typed, name);
        key.input.value = "";
        await changed(text.saved);
      });

    return [
      el(doc, "p", {}, text.intro),
      kinds,
      address.element,
      key.element,
      model.element,
      found,
      actions(doc, button(doc, text.test, test), button(doc, text.save, save, "primary"), ...(saved ? [remove] : [])),
    ];
  };

  const paint = (saved: ProviderInfo | null) => {
    const title = heading(doc, "h3", text.title);
    if (open) {
      body.replaceChildren(title, ...(saved ? [current(saved)] : []), ...form(saved));
    } else if (saved) {
      body.replaceChildren(title, current(saved), el(doc, "p", {}, text.unused), actions(doc, remove));
    } else {
      body.replaceChildren();
    }
  };
  const refresh = () => bridge.providerGet().then(paint, (failure) => say("", problem(failure)));
  // A public build has no provider to ask for.
  void refresh();

  return panel;
}
