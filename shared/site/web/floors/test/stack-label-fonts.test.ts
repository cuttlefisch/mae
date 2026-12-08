// SPDX-License-Identifier: GPL-3.0-or-later
// A label is measured in the font it is drawn in (ADR-122 Amendment 2, B8).
// Region labels were drawn bold and measured regular, so they were cut too
// little and covered a neighbour's hit target. Read from floors3d.css itself.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { LABEL_FONTS, LABEL_HEIGHT, LABEL_WIDTH } from "../src/stack/mount";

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

/** One declaration's value in a rule, or undefined. */
function decl(decls: string, prop: string): string | undefined {
  return new RegExp(`(?:^|;|\\s)${prop}:\\s*([^;]+);`)
    .exec(decls)?.[1]
    ?.replace(/\s+/g, " ")
    .trim();
}

/** The first length of a value in px: `0` and `none` are 0. */
function firstPx(v: string | undefined): number {
  if (v === undefined || v === "0" || v.startsWith("none")) return 0;
  const m = /^(\d+(?:\.\d+)?)px\b/.exec(v);
  expect(m, v).not.toBeNull();
  return Number(m![1]);
}

/** A rule's horizontal padding: `padding: V H` or `padding: A`. */
function padX(decls: string): number {
  const v = decl(decls, "padding") ?? "0";
  const parts = v.split(" ");
  return firstPx(parts[1] ?? parts[0]);
}

/** A rule's line height, from its font shorthand. */
function lineHeight(decls: string): number {
  const m = /\/(\d+)px/.exec(decl(decls, "font") ?? "");
  expect(m, decls).not.toBeNull();
  return Number(m![1]);
}

// A floor's label is drawn with a 1 px border outside its padding, and the
// label pass placed it 2 px narrower than that, so a name placed flush
// against it overlapped it (ADR-122 Amendment 7). Width and height are read
// from the stylesheet: what the pass assumes is what is drawn.
describe("label boxes", () => {
  const cases = [
    ["region", rule(".mae-floors3d-region")],
    ["layer", rule(".mae-floors3d-layer")],
  ] as const;

  it.each(cases)("places the %s label as wide and as tall as it is drawn", (key, css) => {
    const border = firstPx(decl(css, "border"));
    const text = 123.25;
    expect(LABEL_WIDTH[key](text)).toBe(text + 2 * padX(css) + 2 * border);
    expect(LABEL_HEIGHT).toBe(lineHeight(css) + 2 * border);
  });

  it("reads the borders and padding the stylesheet draws", () => {
    // the oracle above is only as good as the parse: pin what it read
    expect(
      cases.map(([k, c]) => `${k} pad ${padX(c)} border ${firstPx(decl(c, "border"))}`),
    ).toEqual(["region pad 8 border 0", "layer pad 8 border 1"]);
  });
});
