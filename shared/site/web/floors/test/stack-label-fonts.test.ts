// SPDX-License-Identifier: GPL-3.0-or-later
// A label is measured in the font it is drawn in (ADR-122 Amendment 2, B8).
// Region labels were drawn bold and measured regular, so they were cut too
// little and covered a neighbour's hit target. Read from floors3d.css itself.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { LABEL_FONTS } from "../src/stack/mount";

const css = readFileSync(resolve(process.cwd(), "src/stack/floors3d.css"), "utf8");

/** The declarations of the one rule whose selector list is exactly `selector`. */
function rule(selector: string): string {
  const blocks = [...css.matchAll(/(^|\n)([^{}\n][^{}]*?)\s*\{([^}]*)\}/g)].filter(
    // the selector's own line: a comment may stand above it
    (m) => m[2]!.split("\n").pop()!.trim() === selector,
  );
  expect(blocks.length, selector).toBe(1);
  return blocks[0]![3]!;
}

interface Font {
  style: string;
  weight: string;
  size: string;
  family: string;
}

/** A font shorthand's style, weight, size and first family. */
function shorthand(value: string): Font {
  const v = value.replace(/\s+/g, " ").trim();
  const m = /^(?:(italic|normal) )?(?:(\d{3}|bold|normal) )?(\d+px)(?:\/\S+)? ([^,]+)/.exec(v);
  expect(m, v).not.toBeNull();
  return {
    style: m![1] ?? "normal",
    weight: m![2] === "bold" ? "700" : m![2] && m![2] !== "normal" ? m![2] : "400",
    size: m![3]!,
    family: m![4]!.trim(),
  };
}

/** A rule's font, applying its own font-weight and font-style over `base`. */
function drawn(decls: string, base?: Font): Font {
  const font = /(?:^|;|\s)font:\s*([^;]+);/.exec(decls);
  let f = font ? shorthand(font[1]!) : { ...base! };
  const weight = /font-weight:\s*(\d{3});/.exec(decls);
  const style = /font-style:\s*(\w+);/.exec(decls);
  if (weight) f = { ...f, weight: weight[1]! };
  if (style) f = { ...f, style: style[1]! };
  return f;
}

describe("label fonts", () => {
  const region = drawn(rule(".mae-floors3d-region"));
  const cases: [keyof typeof LABEL_FONTS, Font][] = [
    ["node", drawn(rule(".mae-floors3d-label"))],
    ["region", drawn(rule("button.mae-floors3d-region"), region)],
    ["kind", drawn(rule("span.mae-floors3d-region"), region)],
    ["layer", drawn(rule(".mae-floors3d-layer"))],
  ];

  it.each(cases)("measures the %s label in the font the stylesheet draws it in", (key, css) => {
    expect(shorthand(LABEL_FONTS[key])).toEqual(css);
  });

  // A link's count (B10) is measured with the node labels' font.
  it("measures a link's count in the font the stylesheet draws it in", () => {
    expect(shorthand(LABEL_FONTS.node)).toEqual(drawn(rule(".mae-floors3d-count")));
  });

  it("draws region and layer labels bold and node labels regular", () => {
    // the oracle above is only as good as the parse: pin what it read
    expect(cases.map(([k, f]) => `${k} ${f.style} ${f.weight}`)).toEqual([
      "node normal 400",
      "region normal 600",
      "kind italic 400",
      "layer normal 600",
    ]);
  });
});
