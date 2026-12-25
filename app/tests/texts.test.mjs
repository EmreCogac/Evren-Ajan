import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import { tr } from "../src/i18n/tr.ts";
import { aboutScreen } from "../src/screens/about.ts";
import { startScreen } from "../src/screens/start.ts";
import { fakeDocument, settle } from "./dom.mjs";

/** Every text in the table; functions are called with sample values. */
function texts(value) {
  if (typeof value === "string") return [value];
  if (typeof value === "function") return [value("örnek"), value(1234)].map(String);
  return Object.values(value).flatMap(texts);
}

// String and template literals of a TypeScript source; comments and regexes are skipped.
function literals(source) {
  const token =
    /\/\/.*|\/\*[\s\S]*?\*\/|(?<=(?:[(,=:[!&|?{};]|return)\s*)\/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n[])+\/|"((?:\\.|[^"\\\n])*)"|'((?:\\.|[^'\\\n])*)'|`((?:\\.|[^`\\])*)`/g;
  return [...source.matchAll(token)]
    .map((match) => match[1] ?? match[2] ?? match[3]?.replace(/\$\{[^}]*\}/g, " "))
    .filter((literal) => literal !== undefined);
}

// Turkish letters, two words in a row, or one capitalised word.
const looksVisible = (literal) =>
  /[çğıöşüÇĞİÖŞÜ]|\p{L}{2,}[,.:]?\s+\p{L}{2,}|^\p{Lu}\p{Ll}{2,}[.!?…]?$/u.test(literal);

test("the literal finder sees text that a component would show", () => {
  const found = literals('// "not this"\nconst a = "Kaydet"; b(`${n} dosya silindi`); c("notice-info", /"x y"/);');
  assert.deepEqual(found.filter(looksVisible), ["Kaydet", "  dosya silindi"]);
});

test("no visible text is written outside the text table", () => {
  const src = join(import.meta.dirname, "../src");
  const files = readdirSync(src, { recursive: true })
    .map((name) => join(src, name))
    .filter((path) => path.endsWith(".ts") && !relative(src, path).startsWith("i18n"));
  assert.ok(files.length >= 6);
  for (const path of files) {
    const found = literals(readFileSync(path, "utf8")).filter(looksVisible);
    assert.deepEqual(found, [], relative(src, path));
  }
});

test("everything the screens show comes from the text table", async () => {
  const known = new Set([...texts(tr), tr.start.ready("1.2.3")]);
  const doc = fakeDocument();
  const screens = [
    startScreen(doc, { appInfo: async () => ({ version: "1.2.3" }), onAbout() {} }),
    aboutScreen(doc, { onBack() {} }),
  ];
  await settle();
  for (const nodes of screens) {
    const holder = doc.createElement("div");
    holder.replaceChildren(...nodes);
    for (const node of holder.all()) {
      if (node.nodeType === 3) assert.ok(known.has(node.data), node.data);
    }
  }
  assert.equal(readFileSync(join(import.meta.dirname, "../src/index.html"), "utf8").match(/<title>(.*)<\/title>/)[1], tr.windowTitle);
});

test("the start and about views say the app is unofficial", () => {
  const doc = fakeDocument();
  for (const nodes of [
    startScreen(doc, { appInfo: () => new Promise(() => {}), onAbout() {} }),
    aboutScreen(doc, { onBack() {} }),
  ]) {
    assert.match(nodes.map((node) => node.textContent).join(" "), /gayriresmi/);
  }
});

test("no text claims to be official", () => {
  for (const text of texts(tr)) {
    for (const sentence of text.split(/(?<=[.!?;])\s+/)) {
      const rest = sentence.replace(/gayriresmi\p{L}*/giu, "");
      if (/resm[iî]/i.test(rest)) assert.match(rest, /değil/, sentence);
    }
  }
});

test("texts use the informal you and have no English leftovers", () => {
  const formal = /(?<!\p{L})(lütfen\s+\p{L}+(in|ın|un|ün)|\p{L}+(yiniz|yınız|iniz|ınız|unuz|ünüz)|(seç|gir|dene|tıkla|bas|oku|bekle)y?[ıiuü]n)(?!\p{L})/iu;
  const english =
    /(?<!\p{L})(the|and|of|to|is|are|not|error|retry|loading|cancel|ok|yes|no|settings|login|sign|password|key|file|open|close|save|delete|back|about)(?!\p{L})/iu;
  for (const text of texts(tr)) {
    assert.doesNotMatch(text, formal, text);
    assert.doesNotMatch(text, english, text);
  }
});
