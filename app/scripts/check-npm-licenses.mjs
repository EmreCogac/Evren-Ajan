// Fails when a package in package-lock.json has no license or one outside the allow list.
// Usage: node scripts/check-npm-licenses.mjs [path/to/package-lock.json]
// The same allow list is used by deny.toml for the Rust crates.

import { readFileSync } from "node:fs";

const ALLOWED = new Set([
  "MIT",
  "Apache-2.0",
  "Apache-2.0 WITH LLVM-exception",
  "BSD-3-Clause",
  "ISC",
  "Zlib",
  "Unicode-3.0",
  "CDLA-Permissive-2.0",
]);

// Evaluates an SPDX-style expression ("A OR B", "A AND (B OR C)").
// Returns true when the expression is satisfied by the allow list.
// Throws on anything it does not understand, so an odd value fails the check.
function isAllowed(expression) {
  const tokens = expression.match(/\(|\)|[^\s()]+(?: WITH [^\s()]+)?|AND|OR/g) ?? [];
  let pos = 0;

  function parseOr() {
    let result = parseAnd();
    while (tokens[pos] === "OR") {
      pos++;
      result = parseAnd() || result;
    }
    return result;
  }

  function parseAnd() {
    let result = parseAtom();
    while (tokens[pos] === "AND") {
      pos++;
      result = parseAtom() && result;
    }
    return result;
  }

  function parseAtom() {
    const token = tokens[pos++];
    if (token === "(") {
      const inner = parseOr();
      if (tokens[pos++] !== ")") throw new Error(`unbalanced parentheses in "${expression}"`);
      return inner;
    }
    if (token === undefined || token === ")" || token === "AND" || token === "OR") {
      throw new Error(`cannot read license "${expression}"`);
    }
    return ALLOWED.has(token);
  }

  const result = parseOr();
  if (pos !== tokens.length) throw new Error(`cannot read license "${expression}"`);
  return result;
}

function findProblems(lock) {
  const problems = [];
  for (const [path, info] of Object.entries(lock.packages ?? {})) {
    if (path === "") continue; // the root project itself
    const name = path.replace(/^.*node_modules\//, "");
    if (typeof info.license !== "string" || info.license === "") {
      problems.push(`${name}: no license in package-lock.json`);
      continue;
    }
    try {
      if (!isAllowed(info.license)) {
        problems.push(`${name}: license "${info.license}" is not allowed`);
      }
    } catch (error) {
      problems.push(`${name}: ${error.message}`);
    }
  }
  return problems;
}

const file = process.argv[2] ?? "package-lock.json";
const lock = JSON.parse(readFileSync(file, "utf8"));
const problems = findProblems(lock);
if (problems.length > 0) {
  console.error(`npm license check failed for ${file}:`);
  for (const problem of problems) console.error(`  - ${problem}`);
  process.exit(1);
}
const count = Object.keys(lock.packages ?? {}).length - 1;
console.log(`npm license check passed: ${count} packages in ${file} use an allowed license.`);
