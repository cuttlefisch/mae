// SPDX-License-Identifier: GPL-3.0-or-later
// Builds the floors playground (harness/playground.ts) into one
// self-contained HTML file that opens from file://: the view, the page and
// the stylesheet inlined, nothing fetched. Built on demand, not committed:
// `node scripts/playground.mjs [out.html]` (default harness/out/playground.html).
import { build } from "esbuild";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = fileURLToPath(new URL("..", import.meta.url));

/** The page's HTML, as a string. */
export async function playgroundPage(modelPath) {
  const bundle = await build({
    entryPoints: [join(here, "harness/playground.ts")],
    bundle: true,
    format: "iife",
    minify: true,
    legalComments: "eof",
    target: "es2022",
    write: false,
    logLevel: "warning",
  });
  // a script's text must not close its own element
  const js = bundle.outputFiles[0].text.replace(/<\/script/gi, "<\\/script");
  const css = readFileSync(join(here, "src/stack/floors3d.css"), "utf8");
  const page = readFileSync(join(here, "harness/playground.html"), "utf8");
  for (const mark of ["/*@floors-css@*/", "/*@playground-js@*/"])
    if (page.split(mark).length !== 2) throw new Error(`playground.html: ${mark} must occur once`);
  // a model from a file, for a local look at other data: inlined as JSON, its
  // closing tags escaped like the script's, and only into this build's output
  const model = modelPath
    ? `window.__FLOORS_MODEL__=${JSON.stringify(JSON.parse(readFileSync(modelPath, "utf8"))).replace(/<\//g, "<\\/")};`
    : "";
  return page
    .replace("/*@floors-css@*/", () => css)
    .replace("/*@playground-js@*/", () => model + js);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const out = resolve(process.argv[2] ?? join(here, "harness/out/playground.html"));
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, await playgroundPage(process.env.FLOORS_MODEL));
  console.log(pathToFileURL(out).href);
}
