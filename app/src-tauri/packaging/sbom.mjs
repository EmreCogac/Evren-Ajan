// Writes a CycloneDX 1.5 SBOM of what one platform's release files contain:
// the Rust crates linked into the app and the CLI (default features) and the npm
// packages that end up in the built page.
// Usage: node sbom.mjs <rust-target-triple> <version> <output-file>
// Needs `npm ci` in app/ first.

import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const [target, version, output] = process.argv.slice(2);
if (!target || !version || !output) {
  console.error("Usage: node sbom.mjs <target> <version> <output>");
  process.exit(2);
}
const root = fileURLToPath(new URL("../../../", import.meta.url));
const app = fileURLToPath(new URL("../../", import.meta.url));
const run = (program, args) =>
  execFileSync(program, args, { cwd: root, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), "utf8");

// `cargo tree` resolves features the way the release build does: without what
// only tests switch on. Proc macros run at build time and are not shipped.
const linked = new Set();
for (const name of ["evren-app", "evren-cli"]) {
  const tree = run("cargo", [
    "tree", "--locked", "--package", name, "--target", target,
    "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}",
  ]);
  for (const line of tree.split("\n")) {
    const match = /^(\S+) v(\S+)/.exec(line);
    if (match) linked.add(`${match[1]} ${match[2]}`);
  }
}

const checksums = new Map();
for (const block of read("Cargo.lock").split("[[package]]")) {
  const field = (key) => new RegExp(`^${key} = "([^"]*)"`, "m").exec(block)?.[1];
  if (field("checksum")) checksums.set(`${field("name")} ${field("version")}`, field("checksum"));
}

const metadata = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked"]));
// Cargo still accepts "MIT/Apache-2.0", which is not an SPDX expression.
const license = (expression) =>
  expression ? [{ expression: expression.replaceAll(/\s*\/\s*/g, " OR ") }] : undefined;

const components = [];
for (const key of linked) {
  const [name, crate] = key.split(" ");
  const pkg = metadata.packages.find((p) => p.name === name && p.version === crate);
  if (!pkg) throw new Error(`no metadata for ${key}`);
  const checksum = checksums.get(key);
  components.push({
    type: "library",
    name,
    version: crate,
    licenses: license(pkg.license),
    // Our own crates are not on crates.io and have no package URL.
    purl: pkg.source ? `pkg:cargo/${name}@${crate}` : undefined,
    hashes: checksum ? [{ alg: "SHA-256", content: checksum }] : undefined,
  });
}

// What esbuild really puts into the page, not what package.json declares.
const esbuild = createRequire(`${app}package.json`)("esbuild");
const bundle = await esbuild.build({
  absWorkingDir: app,
  entryPoints: ["src/main.ts"],
  bundle: true,
  format: "esm",
  write: false,
  metafile: true,
  outdir: "dist",
});
const lock = JSON.parse(read("app/package-lock.json"));
const inPage = new Set();
for (const input of Object.keys(bundle.metafile.inputs)) {
  const match = /^(.*node_modules\/(?:@[^/]+\/)?[^/]+)\//.exec(input);
  if (match) inPage.add(match[1]);
}
for (const path of inPage) {
  const info = lock.packages[path];
  if (!info) throw new Error(`${path} is in the page but not in package-lock.json`);
  const name = path.replace(/^.*node_modules\//, "");
  const [algorithm, digest] = info.integrity.split("-");
  components.push({
    type: "library",
    name,
    version: info.version,
    licenses: license(info.license),
    purl: `pkg:npm/${name.replace(/^@/, "%40")}@${info.version}`,
    hashes: [
      { alg: algorithm.toUpperCase().replace("SHA", "SHA-"), content: Buffer.from(digest, "base64").toString("hex") },
    ],
  });
}

// Shipped code that no lock file names.
components.push({
  type: "library",
  name: "Rust standard library",
  version: run("rustc", ["--version"]).split(" ")[1],
  licenses: license("MIT OR Apache-2.0"),
});
if (target.includes("windows")) {
  components.push(
    {
      type: "library",
      name: "Microsoft WebView2 loader",
      description: "Linked in by the webview2-com-sys crate.",
      licenses: license("BSD-3-Clause"),
    },
    {
      type: "library",
      name: "WiX Toolset installer UI and custom actions",
      version: "3.14",
      description: "Part of the MSI only.",
      licenses: license("MS-RL"),
    },
  );
}

components.sort((a, b) => a.name.localeCompare(b.name, "en"));
for (const component of components) {
  component["bom-ref"] = component.purl ?? `${component.name}@${component.version ?? "unknown"}`;
}

const sbom = {
  bomFormat: "CycloneDX",
  specVersion: "1.5",
  serialNumber: `urn:uuid:${randomUUID()}`,
  version: 1,
  metadata: {
    timestamp: new Date().toISOString(),
    component: {
      type: "application",
      "bom-ref": "evren-ajan",
      name: "Evren Ajan (gayriresmi)",
      version,
      licenses: license("MIT"),
      properties: [{ name: "evren:rust-target", value: target }],
    },
  },
  components,
};
writeFileSync(output, `${JSON.stringify(sbom, null, 2)}\n`);
console.log(`${components.length} components (${inPage.size} npm) for ${target}.`);
