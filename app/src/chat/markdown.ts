/**
 * The part of Markdown that language models use, turned into a plain tree. There
 * is no raw HTML and no image: whatever is not recognised stays visible text.
 * Every pass is linear in the input, and nesting is capped.
 */
import { tr } from "../i18n/tr.ts";
import { spell } from "./hidden.ts";

export type VNode = { tag: string; attrs: Record<string, string>; children: (VNode | string)[] };
export type Block = { node: VNode; line: number };
/** Cells still to be drawn for the whole message; shared by nested blocks. */
type Budget = { cells: number };

const MAX_BLOCK_DEPTH = 8;
const MAX_INLINE_DEPTH = 12;
const MAX_COLUMNS = 64;
// Table cells drawn for one message, header cells included. Every row gets one
// node per column, so without a cap a 64-column table of thousands of lines
// grows far beyond its text. Rows past the cap are shown as plain text.
const MAX_TABLE_CELLS = 4000;
const MAX_URL = 8000;

const h = (tag: string, children: (VNode | string)[] = [], attrs: Record<string, string> = {}): VNode => ({
  tag,
  attrs,
  children,
});

/** Only spaces and tabs; `trim()` would silently drop hidden characters. */
const trimmed = (text: string) => {
  let start = 0;
  let end = text.length;
  while (start < end && (text[start] === " " || text[start] === "\t")) start++;
  while (end > start && (text[end - 1] === " " || text[end - 1] === "\t")) end--;
  return text.slice(start, end);
};

const isBlank = (line: string) => /^[ \t]*$/.test(line);
const indentOf = (line: string) => line.length - line.replace(/^ +/, "").length;

const FENCE = /^( {0,3})(`{3,}(?=[^`]*$)|~{3,})/;
const HEADING = /^ {0,3}(#{1,6})(?=[ \t]|$)/;
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE = /^ {0,3}> ?/;
const ITEM = /^( {0,3})([-*+]|\d{1,9}[.)])( {1,4}(?! )| |\t|$)/;

function cells(line: string): string[] {
  const parts: string[] = [];
  let current = "";
  for (let i = 0; i < line.length; i++) {
    if (line[i] === "\\" && line[i + 1] === "|") {
      current += "|";
      i++;
    } else if (line[i] === "|") {
      parts.push(current);
      current = "";
    } else current += line[i];
  }
  parts.push(current);
  if (parts.length > 1 && isBlank(parts[0])) parts.shift();
  if (parts.length > 1 && isBlank(parts[parts.length - 1])) parts.pop();
  return parts.map(trimmed);
}

/** The column alignments when `lines[i]` is a table header, else null. */
function tableAt(lines: string[], i: number): string[] | null {
  const delimiter = lines[i + 1];
  if (delimiter === undefined || !lines[i].includes("|") || !/^[ \t|:-]+$/.test(delimiter)) return null;
  const marks = cells(delimiter);
  if (marks.length > MAX_COLUMNS || !marks.every((mark) => /^:?-+:?$/.test(mark))) return null;
  if (cells(lines[i]).length !== marks.length) return null;
  return marks.map((mark) => {
    const right = mark.endsWith(":");
    if (mark.startsWith(":")) return right ? "center" : "left";
    return right ? "right" : "";
  });
}

function startsBlock(lines: string[], i: number): boolean {
  const line = lines[i];
  if (FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line)) return true;
  const item = ITEM.exec(line);
  // "2024. yılında" must not turn a sentence into a list.
  if (item && !isBlank(line.slice(item[0].length)) && (!/\d/.test(item[2]) || parseInt(item[2], 10) === 1)) return true;
  return tableAt(lines, i) !== null;
}

export function parseBlocks(
  lines: string[],
  depth = 0,
  budget: Budget = { cells: MAX_TABLE_CELLS },
): Block[] {
  const blocks: Block[] = [];
  let i = 0;
  const push = (line: number, node: VNode) => blocks.push({ node, line });

  while (i < lines.length) {
    const line = lines[i];
    const start = i;
    if (isBlank(line)) {
      i++;
      continue;
    }

    const fence = FENCE.exec(line);
    if (fence) {
      const [, indent, mark] = fence;
      const code: string[] = [];
      for (i++; i < lines.length; i++) {
        const close = /^ {0,3}(`{3,}|~{3,})[ \t]*$/.exec(lines[i]);
        if (close && close[1][0] === mark[0] && close[1].length >= mark.length) {
          i++;
          break;
        }
        code.push(lines[i].slice(Math.min(indent.length, indentOf(lines[i]))));
      }
      push(start, h("pre", [h("code", [spell(code.join("\n"))])], { tabindex: "0" }));
      continue;
    }

    const heading = HEADING.exec(line);
    if (heading) {
      let text = trimmed(line.slice(heading[0].length));
      let end = text.length;
      while (end > 0 && text[end - 1] === "#") end--;
      if (end === 0 || text[end - 1] === " " || text[end - 1] === "\t") text = trimmed(text.slice(0, end));
      // The page already has its own h1.
      push(start, h(`h${Math.min(heading[1].length + 1, 6)}`, inline(text)));
      i++;
      continue;
    }

    if (RULE.test(line)) {
      push(start, h("hr"));
      i++;
      continue;
    }

    if (depth < MAX_BLOCK_DEPTH && QUOTE.test(line)) {
      const inner: string[] = [];
      for (; i < lines.length && QUOTE.test(lines[i]); i++) inner.push(lines[i].replace(QUOTE, ""));
      push(start, h("blockquote", parseBlocks(inner, depth + 1, budget).map((block) => block.node)));
      continue;
    }

    if (depth < MAX_BLOCK_DEPTH && ITEM.test(line)) {
      const parsed = list(lines, i, depth, budget);
      push(start, parsed.node);
      i = parsed.next;
      continue;
    }

    const align = tableAt(lines, i);
    if (align) {
      const row = (tag: string, text: string) => {
        const values = cells(text);
        return h(
          "tr",
          align.map((side, column) =>
            h(tag, inline(values[column] ?? ""), {
              ...(side && { class: `align-${side}` }),
              ...(tag === "th" && { scope: "col" }),
            }),
          ),
        );
      };
      const body: VNode[] = [];
      // Rows past the cell limit are kept as their own plain text, not dropped.
      const rest: string[] = [];
      budget.cells -= align.length;
      for (i += 2; i < lines.length && !isBlank(lines[i]) && lines[i].includes("|"); i++) {
        if (budget.cells >= align.length) {
          body.push(row("td", lines[i]));
          budget.cells -= align.length;
        } else rest.push(lines[i]);
      }
      const table = h("table", [h("thead", [row("th", line)]), h("tbody", body)]);
      // A wide table scrolls by itself, also with the keyboard.
      push(start, h("div", [table], { class: "table-scroll", tabindex: "0" }));
      if (rest.length) push(start + 2 + body.length, h("p", [spell(rest.join("\n"))], { class: "table-rest" }));
      continue;
    }

    const text = [trimmed(line)];
    for (i++; i < lines.length && !isBlank(lines[i]) && !startsBlock(lines, i); i++) text.push(trimmed(lines[i]));
    push(start, h("p", inline(text.join("\n"))));
  }
  return blocks;
}

function list(
  lines: string[],
  from: number,
  depth: number,
  budget: Budget,
): { node: VNode; next: number } {
  const first = ITEM.exec(lines[from])!;
  const ordered = /\d/.test(first[2]);
  const items: VNode[] = [];
  let loose = false;
  const contents: Block[][] = [];
  let i = from;

  while (i < lines.length) {
    const marker = ITEM.exec(lines[i]);
    if (!marker || /\d/.test(marker[2]) !== ordered || RULE.test(lines[i])) break;
    const content = marker[0].length + (marker[3] === "" ? 1 : 0);
    // Models often indent nested lists by less than the marker width.
    const needed = Math.min(content, marker[1].length + 2);
    const own = [lines[i].slice(marker[0].length)];
    let next = i + 1;
    let gap = false;
    while (next < lines.length) {
      const line = lines[next];
      if (isBlank(line)) {
        let after = next;
        while (after < lines.length && isBlank(lines[after])) after++;
        if (after < lines.length && indentOf(lines[after]) >= needed) {
          for (; next < after; next++) own.push("");
          gap = true;
          continue;
        }
        const sibling = after < lines.length ? ITEM.exec(lines[after]) : null;
        if (sibling && /\d/.test(sibling[2]) === ordered) {
          loose = true;
          next = after;
        }
        break;
      }
      if (indentOf(line) >= needed) own.push(line.slice(Math.min(content, indentOf(line))));
      else if (!ITEM.test(line) && !startsBlock(lines, next) && !isBlank(own[own.length - 1])) own.push(line);
      else break;
      next++;
    }
    const parsed = parseBlocks(own, depth + 1, budget);
    if (gap && parsed.length > 1) loose = true;
    contents.push(parsed);
    i = next;
  }

  for (const blocks of contents) {
    const children: (VNode | string)[] = [];
    for (const { node } of blocks) {
      if (!loose && node.tag === "p") children.push(...node.children);
      else children.push(node);
    }
    items.push(h("li", children));
  }
  const number = parseInt(first[2], 10);
  return { node: h(ordered ? "ol" : "ul", items, ordered && number !== 1 ? { start: String(number) } : {}), next: i };
}

/** Where each bracket or parenthesis closes, found once for the whole text. */
function pairs(text: string, open: string, close: string): Map<number, number> {
  const found = new Map<number, number>();
  const stack: number[] = [];
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "\\") i++;
    else if (text[i] === open) stack.push(i);
    else if (text[i] === close && stack.length) found.set(stack.pop()!, i);
  }
  return found;
}

/** The start of every backtick run, listed by the run's length. */
function backtickRuns(text: string): Map<number, number[]> {
  const runs = new Map<number, number[]>();
  for (let i = 0; i < text.length; i++) {
    if (text[i] !== "`") continue;
    let end = i;
    while (text[end] === "`") end++;
    const list = runs.get(end - i);
    if (list) list.push(i);
    else runs.set(end - i, [i]);
    i = end - 1;
  }
  return runs;
}

/** A web address that may be offered for opening, in the form the browser would use. */
export function safeUrl(raw: string): string | null {
  if (raw.length > MAX_URL) return null;
  try {
    const url = new URL(raw);
    return ["http", "https"].includes(url.protocol.slice(0, -1)) && url.hostname ? url.href : null;
  } catch {
    return null;
  }
}

/** A link is not an anchor, so the window can never navigate. See `view.ts`. */
function link(label: (VNode | string)[], href: string, raw: string): VNode[] {
  const nodes = [h("button", label, { type: "button", class: "link", "data-href": href, "data-written": raw })];
  const shown = label.length === 1 && label[0] === spell(href);
  if (!shown) nodes.push(h("span", [` (${spell(href)})`], { class: "address" }));
  return nodes;
}

/** An emphasis mark still waiting to be closed; `inner` is the nesting depth after it. */
type Opener = { mark: string; count: number; at: number; inner: number };
type Out = (VNode | string)[];

const PUNCTUATION = /[\s\p{P}\p{S}]/u;
const WORD = /[\p{L}\p{N}]/u;
const BARE_URL = /https?:[/][/][^\s<>"`]*/iy;
const ESCAPABLE = /[!-/:-@[-`{-~]/;

export function inline(source: string, inLink = false): Out {
  const out: Out = [];
  const openers: Opener[] = [];
  const open: Record<string, number> = { "*": 0, _: 0 };
  const brackets = pairs(source, "[", "]");
  const parens = pairs(source, "(", ")");
  const runs = backtickRuns(source);
  const runCursor = new Map<number, number>();
  let text = "";

  const flush = () => {
    if (text) out.push(spell(text));
    text = "";
  };

  const nest = (depth: number) => {
    const top = openers.at(-1);
    if (top) top.inner = Math.max(top.inner, depth);
  };
  const emphasis = (mark: string, count: number, canOpen: boolean, canClose: boolean) => {
    flush();
    while (canClose && count > 0 && open[mark] > 0) {
      let opener: Opener;
      let inner = 0;
      do {
        opener = openers.pop()!;
        open[opener.mark]--;
        inner = Math.max(inner, opener.inner);
      } while (opener.mark !== mark);
      if (inner >= MAX_INLINE_DEPTH) {
        nest(inner);
        break;
      }
      const used = count >= 2 && opener.count >= 2 ? 2 : 1;
      const node = h(used === 2 ? "strong" : "em", out.splice(opener.at + 1));
      opener.count -= used;
      count -= used;
      if (opener.count > 0) {
        out[opener.at] = mark.repeat(opener.count);
        openers.push({ ...opener, inner: 0 });
        open[mark]++;
      } else out.length = opener.at;
      out.push(node);
      nest(inner + 1);
    }
    if (count > 0) {
      out.push(mark.repeat(count));
      if (canOpen) {
        openers.push({ mark, count, at: out.length - 1, inner: 0 });
        open[mark]++;
      }
    }
  };

  for (let i = 0; i < source.length; i++) {
    const c = source[i];
    if (c === "\\" && i + 1 < source.length && ESCAPABLE.test(source[i + 1])) {
      text += source[++i];
    } else if (c === "\n") {
      flush();
      out.push(h("br"));
    } else if (c === "`") {
      let end = i;
      while (source[end] === "`") end++;
      const length = end - i;
      const list = runs.get(length) ?? [];
      let cursor = runCursor.get(length) ?? 0;
      while (cursor < list.length && list[cursor] <= i) cursor++;
      runCursor.set(length, cursor);
      const close = list[cursor];
      if (close === undefined) {
        text += source.slice(i, end);
        i = end - 1;
        continue;
      }
      let code = source.slice(end, close).replaceAll("\n", " ");
      if (code.length > 2 && code.startsWith(" ") && code.endsWith(" ") && !isBlank(code)) code = code.slice(1, -1);
      flush();
      out.push(h("code", [spell(code)]));
      i = close + length - 1;
    } else if (c === "[" || (c === "!" && source[i + 1] === "[")) {
      const open = c === "!" ? i + 1 : i;
      const close = brackets.get(open);
      const end = close !== undefined && source[close + 1] === "(" ? parens.get(close + 1) : undefined;
      if (close === undefined || end === undefined || (inLink && c === "[")) {
        text += c;
        continue;
      }
      const label = source.slice(open + 1, close);
      const target = /^<?([^\s<>]*)>?(?:[ \t\n]+(?:"[^"]*"|'[^']*'))?$/.exec(trimmed(source.slice(close + 2, end)));
      if (c === "!") {
        // Never loaded: the description is all that is shown.
        flush();
        out.push(h("span", [spell(tr.markdown.image(label))], { class: "image-omitted" }));
        i = end;
        continue;
      }
      const href = target ? safeUrl(target[1]) : null;
      if (!target || !href) {
        text += c;
        continue;
      }
      flush();
      const shown = inline(label || target[1], true);
      out.push(...link(shown, href, target[1]));
      i = end;
    } else if ((c === "h" || c === "H") && !inLink && !WORD.test(source[i - 1] ?? "")) {
      BARE_URL.lastIndex = i;
      const match = BARE_URL.exec(source);
      if (!match) {
        text += c;
        continue;
      }
      const raw = trimUrl(match[0]);
      const href = safeUrl(raw);
      if (href) {
        flush();
        out.push(...link([spell(raw)], href, raw));
      } else text += raw;
      i += raw.length - 1;
    } else if (c === "*" || c === "_") {
      let end = i;
      while (source[end] === c) end++;
      const before = source[i - 1] ?? " ";
      const after = source[end] ?? " ";
      const left = !/\s/.test(after) && (!PUNCTUATION.test(after) || PUNCTUATION.test(before));
      const right = !/\s/.test(before) && (!PUNCTUATION.test(before) || PUNCTUATION.test(after));
      // Underscores inside a word are part of it, as in `[[TCKN_1_c3fa]]`.
      const canOpen = left && (c === "*" || !right || PUNCTUATION.test(before));
      const canClose = right && (c === "*" || !left || PUNCTUATION.test(after));
      emphasis(c, end - i, canOpen, canClose);
      i = end - 1;
    } else text += c;
  }
  flush();
  return out;
}

/** Sentence punctuation after an address does not belong to it. */
function trimUrl(url: string): string {
  let open = 0;
  let close = 0;
  for (const c of url) {
    if (c === "(") open++;
    else if (c === ")") close++;
  }
  let end = url.length;
  for (; end > 0; end--) {
    const c = url[end - 1];
    if (c === ")" && close > open) close--;
    else if (!".,;:!?'*_]}".includes(c)) break;
  }
  return url.slice(0, end);
}
