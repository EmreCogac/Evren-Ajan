import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { spell } from "../src/chat/hidden.ts";
import { isDeceptive } from "../src/chat/link.ts";
import { parseBlocks } from "../src/chat/markdown.ts";
import { createMarkdownView } from "../src/chat/view.ts";
import { tr } from "../src/i18n/tr.ts";
import { fakeDocument, settle } from "./dom.mjs";

const sync = (run) => run();

function html(node) {
  if (node.nodeType === 3) return node.data;
  const tag = node.tagName.toLowerCase();
  const attrs = [...node.attributes].map(([name, value]) => ` ${name}="${value}"`).sort().join("");
  return `<${tag}${attrs}>${node.childNodes.map(html).join("")}</${tag}>`;
}

function render(markdown, piece = Infinity, options = {}) {
  const doc = fakeDocument();
  const view = createMarkdownView(doc, { openLink() {}, schedule: sync, ...options });
  for (let i = 0; i < markdown.length; i += piece) view.append(markdown.slice(i, i + piece));
  view.finish();
  return { doc, view, root: view.element, out: view.element.childNodes.map(html).join("") };
}

const out = (markdown) => render(markdown).out;

test("the common constructs", () => {
  assert.equal(out("# Başlık\n\nBir **kalın** ve *eğik* `kod`."), "<h2>Başlık</h2><p>Bir <strong>kalın</strong> ve <em>eğik</em> <code>kod</code>.</p>");
  assert.equal(out("***ikisi***"), "<p><em><strong>ikisi</strong></em></p>");
  assert.equal(out("bir\niki"), "<p>bir<br></br>iki</p>");
  assert.equal(out("```py\na = 1\n**x**\n```\nson"), '<pre tabindex="0"><code>a = 1\n**x**</code></pre><p>son</p>');
  assert.equal(out("- a\n- b\n  - c\n\n3. x\n4. y"), '<ul><li>a</li><li>b<ul><li>c</li></ul></li></ul><ol start="3"><li>x</li><li>y</li></ol>');
  assert.equal(out("1. a\n\n2. b"), "<ol><li><p>a</p></li><li><p>b</p></li></ol>");
  assert.equal(out("> alıntı\n> - m"), "<blockquote><p>alıntı</p><ul><li>m</li></ul></blockquote>");
  assert.equal(
    out("Liste:\n| Ad | Not |\n|:---|---:|\n| a \\| b | 5 |\n| c |"),
    '<p>Liste:</p><div class="table-scroll" tabindex="0"><table><thead><tr><th class="align-left" scope="col">Ad</th><th class="align-right" scope="col">Not</th></tr></thead>' +
      '<tbody><tr><td class="align-left">a | b</td><td class="align-right">5</td></tr><tr><td class="align-left">c</td><td class="align-right"></td></tr></tbody></table></div>',
  );
});

test("ordinary text stays ordinary", () => {
  for (const text of [
    "TC: [[TCKN_1_c3fa]] ve [[IBAN_2_0a1b]].",
    "dosya_adi_son.xlsx",
    "yıl 2024. sonuç: 5 * 3 = 15",
    "a ** b",
    "[1] bkz. [not]",
    "kapanmayan **kalın",
  ]) {
    assert.equal(out(text), `<p>${text}</p>`);
  }
  // A number at the start of a line does not cut a sentence into a list.
  assert.equal(out("Yıl\n2024. idi"), "<p>Yıl<br></br>2024. idi</p>");
  assert.equal(out("**[[TCKN_1_c3fa]]**"), "<p><strong>[[TCKN_1_c3fa]]</strong></p>");
});

test("raw HTML is only text and images are never loaded", () => {
  const source = '<script>alert(1)</script>\n<img src=x onerror=alert(1)>\n![gizli](https://kotu.example/a.png?q=veri)\n[![i](https://kotu.example/b.png)](https://kotu.example)';
  const { root } = render(source);
  const tags = new Set(root.all().filter((node) => node.nodeType === 1).map((node) => node.tagName));
  assert.deepEqual([...tags].sort(), ["BR", "BUTTON", "P", "SPAN"]);
  assert.ok(root.textContent.includes("<script>alert(1)</script>"));
  assert.ok(root.textContent.includes("<img src=x onerror=alert(1)>"));
  assert.ok(root.textContent.includes(tr.markdown.image("gizli")));
  assert.ok(!root.textContent.includes("a.png"));
  for (const node of root.all().filter((n) => n.nodeType === 1)) {
    assert.ok(![...node.attributes.keys()].some((name) => /^(src|href|style|srcset|on)/.test(name)));
  }
});

test("a link shows its real address; other schemes are not links", () => {
  const { root } = render("[https://meb.gov.tr/](https://kotu.example/x)");
  const [button] = root.find("button");
  assert.equal(button.getAttribute("data-href"), "https://kotu.example/x");
  assert.ok(root.textContent.includes("(https://kotu.example/x)"));
  for (const text of [
    "[a](javascript:alert(1))",
    "[a](data:text/html;base64,xx)",
    "[a](file:///etc/passwd)",
    "[a](ms-msdt:x)",
    "[a](//kotu.example)",
    "[a](/yerel)",
    "[a](vbscript:x)",
    "<javascript:alert(1)>",
  ]) {
    const { root } = render(text);
    assert.equal(root.find("button").length, 0, text);
    assert.equal(root.textContent, text);
  }
});

test("bare addresses become links without the sentence punctuation", () => {
  const { root } = render("Bak: https://ornek.example/a_b_(c). Sonra (http://ornek.example/d), **https://ornek.example/e**");
  assert.deepEqual(
    root.find("button").map((b) => b.getAttribute("data-href")),
    ["https://ornek.example/a_b_(c)", "http://ornek.example/d", "https://ornek.example/e"],
  );
});

test("an address is reported only after the user confirms it", async () => {
  const opened = [];
  const { doc, root } = render("[a](https://ornek.example/x)", Infinity, { openLink: (href) => opened.push(href) });
  const [link] = root.find("button");
  const press = async (which) => {
    // The listener sits on the view, so the click bubbles up to it.
    link.click();
    const dialog = doc.body.childNodes[0];
    assert.ok(dialog.textContent.includes("https://ornek.example/x"));
    assert.ok(dialog.textContent.includes(tr.link.site("ornek.example")));
    assert.ok(!dialog.textContent.includes(tr.link.deceptive));
    if (which === null) dialog.close();
    else dialog.find("button")[which].click();
    await settle();
  };
  await press(null);
  await press(0);
  assert.deepEqual(opened, []);
  await press(1);
  assert.deepEqual(opened, ["https://ornek.example/x"]);
});

test("misleading addresses are pointed out", () => {
  const check = (written) => isDeceptive(written, new URL(written).href);
  assert.equal(check("https://www.meb.gov.tr/duyuru/ğ"), false);
  assert.equal(check("https://MEB.gov.tr"), false);
  for (const written of [
    "https://meb.gov.tr@kotu.example/",
    "https://mеb.gov.tr/", // Cyrillic e
    "https://xn--80ak6aa92e.com/",
    "https://me\u200Bb.gov.tr/",
    "https://ornek.example/\u202Egpj.exe",
    "https://%6d%65b.gov.tr/",
    "https:\\\\kotu.example",
  ]) {
    assert.ok(check(written), written);
  }
});

test("hidden characters are spelled out in text, code and addresses", async () => {
  const { doc, root } = render("a\u202Eb `c\u200Bd` [e\u2066](https://ornek.example/\u202E) <\u0007>\n```\n\u{E0041}\n```");
  const text = root.textContent;
  for (const mark of ["<U+202E>", "<U+200B>", "<U+2066>", "<U+0007>", "<U+E0041>"]) assert.ok(text.includes(mark), mark);
  assert.equal(spell(text), text, "nothing hidden is left");
  root.find("button")[0].click();
  const dialog = doc.body.childNodes[0];
  assert.ok(dialog.textContent.includes(tr.link.deceptive));
  assert.equal(spell(dialog.textContent), dialog.textContent);
});

test("the hidden set is the one of crates/core/src/text.rs", () => {
  const rust = readFileSync(join(import.meta.dirname, "../../crates/core/src/text.rs"), "utf8");
  const body = rust.slice(rust.indexOf("pub fn is_hidden"), rust.indexOf("fn has_unsupported_bom"));
  const ranges = [...body.matchAll(/'\\u\{([0-9A-F]+)\}'(?:\.\.='\\u\{([0-9A-F]+)\}')?/g)].map((m) => [
    parseInt(m[1], 16),
    parseInt(m[2] ?? m[1], 16),
  ]);
  assert.ok(ranges.length > 15);
  for (let code = 0; code <= 0x10ffff; code++) {
    if (code >= 0xd800 && code <= 0xdfff) continue;
    const c = String.fromCodePoint(code);
    const control = /\p{Cc}/u.test(c) && c !== "\t" && c !== "\n";
    const hidden = control || ranges.some(([from, to]) => code >= from && code <= to);
    if ((spell(c) !== c) !== hidden) assert.fail(`U+${code.toString(16)}`);
  }
});

const sample = [
  "# Başlık",
  "",
  "Giriş **kalın** metin",
  "ikinci satır https://ornek.example/a.",
  "",
  "1. bir",
  "2. iki",
  "",
  "   devamı",
  "",
  "- [[TCKN_1_c3fa]]",
  "  - iç",
  "",
  "Tablo:",
  "a | b",
  "--|--",
  "1 | 2",
  "",
  "> alıntı",
  "```",
  "kod",
  "",
  "kod",
  "```",
  "-5 derece",
  "---",
  "son\r",
  "satır",
].join("\n");

test("a stream gives the same result as the whole text, however it is cut", () => {
  for (const text of [sample, sample.replaceAll("\n", "\r\n"), "a\n- \n-5\nx | y\n|--\n|--x", "~~~\n```\n~~~\n## c ##"]) {
    const whole = render(text).out;
    for (const size of [1, 2, 3, 7, 13]) assert.equal(render(text, size).out, whole, `${size}: ${text}`);
  }
});

test("finished blocks and the growing one keep their nodes", () => {
  const doc = fakeDocument();
  const view = createMarkdownView(doc, { openLink() {}, schedule: sync });
  view.append("ilk\n\nikinci\n\nüçü");
  const [first, second, third] = view.element.childNodes;
  const thirdText = third.childNodes[0];
  view.append("ncü **ka");
  view.append("lın**\n\ndört\nson\n");
  assert.equal(view.element.childNodes[0], first);
  assert.equal(view.element.childNodes[1], second);
  assert.equal(view.element.childNodes[2], third);
  assert.equal(third.childNodes[0], thirdText);
});

test("pieces that arrive before the next frame are rendered once", () => {
  const waiting = [];
  const doc = fakeDocument();
  const view = createMarkdownView(doc, { openLink() {}, schedule: (run) => waiting.push(run) });
  for (const piece of ["a", "b", "c"]) view.append(piece);
  assert.equal(waiting.length, 1);
  waiting[0]();
  assert.equal(view.element.textContent, "abc");
  view.append("d");
  view.finish();
  assert.equal(view.element.textContent, "abcd");
  waiting[1]();
  assert.equal(view.element.childNodes.length, 1);
});

test("hostile and long input stays fast and shallow", () => {
  const n = 20_000;
  const nasty = [
    "[".repeat(n),
    "[a](".repeat(n),
    "![".repeat(n),
    "*a ".repeat(n),
    "*a **b ".repeat(n) + "c** d* ".repeat(n),
    "_".repeat(n) + "a" + "*".repeat(n),
    "`".repeat(n) + "a",
    Array.from({ length: 300 }, (_, i) => "`".repeat(i + 1)).join("a"),
    "> ".repeat(n) + "x",
    "- ".repeat(n) + "x",
    Array.from({ length: 2000 }, (_, i) => " ".repeat(i) + "- x").join("\n"),
    "-" + " -".repeat(n) + " x",
    "# " + "#".repeat(n) + "x",
    "|".repeat(n) + "\n" + "|".repeat(n),
    "a|b\n" + "-|".repeat(n),
    "http://".repeat(n),
    "http://a.example/" + "(".repeat(n) + ")".repeat(n),
    "h".repeat(10 * n),
    "[a](" + " ".repeat(n) + '"' + " ".repeat(n) + ")",
    "- a\n" + "\n".repeat(n) + "b",
    "a\n".repeat(n),
    "\u202E".repeat(n),
  ];
  for (const text of nasty) {
    const started = performance.now();
    const blocks = parseBlocks(text.split("\n"));
    const depth = (node) => (typeof node === "string" ? 0 : 1 + node.children.reduce((max, child) => Math.max(max, depth(child)), 0));
    assert.ok(Math.max(0, ...blocks.map((block) => depth(block.node))) < 50, text.slice(0, 20));
    assert.ok(performance.now() - started < 1500, `${text.slice(0, 30)}: ${performance.now() - started} ms`);
  }
});

test("a table with too many cells is cut, and every line of it is still shown", () => {
  const columns = 64;
  const header = "|" + " h |".repeat(columns);
  const delimiter = "|" + " - |".repeat(columns);
  const rows = Array.from({ length: 5000 }, (_, i) => `| r${i} |`);
  const text = [header, delimiter, ...rows].join("\n");
  const count = (node) => (typeof node === "string" ? 0 : 1 + node.children.reduce((sum, child) => sum + count(child), 0));

  const blocks = parseBlocks(text.split("\n"));
  const nodes = blocks.reduce((sum, block) => sum + count(block.node), 0);
  assert.ok(nodes < 4500, `${nodes} nodes`);
  // The cap is for the whole message, so more tables do not add up without limit.
  const many = parseBlocks([text, "", text, "", text].join("\n").split("\n"));
  assert.ok(many.reduce((sum, block) => sum + count(block.node), 0) < 4500 + 3 * 64 + 10);

  const [scroll, rest] = blocks.map((block) => block.node);
  const drawn = scroll.children[0].children[1].children.length;
  assert.ok(drawn > 0 && drawn < rows.length);
  assert.equal(rest.attrs.class, "table-rest");
  assert.equal(rest.children[0], rows.slice(drawn).join("\n"));
  assert.ok(rest.children[0].endsWith("| r4999 |"));

  // The same text, streamed in pieces, gives the same nodes.
  assert.equal(render(text, 500).out, render(text).out);
});

test("a long streamed answer does not slow down with its length", () => {
  const started = performance.now();
  render("Bir paragraf **kalın** ve `kod`.\n\n".repeat(3000), 40);
  assert.ok(performance.now() - started < 3000, `${performance.now() - started} ms`);
});

test("the variation selector and the joiner are kept only inside real emoji sequences", () => {
  const kept = ["\u26A0\uFE0F", "\u2764\uFE0F", "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}", "\u{1F3F3}\uFE0F\u200D\u{1F308}", "\u{1F469}\u{1F3FD}\u200D\u{1F4BB}", "1\uFE0F\u20E3", "#\uFE0F\u20E3"];
  for (const emoji of kept) assert.equal(spell(`a ${emoji} b`), `a ${emoji} b`, emoji);
  const spelled = [
    ["a\uFE0F", "a<U+FE0F>"],
    ["\uFE0F", "<U+FE0F>"],
    ["1\uFE0F", "1<U+FE0F>"],
    ["\u26A0\uFE0F\uFE0F", "\u26A0\uFE0F<U+FE0F>"],
    ["\u26A0\uFE0E", "\u26A0<U+FE0E>"],
    ["a\u200Db", "a<U+200D>b"],
    ["\u{1F468}\u200D", "\u{1F468}<U+200D>"],
    ["\u{1F468}\u200Da", "\u{1F468}<U+200D>a"],
    ["a\u200D\u{1F468}", "a<U+200D>\u{1F468}"],
    ["\u{1F468}\u200D\u200D\u{1F469}", "\u{1F468}<U+200D><U+200D>\u{1F469}"],
    ["\u{1F468}\u200B\u{1F469}", "\u{1F468}<U+200B>\u{1F469}"],
    ["\u{1F468}\u202E\uFE0F", "\u{1F468}<U+202E><U+FE0F>"],
  ];
  for (const [raw, shown] of spelled) assert.equal(spell(raw), shown, JSON.stringify(raw));
});

test("an emoji split between two streamed pieces ends up whole", () => {
  const view = createMarkdownView(fakeDocument(), { openLink() {}, schedule: (render) => render() });
  view.append("Dikkat \u26A0");
  view.append("\uFE0F");
  view.finish();
  assert.equal(view.element.textContent, "Dikkat \u26A0\uFE0F");
});
