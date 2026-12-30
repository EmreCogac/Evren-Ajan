/**
 * The saved conversations in the sidebar. The core owns them and the switch;
 * this only shows what it says and asks before anything is lost.
 */
import type { Bridge, ChatBridge, ChatList, ChatSummary, SavedTurn, Status } from "../bridge.ts";
import { button } from "../components/button.ts";
import { openDialog } from "../components/dialog.ts";
import { el, nextId } from "../components/dom.ts";
import { icon } from "../components/icons.ts";
import { notice } from "../components/notice.ts";
import { tr } from "../i18n/tr.ts";
import { problem } from "../settings/shared.ts";
import { spell } from "./hidden.ts";

/** Fewer than this are found by looking. */
const SEARCH_FROM = 11;

export type History = {
  element: HTMLElement;
  /** Reads the switch and the list again. */
  refresh(): Promise<void>;
};

/** Whole calendar days between then and now, in this computer's time. */
function daysAgo(then: number, now: number): number {
  const midnight = (at: number) => new Date(at).setHours(0, 0, 0, 0);
  // Rounded, because a day with a clock change is not 24 hours long.
  return Math.round((midnight(now) - midnight(then)) / 86_400_000);
}

function group(updated: number, now: number): keyof typeof tr.history.groups {
  const days = daysAgo(updated, now);
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  return days < 7 ? "week" : "older";
}

export function createHistory(
  doc: Document,
  options: {
    bridge: Bridge & ChatBridge;
    /** An answer is being written, or a conversation is being opened. */
    busy: () => boolean;
    /** While on, no question may be sent. */
    hold: (on: boolean) => void;
    hasTurns: () => boolean;
    /** Changes whenever the conversation on the page ends. */
    epoch: () => number;
    restore: (turns: SavedTurn[], reminders: string[]) => void;
    /** The open conversation was deleted; the core has already started an empty one. */
    cleared: () => void;
    note: (text: string) => void;
    failed: (error: unknown) => void;
    onStatus?: (status: Status) => void;
    onOpened?: () => void;
    now?: () => number;
  },
): History {
  const { bridge, note, failed } = options;
  const text = tr.history;
  const now = options.now ?? Date.now;
  const titleId = nextId("history");
  const title = el(doc, "h2", { id: titleId, tabindex: "-1" }, text.title);
  const search = el(doc, "input", { type: "search", "aria-label": text.search, placeholder: text.search, autocomplete: "off" });
  const body = el(doc, "div", { class: "history-body" });
  const element = el(
    doc,
    "section",
    { class: "history", "aria-labelledby": titleId },
    el(doc, "div", { class: "history-head" }, title, search),
    body,
  );
  search.setAttribute("hidden", "");

  let list: ChatList | null = null;
  let latest = 0;
  /** Each group with the rows a search can hide. */
  let groups: { element: HTMLElement; entries: { element: HTMLElement; words: string }[] }[] = [];
  const none = el(doc, "p", { class: "hint", role: "status" });

  const lower = (words: string) => words.toLocaleLowerCase("tr-TR");
  const filter = () => {
    const wanted = search.getAttribute("hidden") === null ? lower(search.value.trim()) : "";
    let found = 0;
    for (const each of groups) {
      let shown = 0;
      for (const row of each.entries) {
        const hit = row.words.includes(wanted);
        if (hit) row.element.removeAttribute("hidden");
        else row.element.setAttribute("hidden", "");
        if (hit) shown++;
      }
      if (shown) each.element.removeAttribute("hidden");
      else each.element.setAttribute("hidden", "");
      found += shown;
    }
    none.textContent = wanted && !found ? text.noMatch : "";
  };
  search.addEventListener("input", filter);

  const confirm = async (heading: string, lines: string[], label: string) =>
    (await openDialog(doc, {
      title: heading,
      content: lines.map((line) => el(doc, "p", {}, line)),
      dismiss: tr.cancel,
      actions: [{ label, value: "yes" }],
    })) === "yes";

  const name = (chat: ChatSummary) => spell(chat.title) || text.unnamed;

  async function open(chat: ChatSummary) {
    if (options.busy()) return note(tr.chat.busy);
    if (chat.id === list?.current && options.hasTurns()) return void options.onOpened?.();
    // What is on the screen is lost only if it is not one of the saved ones.
    if (options.hasTurns() && !list?.current) {
      if (!(await confirm(text.replaceTitle, [text.replace], text.replaceConfirm))) return;
      if (options.busy()) return note(tr.chat.busy);
    }
    const epoch = options.epoch();
    options.hold(true);
    try {
      const { turns, otherFolder, oldFormat } = await bridge.chatOpen(chat.id);
      if (epoch !== options.epoch()) return;
      const reminders: string[] = [];
      if (otherFolder !== null) reminders.push(text.otherFolder(spell(otherFolder)));
      if (oldFormat) reminders.push(text.hideList);
      options.restore(turns, reminders);
      note(text.opened);
      options.onOpened?.();
    } catch (error) {
      failed(error);
    } finally {
      options.hold(false);
    }
    await refresh();
  }

  async function remove(chat: ChatSummary) {
    if (options.busy()) return note(tr.chat.busy);
    if (!(await confirm(text.removeTitle, [text.removeText(name(chat))], text.removeConfirm))) return;
    if (options.busy()) return note(tr.chat.busy);
    options.hold(true);
    try {
      const { wasCurrent } = await bridge.chatDelete(chat.id);
      if (wasCurrent) options.cleared();
      note(text.removed);
      title.focus();
    } catch (error) {
      failed(error);
    } finally {
      options.hold(false);
    }
    await refresh();
  }

  const row = (chat: ChatSummary) => {
    const label = name(chat);
    const current = chat.id === list?.current;
    const select = button(doc, label, () => open(chat));
    select.setAttribute("class", "history-open");
    select.setAttribute("title", label);
    select.replaceChildren(el(doc, "span", {}, label));
    if (current) select.setAttribute("aria-current", "true");
    const drop = button(doc, "", () => remove(chat));
    drop.setAttribute("class", "history-remove");
    drop.setAttribute("aria-label", text.removeNamed(label));
    drop.setAttribute("title", text.removeNamed(label));
    drop.replaceChildren(icon(doc, "trash"));
    return { element: el(doc, "li", {}, select, drop), words: lower(label) };
  };

  function paint() {
    const { chats, unreadable } = list!;
    const at = now();
    const byGroup = new Map<keyof typeof text.groups, ChatSummary[]>();
    for (const chat of chats) {
      const key = group(chat.updated, at);
      byGroup.set(key, [...(byGroup.get(key) ?? []), chat]);
    }
    groups = (Object.keys(text.groups) as (keyof typeof text.groups)[]).flatMap((key) => {
      const found = byGroup.get(key);
      if (!found) return [];
      const entries = found.map(row);
      const items = el(doc, "ul", {}, ...entries.map((each) => each.element));
      return [{ element: el(doc, "div", {}, el(doc, "h3", {}, text.groups[key]), items), entries }];
    });
    if (chats.length >= SEARCH_FROM) search.removeAttribute("hidden");
    else search.setAttribute("hidden", "");
    body.replaceChildren(
      ...(chats.length ? [] : [el(doc, "p", { class: "hint" }, text.empty)]),
      ...groups.map((each) => each.element),
      none,
      ...(unreadable > 0 ? [el(doc, "p", { class: "hint" }, text.unreadable(unreadable))] : []),
    );
    filter();
  }

  const onlyText = (content: Node[]) => {
    list = null;
    groups = [];
    search.setAttribute("hidden", "");
    body.replaceChildren(...content);
  };

  const turnOn = button(doc, text.turnOn, async () => {
    if (!(await confirm(text.turnOnTitle, text.turnOnText, text.turnOnConfirm))) return;
    try {
      const status = await bridge.settingsSet({ history: true });
      options.onStatus?.(status);
    } catch (error) {
      failed(error);
    }
    await refresh();
  });

  async function refresh(): Promise<void> {
    const mine = ++latest;
    if (!list) body.replaceChildren(el(doc, "p", { class: "hint", role: "status" }, tr.settings.loading));
    try {
      const status = await bridge.status();
      if (mine !== latest) return;
      options.onStatus?.(status);
      const { enabled, locked, explanation } = status.history;
      if (locked && !enabled) return onlyText([el(doc, "p", { class: "hint" }, explanation)]);
      if (!enabled) return onlyText([el(doc, "p", { class: "hint" }, text.off), turnOn]);
      const next = await bridge.chatList();
      if (mine !== latest) return;
      list = next;
      paint();
    } catch (error) {
      if (mine !== latest) return;
      onlyText([notice(doc, problem(error), "error"), button(doc, tr.settings.retry, () => refresh())]);
    }
  }

  return { element, refresh };
}
