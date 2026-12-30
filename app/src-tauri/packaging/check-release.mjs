// Fails when the manifests disagree on the version, when a release tag does not
// match them, or when a feature named `open-providers` is enabled.
// Usage: node check-release.mjs   (RELEASE_TAG is optional, e.g. v0.1.0)

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const root = new URL("../../../", import.meta.url);
const json = (path) => JSON.parse(readFileSync(new URL(path, root), "utf8"));
const fail = (message) => {
  console.error(message);
  process.exit(1);
};

const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--locked"], {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
  }),
);

// `cargo metadata` joins the features of the whole workspace, and the provider
// crate is a member. So each shipped program is looked at as it is built.
const openParts = (pkg, ...extra) =>
  execFileSync(
    "cargo",
    ["tree", "--locked", "-p", pkg, "-e", "normal,build", "--target", "all", "--prefix", "none", "-f", "{p}|{f}", ...extra],
    { cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
  )
    .split("\n")
    .filter((line) => {
      const [name, features = ""] = line.split("|");
      return name.startsWith("evren-providers ") || features.replace(" (*)", "").split(",").includes("open-providers");
    });
for (const pkg of ["evren-app", "evren-cli"]) {
  const open = openParts(pkg);
  if (open.length > 0) {
    fail(`The public build must not enable "open-providers": ${pkg}: ${[...new Set(open)].join(", ")}`);
  }
  // A check that can no longer see the feature would pass for ever.
  if (openParts(pkg, "--features", "open-providers").length === 0) {
    fail(`The check for "open-providers" does not see it in ${pkg}.`);
  }
}

const lock = json("app/package-lock.json");
const versions = [
  ...metadata.packages
    .filter((pkg) => metadata.workspace_members.includes(pkg.id))
    .map((pkg) => [`Cargo package ${pkg.name}`, pkg.version]),
  ["app/src-tauri/tauri.conf.json", json("app/src-tauri/tauri.conf.json").version],
  ["app/package.json", json("app/package.json").version],
  ["app/package-lock.json", lock.packages[""].version],
];

const version = versions[0][1];
const different = versions.filter(([, other]) => other !== version);
if (different.length > 0) {
  fail(`Versions differ from ${version}:\n${different.map(([name, v]) => `  ${name}: ${v}`).join("\n")}`);
}
// The MSI version format allows numbers only.
if (!/^\d+\.\d+\.\d+$/.test(version)) {
  fail(`Version "${version}" is not of the form 1.2.3.`);
}
const tag = process.env.RELEASE_TAG;
if (tag && tag !== `v${version}`) {
  fail(`The tag does not match the manifests: expected v${version}.`);
}
console.error(`release check passed: version ${version}${tag ? ", tag matches" : ""}, open-providers off.`);
console.log(version);
