import { tr } from "../i18n/tr.ts";
import { button } from "./button.ts";
import { el } from "./dom.ts";
import { notice } from "./notice.ts";

export type ErrorCode = keyof typeof tr.connection.messages;

/** What a rejected command carries. `message` is Turkish and safe to show. */
export type CommandError = { code: string; message?: string };

export type ConnectionActions = {
  /** Resolves when the connection works again, rejects with a `CommandError`. */
  retry: () => Promise<unknown>;
  onChangeKey?: () => void;
  onReadTerms?: () => void;
  /** Lets the user enter the proxy's password; `retry` tries again. */
  onProxy?: (retry: () => void) => void;
  onBack?: () => void;
  /** For use inside another screen: its own heading instead of the page title. */
  inline?: { title: string };
};

function errorCode(error: unknown): ErrorCode {
  const code = (error as Partial<CommandError> | null)?.code;
  return code && Object.hasOwn(tr.connection.messages, code) ? (code as ErrorCode) : "unexpected";
}

/** The next step besides trying again, if there is one for this problem. */
function nextStep(code: ErrorCode, actions: ConnectionActions, retry: () => void): [string, () => void] | null {
  const { onChangeKey, onReadTerms, onProxy } = actions;
  switch (code) {
    case "proxy_auth":
      return onProxy ? [tr.proxy.open, () => onProxy(retry)] : null;
    case "not_signed_in":
      return onChangeKey ? [tr.connection.addKey, onChangeKey] : null;
    case "offline":
    case "key_rejected":
    case "wrong_key_type":
    case "invalid_key":
      return onChangeKey ? [tr.connection.changeKey, onChangeKey] : null;
    case "terms_required":
      return onReadTerms ? [tr.connection.readTerms, onReadTerms] : null;
    default:
      return null;
  }
}

/** The screen for a failed network or key command. */
export function connectionError(doc: Document, error: unknown, actions: ConnectionActions): Node[] {
  const heading = actions.inline
    ? el(doc, "h2", {}, actions.inline.title)
    : el(doc, "h1", {}, tr.connection.title);
  const body = el(doc, "div");
  const progress = el(doc, "p", { role: "status" });
  const next = el(doc, "span");

  const show = (problem: unknown) => {
    const code = errorCode(problem);
    body.replaceChildren(notice(doc, tr.connection.messages[code], "error"));
    // These messages say what exactly was wrong, for example in the administrator's settings.
    const detail = (problem as Partial<CommandError> | null)?.message;
    if ((code === "policy" || code === "refused") && detail) body.appendChild(el(doc, "p", { class: "hint" }, detail));
    const step = nextStep(code, actions, () => retry.click());
    next.replaceChildren(...(step ? [button(doc, step[0], step[1])] : []));
  };
  show(error);

  const retry = button(
    doc,
    tr.connection.retry,
    () => {
      progress.textContent = tr.connection.retrying;
      return actions.retry().then(
        () => (progress.textContent = ""),
        (problem) => {
          show(problem);
          progress.textContent = tr.connection.stillFailing;
        },
      );
    },
    "primary",
  );
  const back = actions.onBack ? [button(doc, tr.back, actions.onBack)] : [];
  return [heading, body, progress, el(doc, "div", { class: "actions" }, ...back, retry, next)];
}
