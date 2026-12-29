// Writes the list and license texts of everything built into the release, from
// Cargo.lock and app/package-lock.json.
// Usage: node third-party-licenses.mjs <rust-target-triple> <output-file>
// Needs `npm ci` in app/ first.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const [target, output] = process.argv.slice(2);
if (!target || !output) {
  console.error("Usage: node third-party-licenses.mjs <target> <output>");
  process.exit(2);
}
const root = fileURLToPath(new URL("../../../", import.meta.url));
const LICENSE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)/i;

// Standard texts, for packages that name a license but ship no file with it.
const DISCLAIMER = `THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;
const MIT_TEXT = `MIT License (copyright: the authors named in the list above)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

${DISCLAIMER}`;
const BSD3_TEXT = `BSD 3-Clause License (copyright: the authors or the company named above)

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.
3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

function licenseTexts(dir) {
  const texts = [];
  for (const name of readdirSync(dir).sort()) {
    if (!LICENSE_FILE.test(name)) continue;
    const path = join(dir, name);
    const files = statSync(path).isDirectory()
      ? readdirSync(path).sort().map((file) => join(path, file))
      : [path];
    for (const file of files) {
      if (statSync(file).isFile()) texts.push(readFileSync(file, "utf8").replaceAll("\r\n", "\n").trim());
    }
  }
  return texts;
}

const metadata = JSON.parse(
  execFileSync(
    "cargo",
    ["metadata", "--format-version", "1", "--locked", "--filter-platform", target],
    { cwd: root, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 },
  ),
);
const packages = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
const queue = metadata.packages
  .filter((pkg) => ["evren-app", "evren-cli"].includes(pkg.name))
  .map((pkg) => pkg.id);
const seen = new Set(queue);
while (queue.length > 0) {
  for (const dep of nodes.get(queue.pop()).deps) {
    // Dev and build dependencies are not part of the shipped programs.
    if (!dep.dep_kinds.some((kind) => kind.kind === null) || seen.has(dep.pkg)) continue;
    seen.add(dep.pkg);
    queue.push(dep.pkg);
  }
}

const members = new Set(metadata.workspace_members);
const entries = [...seen]
  .filter((id) => !members.has(id))
  .map((id) => {
    const pkg = packages.get(id);
    return {
      name: pkg.name,
      version: pkg.version,
      license: pkg.license ?? "see license text",
      authors: pkg.authors.join(", "),
      source: `https://crates.io/crates/${pkg.name}/${pkg.version}`,
      texts: licenseTexts(dirname(pkg.manifest_path)),
    };
  });

const lock = JSON.parse(readFileSync(join(root, "app/package-lock.json"), "utf8"));
for (const [path, info] of Object.entries(lock.packages)) {
  if (path === "" || info.dev) continue;
  const name = path.replace(/^.*node_modules\//, "");
  const dir = join(root, "app", path);
  if (!existsSync(dir)) {
    console.error(`${name} is not installed; run npm ci in app/.`);
    process.exit(1);
  }
  entries.push({
    name,
    version: info.version,
    license: info.license,
    source: `https://www.npmjs.com/package/${name}/v/${info.version}`,
    texts: licenseTexts(dir),
  });
}
entries.sort((a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en"));

// Linked into the Windows programs by the webview2-com-sys package.
const windows = target.includes("windows");

const texts = new Map();
for (const entry of entries) {
  for (const text of entry.texts) {
    if (!texts.has(text)) texts.set(text, []);
    texts.get(text).push(`${entry.name} ${entry.version}`);
  }
}

const line = "=".repeat(78);
const describe = (entry) => `${entry.name} ${entry.version} — ${entry.license} — ${entry.source}`;
const credit = (entry) => (entry.authors ? `${describe(entry)} — ${entry.authors}` : describe(entry));
const mpl = entries.filter((entry) => entry.license.includes("MPL-2.0"));
const bare = entries.filter((entry) => entry.texts.length === 0);
const parts = [
  "Evren Ajan (gayriresmi) — üçüncü taraf bileşenler ve lisansları",
  "Third-party components built into this release, with their licenses.",
  `Rust target: ${target}. The Rust standard library (MIT OR Apache-2.0) is also included.`,
  "",
  line,
  "MPL-2.0 notice",
  "The components below are under the Mozilla Public License 2.0 and are used unmodified.",
  "Their source code is available at the address next to each of them.",
  "",
  ...(mpl.length > 0 ? mpl.map(describe) : ["(none)"]),
  "",
  line,
  `All components (${entries.length})`,
  "",
  ...entries.map(describe),
  "",
  line,
  "Components whose package carries no license file (the license named above applies)",
  "",
  ...(bare.length > 0 ? bare.map(credit) : ["(none)"]),
];
if (windows) {
  parts.push(
    "",
    line,
    "Microsoft WebView2 loader library (Microsoft.Web.WebView2 SDK), BSD-3-Clause.",
    "Copyright (C) Microsoft Corporation. All rights reserved.",
  );
}
if (windows || bare.length > 0) {
  parts.push("", line, "Standard license texts", "", MIT_TEXT, "", BSD3_TEXT);
}
for (const [text, users] of texts) {
  parts.push("", line, `Applies to: ${users.join(", ")}`, "", text);
}
writeFileSync(output, `${parts.join("\n")}\n`);
console.log(`${entries.length} components (${mpl.length} MPL-2.0, ${bare.length} without a license file).`);
