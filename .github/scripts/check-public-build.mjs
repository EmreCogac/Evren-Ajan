// Fails when a public build holds provider code ("Açık Mod").
//
//   node check-public-build.mjs tree [--open]
//   node check-public-build.mjs binary [--open] <program>...
//
// `--open` turns the question around and is run on an open build, to show that
// the same check finds the code when it is there.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";

const root = new URL("../../", import.meta.url);
const [mode, ...rest] = process.argv.slice(2);
const open = rest.includes("--open");
const paths = rest.filter((argument) => argument !== "--open");
const fail = (message) => {
  console.error(message);
  process.exit(1);
};

if (mode === "tree") {
  for (const name of ["evren-app", "evren-cli"]) {
    const args = ["tree", "--locked", "--package", name, "--edges", "normal", "--target", "all", "--prefix", "none"];
    if (open) args.push("--features", `${name}/open-providers`);
    const tree = execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
    // Guards against a tree that is empty or printed in another shape.
    if (!/^evren-core /m.test(tree)) fail(`${name}: the dependency tree could not be read.`);
    if (/^evren-providers /m.test(tree) !== open) {
      fail(`${name}: evren-providers ${open ? "is missing from the open build" : "is in the public build"}.`);
    }
    console.log(`${name}: dependency tree is as expected for the ${open ? "open" : "public"} build.`);
  }
} else if (mode === "binary" && paths.length > 0) {
  const source = readFileSync(new URL("crates/providers/src/strings.rs", root), "utf8");
  const strings = [...source.matchAll(/^pub const \w+: &str =\s*"([^"\\]+)";/gm)].map((match) => match[1]);
  const declared = source.match(/^pub const /gm)?.length ?? 0;
  if (strings.length === 0 || strings.length !== declared) fail("strings.rs could not be read completely.");

  for (const path of paths) {
    const program = readFileSync(existsSync(path) ? path : `${path}.exe`);
    const wrong = strings.filter((text) => program.includes(text) !== open);
    if (wrong.length > 0) {
      fail(`${path}: ${open ? "not found in the open build" : "provider text in the public build"}:\n  ${wrong.join("\n  ")}`);
    }
    console.log(`${path}: ${open ? "holds all" : "holds none"} of the ${strings.length} provider strings.`);
  }
} else {
  fail("usage: check-public-build.mjs tree [--open] | binary [--open] <program>...");
}
