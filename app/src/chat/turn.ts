/** One answer: its thinking, text and tool steps, in the order they arrive. */
import type { ChatMessage, Id, ToolState } from "../bridge.ts";
import { el } from "../components/dom.ts";
import { icon, type IconName } from "../components/icons.ts";
import { tr } from "../i18n/tr.ts";
import { spell } from "./hidden.ts";
import { createMarkdownView, type MarkdownView } from "./view.ts";

export type Turn = {
  element: HTMLElement;
  readonly empty: boolean;
  text(piece: string): void;
  reasoning(piece: string): void;
  tool(message: Extract<ChatMessage, { type: "tool" }>): void;
  /** Something the core has to say about this answer. */
  note(text: string): void;
  /** Marks unfinished steps as interrupted. */
  end(stopped: boolean): void;
  /** The answer as plain text, for the screen reader announcement. */
  plain(): string;
};

export function createTurn(
  doc: Document,
  options: { frame: (run: () => void) => void; openLink: (href: string) => void },
): Turn {
  const element = el(doc, "article", { class: "answer" }, el(doc, "h3", { class: "who" }, tr.chat.assistant));
  const answers: MarkdownView[] = [];
  const tools = new Map<Id, { line: HTMLElement; state: ToolState; label: string }>();
  const paintStep = (line: HTMLElement, state: ToolState | "interrupted", text: string) => {
    const name: IconName = state;
    line.setAttribute("data-state", name);
    line.replaceChildren(icon(doc, name), el(doc, "span", {}, text));
  };
  let view: MarkdownView | null = null;
  let thought = "";
  let thinking: { box: HTMLDetailsElement; body: HTMLElement } | null = null;
  let waiting = false;
  let parts = 0;

  const showThought = () => {
    waiting = false;
    if (thinking?.box.open) thinking.body.textContent = spell(thought);
  };

  const endText = () => {
    view?.finish();
    view = null;
  };

  const label = (state: ToolState, line: string) =>
    state === "started"
      ? tr.chat.toolRunning(line)
      : state === "failed"
        ? tr.chat.toolFailed(line)
        : state === "denied"
          ? tr.chat.toolDenied(line)
          : line;

  return {
    element,
    get empty() {
      return parts === 0;
    },
    text(piece) {
      if (!view) {
        view = createMarkdownView(doc, { openLink: options.openLink, schedule: options.frame });
        answers.push(view);
        element.appendChild(view.element);
        parts++;
      }
      view.append(piece);
    },
    reasoning(piece) {
      thought += piece;
      if (!thinking) {
        const body = el(doc, "p", { class: "thought" });
        const box = el(doc, "details", { class: "thinking" }, el(doc, "summary", {}, tr.chat.thinking), body);
        box.addEventListener("toggle", showThought);
        thinking = { box, body };
        // Thinking stays above the answer, also when it arrives late.
        element.insertBefore(box, element.childNodes[1] ?? null);
        parts++;
      }
      // The text is only built while someone looks at it.
      if (thinking.box.open && !waiting) {
        waiting = true;
        options.frame(showThought);
      }
    },
    tool({ id, title, target, state }) {
      let step = tools.get(id);
      if (!step) {
        endText();
        step = { line: el(doc, "p", { class: "tool" }), state, label: "" };
        tools.set(id, step);
        element.appendChild(step.line);
        parts++;
      }
      step.state = state;
      step.label = tr.chat.tool(spell(title), spell(target));
      paintStep(step.line, state, label(state, step.label));
    },
    note(text) {
      endText();
      element.appendChild(el(doc, "p", { class: "hint" }, text));
      parts++;
    },
    end(stopped) {
      endText();
      for (const step of tools.values()) {
        if (step.state === "started") paintStep(step.line, "interrupted", tr.chat.toolStopped(step.label));
      }
      if (stopped) element.appendChild(el(doc, "p", { class: "hint" }, tr.chat.stopped));
    },
    plain: () => answers.map((each) => each.element.textContent ?? "").join(" "),
  };
}
