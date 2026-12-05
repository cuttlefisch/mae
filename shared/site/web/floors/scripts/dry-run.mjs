// SPDX-License-Identifier: GPL-3.0-or-later
// Builds B13's dry-run page (ADR-122 Amendment 4) into one self-contained
// HTML file that opens from file://: the view, the harness and the
// stylesheet inlined, nothing fetched. Built on demand, not committed:
// `npm run dry-run [out.html]` (default harness/out/b13-dry-run.html).
import { build } from "esbuild";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = fileURLToPath(new URL("..", import.meta.url));

/** The page's HTML, as a string. */
export async function dryRunPage() {
  const bundle = await build({
    entryPoints: [join(here, "harness/dry-run.ts")],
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
  const page = readFileSync(join(here, "harness/dry-run.html"), "utf8");
  for (const mark of ["/*@floors-css@*/", "/*@dry-run-js@*/"])
    if (page.split(mark).length !== 2) throw new Error(`dry-run.html: ${mark} must occur once`);
  return page.replace("/*@floors-css@*/", () => css).replace("/*@dry-run-js@*/", () => js);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const out = resolve(process.argv[2] ?? join(here, "harness/out/b13-dry-run.html"));
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, await dryRunPage());
  console.log(pathToFileURL(out).href);
}
