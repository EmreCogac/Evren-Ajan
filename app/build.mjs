import { cp, mkdir, rm } from "node:fs/promises";
import { build } from "esbuild";

process.chdir(import.meta.dirname);
await rm("dist", { recursive: true, force: true });
await mkdir("dist");
await build({
  entryPoints: ["src/main.ts"],
  outfile: "dist/main.js",
  bundle: true,
  format: "esm",
  target: "es2022",
  minify: true,
  charset: "utf8",
});
await Promise.all(
  ["index.html", "styles.css"].map((file) => cp(`src/${file}`, `dist/${file}`)),
);
