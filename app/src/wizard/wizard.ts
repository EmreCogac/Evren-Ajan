/**
 * The setup steps. Nothing is remembered between starts: where to continue is
 * worked out from what the core says (see `app.ts`).
 */
import type { Bridge, Status, Terms } from "../bridge.ts";
import { button } from "../components/button.ts";
import { connectionError, type ConnectionActions } from "../components/connection-error.ts";
import { el, nextId } from "../components/dom.ts";
import { textField } from "../components/field.ts";
import { openDialog } from "../components/dialog.ts";
import { notice } from "../components/notice.ts";
import { portalBlock } from "../components/portal.ts";
import { openProxyDialog } from "../components/proxy-dialog.ts";
import { spell } from "../chat/hidden.ts";
import { tr } from "../i18n/tr.ts";
import { picture, type PictureName } from "./pictures.ts";

export type StepName = PictureName;

export type Wizard = { go(step: StepName, terms?: Terms): void };

const code = (error: unknown): string => String((error as { code?: unknown } | null)?.code);

/** The words for a failed command, chosen by its code only. */
function problem(error: unknown): string {
  const messages = tr.connection.messages as Record<string, string>;
  return Object.hasOwn(messages, code(error)) ? messages[code(error)] : messages.unexpected;
}

export function createWizard(
  doc: Document,
  options: {
    bridge: Bridge;
    status: Status;
    show: (content: Node[]) => void;
    onDone: () => void;
  },
): Wizard {
  const { bridge, show, onDone } = options;
  let status = options.status;
  // Bumped on every screen, so that a late answer cannot move the user.
  let screen = 0;

  const names: StepName[] = ["welcome", "getKey", "paste", "terms", "memory", "finish"];

  const help = (text: string) =>
    el(doc, "details", { class: "help" }, el(doc, "summary", {}, tr.wizard.stuck), el(doc, "p", {}, text));

  const actions = (...buttons: Node[]) => el(doc, "div", { class: "actions" }, ...buttons);
  const back = (to: StepName) => button(doc, tr.back, () => go(to));

  function page(name: StepName, title: string, text: { picture: string; help: string }, ...content: Node[]) {
    show([
      el(doc, "p", { class: "progress" }, tr.wizard.progress(names.indexOf(name) + 1, names.length)),
      el(doc, "h1", {}, title),
      picture(doc, name, text.picture),
      ...content,
      help(text.help),
    ]);
  }

  function failed(error: unknown, more: ConnectionActions) {
    screen += 1;
    show(
      connectionError(doc, error, {
        onChangeKey: () => go("paste"),
        onReadTerms: () => go("terms"),
        // A save runs the failed test again.
        onProxy: (retry) => void openProxyDialog(doc, bridge).then((saved) => saved && retry()),
        ...more,
      }),
    );
  }

  function welcome() {
    const text = tr.wizard.welcome;
    page(
      "welcome",
      text.title,
      text,
      notice(doc, tr.unofficial),
      el(doc, "p", {}, text.does),
      el(doc, "h2", {}, text.leaves),
      el(doc, "ul", {}, ...[...text.items, status.masking.explanation].map((item) => el(doc, "li", {}, item))),
      ...(status.policyProblem ? [notice(doc, status.policyProblem, "warning")] : []),
      actions(button(doc, text.start, () => go("getKey"), "primary")),
    );
  }

  function getKey() {
    const text = tr.wizard.getKey;
    page(
      "getKey",
      text.title,
      text,
      el(doc, "p", {}, text.intro),
      el(doc, "ol", {}, ...text.steps.map((step) => el(doc, "li", {}, step))),
      ...(bridge.portalAddress ? portalBlock(doc, bridge) : [el(doc, "p", {}, text.noAddress)]),
      notice(doc, text.never),
      actions(back("welcome"), button(doc, text.done, () => go("paste"), "primary")),
    );
  }

  function paste() {
    const text = tr.wizard.paste;
    const mine = screen;
    const field = textField(doc, { label: text.label, hint: text.hint, secret: true });
    const { input } = field;
    const progress = el(doc, "p", { role: "status" });
    let saving = false;

    const reveal = button(doc, text.show, () => {
      const hidden = input.getAttribute("type") === "password";
      input.setAttribute("type", hidden ? "text" : "password");
      reveal.textContent = hidden ? text.hide : text.show;
    });
    const hide = () => {
      input.setAttribute("type", "password");
      reveal.textContent = text.show;
    };

    const save = () => {
      if (saving) return;
      if (!input.value.trim()) {
        field.setError(text.empty);
        input.focus();
        return;
      }
      saving = true;
      field.setError(null);
      progress.textContent = text.saving;
      // The key is handed over and forgotten: not kept in a variable or the field.
      const sent = bridge.keySave(input.value);
      input.value = "";
      hide();
      return sent.then(
        () => {
          status = { ...status, signedIn: true };
          if (mine === screen) go("terms");
        },
        (error) => {
          saving = false;
          if (mine !== screen) return;
          progress.textContent = "";
          field.setError(problem(error));
          input.focus();
        },
      );
    };
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") void save();
    });

    const fromClipboard = () => {
      if (saving) return;
      saving = true;
      field.setError(null);
      input.value = "";
      progress.textContent = text.looking;
      const stale = () => mine !== screen;
      const stop = (message: string) => {
        saving = false;
        progress.textContent = "";
        field.setError(message);
      };
      return (async () => {
        const { found } = await bridge.clipboardKeyFind();
        if (stale()) return;
        if (!found) return stop(text.notFound);
        progress.textContent = "";
        const answer = await openDialog(doc, {
          title: text.foundTitle,
          content: [el(doc, "p", {}, text.found)],
          dismiss: tr.cancel,
          actions: [{ label: text.foundSave, value: "save" }],
        });
        if (stale()) return;
        if (answer !== "save") return void (saving = false);
        progress.textContent = text.saving;
        await bridge.clipboardKeySave();
        status = { ...status, signedIn: true };
        if (!stale()) go("terms");
      })().catch((error) => {
        // The clipboard can change between finding and saving.
        if (!stale()) stop(code(error) === "not_found" ? text.notFound : problem(error));
      });
    };

    const leave = () => {
      input.value = "";
      go("getKey");
    };
    page(
      "paste",
      text.title,
      text,
      el(doc, "p", {}, text.intro),
      field.element,
      actions(reveal, button(doc, text.clipboard, fromClipboard)),
      el(doc, "p", { class: "hint" }, text.clipboardHint),
      progress,
      ...(status.signedIn
        ? [notice(doc, text.saved), actions(button(doc, text.keep, () => ((input.value = ""), go("terms"))))]
        : []),
      actions(button(doc, tr.back, leave), button(doc, text.save, save, "primary")),
    );
  }

  function terms(preloaded?: Terms, changed = false) {
    const text = tr.terms;
    const mine = screen;
    const body = el(doc, "div");
    const controls = actions(back("paste"));
    page(
      "terms",
      text.title,
      text,
      ...(changed ? [notice(doc, text.changed, "warning")] : []),
      body,
      controls,
    );

    const render = (current: Terms) => {
      if (current.accepted) {
        body.replaceChildren(el(doc, "p", {}, text.already));
        controls.appendChild(button(doc, tr.wizard.next, afterTerms, "primary"));
        return;
      }
      const id = nextId("accept");
      const box = el(doc, "input", { type: "checkbox", id });
      const error = el(doc, "p", { class: "field-error", role: "alert", id: `${id}-error` });
      const progress = el(doc, "p", { role: "status" });
      // Windows line breaks are not hidden characters, so they go before spelling.
      const words = spell((current.text ?? "").replace(/\r\n?/g, "\n"));
      body.replaceChildren(
        el(doc, "p", {}, text.intro),
        el(doc, "div", { class: "terms", role: "region", "aria-label": text.region, tabindex: "0" }, words),
        el(doc, "p", { class: "check" }, box, el(doc, "label", { for: id }, text.accept)),
        error,
        progress,
      );
      const submit = button(
        doc,
        text.submit,
        () => {
          if (!box.checked) {
            error.textContent = text.needed;
            box.setAttribute("aria-describedby", error.id);
            box.focus();
            return;
          }
          error.textContent = "";
          progress.textContent = text.sending;
          return bridge.termsAccept(current.version).then(
            () => {
              if (mine === screen) afterTerms();
            },
            (failure) => {
              if (mine !== screen) return;
              progress.textContent = "";
              if (code(failure) === "terms_required") go("terms", undefined, true);
              else error.textContent = problem(failure);
            },
          );
        },
        "primary",
      );
      controls.appendChild(submit);
    };

    // Without a text there is nothing to accept, so no box is offered.
    const load = (result: Terms) => {
      if (mine !== screen) return;
      if (!result.accepted && !result.text) return failed({ code: "unexpected" }, { retry: reload, onBack: () => go("paste") });
      render(result);
    };
    const reload = () =>
      bridge.termsGet().then((result) => {
        go("terms", result);
      });

    if (preloaded) return load(preloaded);
    body.replaceChildren(el(doc, "p", { role: "status" }, text.loading));
    bridge.termsGet().then(load, (error) => {
      if (mine === screen) failed(error, { retry: reload, onBack: () => go("paste") });
    });
  }

  const afterTerms = () => go("memory");

  function memory() {
    const text = tr.wizard.memory;
    const mine = screen;
    const choice = !status.memory.locked;
    const id = nextId("memory");
    const box = el(doc, "input", { type: "checkbox", id });
    box.checked = status.memory.enabled;
    const error = el(doc, "p", { class: "field-error", role: "alert" });
    const save = (enabled: boolean) => {
      if (enabled === status.memory.enabled) return go("finish");
      return bridge.settingsSet({ memory: enabled }).then(
        (updated) => {
          status = updated;
          if (mine === screen) go("finish");
        },
        (failure) => {
          if (mine === screen) error.textContent = problem(failure);
        },
      );
    };
    page(
      "memory",
      text.title,
      text,
      el(doc, "p", {}, text.intro),
      el(doc, "p", {}, text.stored),
      ...(choice
        ? [el(doc, "p", {}, text.default), el(doc, "p", { class: "check" }, box, el(doc, "label", { for: id }, text.enable))]
        : [notice(doc, status.memory.explanation)]),
      error,
      actions(
        back("terms"),
        ...(choice ? [button(doc, text.skip, () => go("finish"))] : []),
        button(doc, tr.wizard.next, () => (choice ? save(box.checked) : go("finish")), "primary"),
      ),
    );
  }

  function finish() {
    const text = tr.wizard.finish;
    const mine = screen;
    const result = el(doc, "div", { role: "status" }, el(doc, "p", {}, text.testing));
    const controls = actions(back("memory"));
    page("finish", text.title, text, result, controls);

    const test = async () => {
      const models = await bridge.models();
      // A missing quota does not mean the connection is broken.
      const quota = await bridge.quota().catch(() => null);
      return { models, quota };
    };
    const succeed = ({ models, quota }: Awaited<ReturnType<typeof test>>) => {
      if (mine !== screen) return;
      if (models.length === 0) {
        result.replaceChildren(notice(doc, text.noModels, "warning"));
        controls.appendChild(button(doc, text.again, () => go("finish"), "primary"));
        return;
      }
      const remaining = quota?.remainingTokens;
      result.replaceChildren(
        el(doc, "p", {}, text.works),
        ...(typeof remaining === "number" ? [el(doc, "p", {}, tr.status.remaining(remaining))] : []),
      );
      controls.appendChild(button(doc, text.open, onDone, "primary"));
    };
    test().then(succeed, (error) => {
      if (mine !== screen) return;
      failed(error, { retry: () => test().then(() => go("finish")), onBack: () => go("memory") });
    });
  }

  function go(step: StepName, preloaded?: Terms, changed?: boolean) {
    screen += 1;
    const steps = { welcome, getKey, paste, memory, finish, terms: () => terms(preloaded, changed) };
    steps[step]();
  }

  return { go };
}
