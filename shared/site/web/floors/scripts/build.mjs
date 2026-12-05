// SPDX-License-Identifier: GPL-3.0-or-later
// Builds dist/ for hosts that vendor the solid floors view (ADR-122 Amendment 1):
// one ESM file with three.js bundled in (the focused floor's graph is the host's), its
// stylesheet, its declarations and the third-party notices; and B13's harness
// (Amendment 4), b13.js, which a host's session route imports on its own. Deterministic: the
// same sources and lockfile give the same bytes, which CI checks (`--check`).
import { build } from "esbuild";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync, readdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { dirname, join } from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL("..", import.meta.url));
const check = process.argv.includes("--check");
const out = check ? join(here, ".dist-check") : join(here, "dist");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });

await build({
  entryPoints: [join(here, "src/stack/index.ts")],
  bundle: true,
  format: "esm",
  minify: true,
  legalComments: "eof",
  target: "es2022",
  outfile: join(out, "floors.js"),
  logLevel: "warning",
});
// B13's harness (ADR-122 Amendment 4) as its own file, so that a host's
// production bundle, which imports floors.js, never carries it.
await build({
  entryPoints: [join(here, "src/b13/index.ts")],
  bundle: true,
  format: "esm",
  minify: true,
  legalComments: "eof",
  target: "es2022",
  outfile: join(out, "b13.js"),
  logLevel: "warning",
});
const css = readFileSync(join(here, "src/stack/floors3d.css"), "utf8");
writeFileSync(join(out, "floors.css"), css);
execFileSync(
  "npx",
  ["tsc", "-p", join(here, "tsconfig.build.json"), "--outDir", join(out, "types")],
  { stdio: "inherit" },
);
writeFileSync(join(out, "floors.d.ts"), 'export * from "./types/stack/index";\n');
writeFileSync(join(out, "b13.d.ts"), 'export * from "./types/b13/index";\n');
// npm may hoist three to the workspace root: resolve it the way node does.
// three exports no package.json: its main entry is build/three.cjs, two levels below its root.
const threeDir = dirname(dirname(createRequire(join(here, "package.json")).resolve("three")));
const threeVer = JSON.parse(readFileSync(join(threeDir, "package.json"), "utf8")).version;
writeFileSync(
  join(out, "THIRD_PARTY.md"),
  [
    "# Third-party code bundled in floors.js",
    "",
    `## three.js ${threeVer} (MIT)`,
    "",
    readFileSync(join(threeDir, "LICENSE"), "utf8").trim(),
    "",
  ].join("\n"),
);
const sums = ["floors.js", "floors.css", "floors.d.ts", "b13.js", "b13.d.ts", "THIRD_PARTY.md"]
  .map(
    (f) =>
      `${createHash("sha256")
        .update(readFileSync(join(out, f)))
        .digest("hex")}  ${f}`,
  )
  .join("\n");
writeFileSync(join(out, "SHA256SUMS"), sums + "\n");

if (check) {
  // Every file under .dist-check must equal the committed one, and nothing more or less.
  const walk = (d, p = "") =>
    readdirSync(join(d, p), { withFileTypes: true }).flatMap((e) =>
      e.isDirectory() ? walk(d, join(p, e.name)) : [join(p, e.name)],
    );
  const a = walk(out).sort();
  const b = walk(join(here, "dist")).sort();
  const bad = [...new Set([...a, ...b])].filter(
    (f) =>
      !a.includes(f) ||
      !b.includes(f) ||
      !readFileSync(join(out, f)).equals(readFileSync(join(here, "dist", f))),
  );
  rmSync(out, { recursive: true, force: true });
  if (bad.length) {
    console.error(
      "dist/ differs from a rebuild (run npm run build and commit):\n  " + bad.join("\n  "),
    );
    process.exit(1);
  }
  console.log("dist/ equals a rebuild");
} else console.log(sums);
