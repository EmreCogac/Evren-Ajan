/** The chat on the main screen: folder, conversation, question field, approvals and undo. */
import { createApprovals } from "../approval/approval.ts";
import type { Bridge, ChatBridge, ChatMessage, SavedTurn, Status } from "../bridge.ts";
import type { ScreenIndicator } from "../components/screen-indicator.ts";
import { button } from "../components/button.ts";
import { connectionError } from "../components/connection-error.ts";
import { el, nextId } from "../components/dom.ts";
import { icon, type IconName } from "../components/icons.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { createFolderBar } from "./folder.ts";
import { spell } from "./hidden.ts";
import { createHistory } from "./history.ts";
import { createModelChip } from "./model.ts";
import { createTurn, type Turn } from "./turn.ts";

/** How far from the end still counts as being at the end. */
const END_SLACK_PX = 40;
/** A screen reader reads no more than this of a finished answer by itself. */
const ANNOUNCE_CHARS = 1500;

export type Chat = {
  element: HTMLElement;
  /** Goes in the sidebar: starting over, the working folder, then the saved conversations. */
  sidebar: HTMLElement[];
  /** Reads the saved conversations and the model again, for example after a visit to the settings. */
  refresh(): Promise<void>;
  /** Empties the page: the core has ended the conversation. */
  reset(): void;
};

type Run = { turn: Turn; question: HTMLElement; text: string; stopped: boolean; ended: boolean };

export function createChat(
  doc: Document,
  options: {
    bridge: Bridge & ChatBridge;
    /** After every answer, for example to update the quota. */
    onAnswered: () => void;
    onChangeKey: () => void;
    onReadTerms: () => void;
    /** Resolves to whether the proxy's password was saved. */
    enterProxy?: () => Promise<boolean>;
    /** Told when a screen tool starts and ends. */
    screen?: ScreenIndicator;
    /** Gets what the core said when the saved conversations were read. */
    onStatus?: (status: Status) => void;
    /** A saved conversation is on the screen now. */
    onOpened?: () => void;
    now?: () => number;
    frame?: (run: () => void) => void;
  },
): Chat {
  const { bridge } = options;
  const nextFrame = options.frame ?? ((run) => void requestAnimationFrame(run));
  let current: Run | null = null; // the answer being written
  let latest: Run | null = null; // the only run whose messages still count
  let follow = true;
  let talked = false; // there is a conversation on the page
  let holding = false; // a saved conversation is being opened or deleted
  let epoch = 0; // counts the conversations that ended on this page
  let peek = 0;
  let shownFolder: string | null = null;

  const announcer = el(doc, "p", { class: "sr-only", role: "status" });
  const note = el(doc, "p", { class: "note", role: "status" });
  const say = (text: string) => (note.textContent = text);
  const log = el(doc, "div", { class: "log", role: "region", "aria-label": tr.chat.log, tabindex: "0" });
  const undoLine = el(doc, "div", { class: "undo", hidden: "" });
  const problems = el(doc, "div");

  log.addEventListener("scroll", () => {
    follow = log.scrollHeight - log.scrollTop - log.clientHeight <= END_SLACK_PX;
  });
  const stick = () => {
    if (follow) log.scrollTop = log.scrollHeight;
  };
  const frame = (run: () => void) =>
    nextFrame(() => {
      run();
      stick();
    });

  const openLink = (href: string) => void bridge.linkOpen(href).catch(failed);

  /** A command that failed outside an answer. */
  function failed(error: unknown) {
    const messages = tr.connection.messages as Record<string, string>;
    const code = String((error as { code?: unknown } | null)?.code);
    const detail = (error as { message?: unknown } | null)?.message;
    say(
      code === "refused" && typeof detail === "string"
        ? detail
        : Object.hasOwn(messages, code)
          ? messages[code]
          : messages.unexpected,
    );
  }

  // The question field.
  const id = nextId("question");
  const field = el(doc, "textarea", { id, "aria-describedby": `${id}-hint`, placeholder: tr.chat.placeholder });
  field.setAttribute("rows", "2");
  const hint = el(doc, "p", { id: `${id}-hint`, class: "hint" }, tr.chat.hint);
  /** A round button that shows a picture and keeps its words for those who cannot see it. */
  const round = (label: string, name: IconName, onPress: () => unknown) => {
    const element = button(doc, "", onPress, "primary");
    element.replaceChildren(icon(doc, name), el(doc, "span", { class: "icon-label" }, label));
    element.setAttribute("aria-label", label);
    element.setAttribute("title", label);
    element.setAttribute("data-round", "");
    return element;
  };
  const sendButton = round(tr.chat.send, "send", () => submit());
  const stopButton = round(tr.chat.stop, "stop", () => stop());
  stopButton.setAttribute("hidden", "");

  /** Grows with the text where the browser cannot do it by itself. */
  const resize = () => {
    const rows = field.value.split("\n").reduce((sum, line) => sum + Math.max(1, Math.ceil(line.length / 60)), 0);
    field.setAttribute("rows", String(Math.min(10, Math.max(2, rows))));
  };
  const fill = (text: string) => {
    field.value = text;
    resize();
  };
  field.addEventListener("input", resize);
  field.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
    event.preventDefault();
    if (!event.repeat) submit();
  });

  const greeting = el(
    doc,
    "div",
    { class: "greeting" },
    el(doc, "h2", {}, tr.chat.greeting),
    el(doc, "p", {}, tr.chat.empty),
  );
  const examples = el(
    doc,
    "div",
    { class: "examples" },
    ...tr.chat.examples.map((example) =>
      button(doc, example, () => {
        fill(example);
        field.focus();
      }),
    ),
  );
  log.appendChild(greeting);

  const approvals = createApprovals(doc, {
    answer: (questionId, allow) => {
      if (allow) options.screen?.approved();
      bridge.approvalAnswer(questionId, allow).catch((error) => {
        if ((error as { code?: unknown } | null)?.code === "not_found") say(tr.approval.invalid);
        else failed(error);
      });
    },
    stop: () => stop(),
  });

  const folderBar = createFolderBar(doc, {
    bridge,
    busy: () => current !== null,
    asking: () => approvals.open,
    insert: (name) => {
      fill(field.value && !/\s$/.test(field.value) ? `${field.value} ${name}` : field.value + name);
      field.focus();
    },
    note: say,
    failed,
    changed: () => {
      // Another folder is another conversation in the core.
      const folder = folderBar.folder?.display ?? null;
      if (shownFolder !== null && folder !== shownFolder) {
        if (talked) {
          clear();
          say(tr.chat.newChatStarted);
        } else {
          // A saved conversation still being opened belongs to the old folder.
          epoch++;
        }
      }
      shownFolder = folder;
      enable();
      void peekUndo();
    },
  });

  const model = createModelChip(doc, { bridge, busy: () => current !== null, note: say, failed });
  void model.refresh();

  function enable() {
    if (folderBar?.folder) sendButton.removeAttribute("aria-disabled");
    else sendButton.setAttribute("aria-disabled", "true");
  }

  function setBusy(busy: boolean) {
    const hadFocus = doc.activeElement === stopButton;
    if (busy) {
      stopButton.removeAttribute("hidden");
      sendButton.setAttribute("hidden", "");
      undoLine.setAttribute("hidden", "");
    } else {
      sendButton.removeAttribute("hidden");
      stopButton.setAttribute("hidden", "");
      if (hadFocus) field.focus();
    }
  }

  const userTurn = (text: string) =>
    el(
      doc,
      "article",
      { class: "question" },
      el(doc, "h3", { class: "who" }, tr.chat.you),
      el(doc, "p", {}, spell(text)),
    );

  function submit() {
    const text = field.value;
    if (!text.trim()) return;
    if (!folderBar.folder) return void say(tr.chat.needsFolder);
    if (current || holding) return void say(tr.chat.busy);
    fill("");
    void send(text);
  }

  async function send(text: string) {
    const run: Run = {
      turn: createTurn(doc, { frame, openLink }),
      question: userTurn(text),
      text,
      stopped: false,
      ended: false,
    };
    current = latest = run;
    talked = true;
    reminder.replaceChildren();
    begun();
    problems.replaceChildren();
    log.appendChild(run.question);
    log.appendChild(run.turn.element);
    follow = true;
    stick();
    say("");
    options.screen?.end();
    announcer.textContent = tr.chat.working;
    setBusy(true);

    try {
      const { ended } = await bridge.chatSend(text, (message) => receive(run, message));
      if (!run.stopped) finish(run, ended === "stopped");
    } catch (error) {
      if (!run.stopped) fail(run, error);
    }
    // A stopped run's command may end later, after it changed something.
    if (latest === run) afterRun();
  }

  function receive(run: Run, message: ChatMessage) {
    if (run !== latest || run.stopped) return;
    switch (message.type) {
      case "text":
        run.turn.text(message.text);
        break;
      case "reasoning":
        run.turn.reasoning(message.text);
        break;
      case "tool":
        // A step that is over takes its question with it.
        if (message.state !== "started" && approvals.withdraw(message.id)) say(tr.approval.invalid);
        run.turn.tool(message);
        if (message.screen) {
          if (message.state === "started") options.screen?.begin(message.screen, stop);
          else options.screen?.end();
        }
        break;
      case "approval":
        if (!run.ended) {
          approvals.ask(message);
          options.screen?.asking();
        }
        return;
      case "notice":
        run.turn.note(message.text);
        break;
      case "modelReset":
        run.turn.note(message.text);
        void model.refresh();
        break;
      default:
        return;
    }
    stick();
  }

  /** Common end of a run: nothing may stay open. */
  function close(run: Run, stopped: boolean) {
    run.ended = true;
    current = null;
    run.turn.end(stopped);
    // Before the buttons change: closing a question moves the focus back.
    if (approvals.clear()) say(tr.approval.invalid);
    setBusy(false);
    stick();
  }

  /** What to add after a stop that may have come too late for the other program. */
  const afterStop = () => (options.screen?.mayHaveActed ? tr.screen.indicator.lookAtWindow : null);

  function finish(run: Run, stopped: boolean) {
    const late = stopped ? afterStop() : null;
    options.screen?.end();
    close(run, stopped);
    if (late) say(late);
    const text = run.turn.plain();
    announcer.textContent = stopped
      ? tr.chat.stopped
      : tr.chat.announce(text.length > ANNOUNCE_CHARS ? text.slice(0, ANNOUNCE_CHARS) + tr.chat.more : text);
  }

  function fail(run: Run, error: unknown) {
    options.screen?.end();
    close(run, false);
    // A heading with nothing under it says nothing.
    if (run.turn.empty) run.turn.element.remove();
    announcer.textContent = "";
    if ((error as { code?: unknown } | null)?.code === "model_gone") void model.refresh();
    // The text goes back into the field, unless something new was typed.
    if (!field.value) fill(run.text);
    problems.replaceChildren(
      ...connectionError(doc, error, {
        inline: { title: tr.chat.failed },
        onChangeKey: options.onChangeKey,
        onReadTerms: options.onReadTerms,
        // Not sent again by itself: the first try may already have changed files.
        onProxy:
          options.enterProxy &&
          (() => void options.enterProxy!().then((saved) => saved && say(tr.proxy.savedRetry))),
        retry: () => {
          if (current || holding) return Promise.reject({ code: "busy_chat" });
          if (!folderBar.folder) return Promise.reject({ code: "no_folder" });
          if (field.value === run.text) fill("");
          if (run.turn.empty) {
            run.question.remove();
            run.turn.element.remove();
          }
          void send(run.text);
          return Promise.resolve();
        },
      }),
    );
  }

  function stop() {
    const run = current;
    if (!run) return;
    run.stopped = true;
    close(run, true);
    announcer.textContent = tr.chat.stopped;
    const late = afterStop();
    if (late) say(late);
    options.screen?.stopping();
    const ask = (): Promise<void> =>
      bridge.chatStop().then(
        (problem) => {
          if (latest !== run) return;
          options.screen?.end();
          if (problem) say(late ? `${late} ${problem}` : problem);
          problems.replaceChildren();
          afterRun();
        },
        () => {
          if (latest !== run) return;
          options.screen?.stopFailed(() => void ask());
          problems.replaceChildren(notice(doc, tr.chat.stopFailed, "error"), button(doc, tr.chat.stopAgain, ask));
        },
      );
    void ask();
  }

  /** Empties the page for a conversation that starts over. */
  function clear() {
    log.replaceChildren(greeting);
    empty(true);
    problems.replaceChildren();
    reminder.replaceChildren();
    latest = null;
    talked = false;
    epoch++;
  }

  const newChat = button(doc, tr.chat.newChat, async () => {
    if (current || holding) return say(tr.chat.busy);
    holding = true;
    reminder.replaceChildren();
    try {
      await bridge.chatNew();
      clear();
      say(tr.chat.newChatStarted);
      field.focus();
    } catch (error) {
      failed(error);
    } finally {
      holding = false;
    }
    await Promise.all([peekUndo(), history.refresh()]);
  });

  // Undo.
  async function peekUndo() {
    const mine = ++peek;
    let change: { target: string } | null = null;
    try {
      change = await bridge.undoPeek();
    } catch {
      // Without an answer no undo is offered.
    }
    if (mine !== peek) return;
    undoLine.replaceChildren();
    if (!change || current) return void undoLine.setAttribute("hidden", "");
    undoLine.appendChild(el(doc, "span", {}, tr.chat.changed(spell(change.target))));
    undoLine.appendChild(
      button(doc, tr.chat.undo, async () => {
        if (current) return say(tr.chat.busy);
        holding = true;
        try {
          const undone = await bridge.undo();
          say(tr.chat.undone(spell(undone.target)));
          field.focus();
        } catch (error) {
          failed(error);
        } finally {
          holding = false;
        }
        await peekUndo();
      }),
    );
    undoLine.removeAttribute("hidden");
  }

  function afterRun() {
    options.onAnswered();
    void history.refresh();
    if (!current) void peekUndo();
  }

  /** What the user should keep in mind about an opened conversation. */
  const reminder = el(doc, "div", { role: "status" });
  function restore(turns: SavedTurn[], reminders: string[]) {
    begun();
    log.replaceChildren();
    problems.replaceChildren();
    reminder.replaceChildren(...reminders.map((text) => notice(doc, text, "warning")));
    latest = null;
    talked = true;
    for (const turn of turns) {
      if (turn.role === "user") {
        log.appendChild(userTurn(turn.text));
      } else {
        const answer = createTurn(doc, { frame, openLink });
        answer.text(turn.text);
        answer.end(false);
        log.appendChild(answer.element);
      }
    }
    follow = true;
    stick();
    field.focus();
    void peekUndo();
  }

  const history = createHistory(doc, {
    bridge,
    busy: () => current !== null || holding,
    hold: (on) => (holding = on),
    hasTurns: () => talked,
    epoch: () => epoch,
    restore,
    cleared: () => {
      clear();
      void peekUndo();
    },
    note: say,
    failed,
    onStatus: options.onStatus,
    onOpened: options.onOpened,
    now: options.now,
  });
  void history.refresh();

  /** Before the first question the field sits in the middle, under the greeting. */
  function empty(on: boolean) {
    element.setAttribute("data-empty", String(on));
    if (on) examples.removeAttribute("hidden");
    else examples.setAttribute("hidden", "");
  }
  function begun() {
    greeting.remove();
    empty(false);
  }

  enable();
  newChat.replaceChildren(icon(doc, "plus"), el(doc, "span", {}, tr.chat.newChat));
  newChat.setAttribute("data-new", "");

  const element = el(
    doc,
    "section",
    { id: "chat", "aria-label": tr.start.chat },
    log,
    reminder,
    problems,
    undoLine,
    note,
    el(
      doc,
      "div",
      { class: "composer" },
      el(doc, "label", { for: id, class: "icon-label" }, tr.chat.label),
      field,
      el(
        doc,
        "div",
        { class: "composer-row" },
        el(doc, "div", { class: "chips" }, folderBar.chip, model.element),
        hint,
        sendButton,
        stopButton,
      ),
    ),
    examples,
    announcer,
  );
  empty(true);
  const reset = () => {
    clear();
    say(tr.chat.newChatStarted);
    void peekUndo();
    void history.refresh();
    void model.refresh();
  };
  const refresh = async () => void (await Promise.all([history.refresh(), model.refresh()]));
  return { element, sidebar: [newChat, folderBar.element, history.element], refresh, reset };
}
