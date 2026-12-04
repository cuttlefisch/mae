// SPDX-License-Identifier: GPL-3.0-or-later
// Cutting a label by its measured width (ADR-122 Amendment 2, B8).
import { describe, expect, it } from "vitest";
import { ELLIPSIS, cutLabel } from "../src/stack/label-cut";
import { rng } from "./inventory";

/** A proportional metric: narrow and wide letters differ, as in a real font. */
const WIDTHS: Record<string, number> = { i: 3, l: 3, " ": 3, ".": 3, W: 11, M: 11, m: 10 };
const graphemes = (s: string) => [
  ...new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(s),
];
/** Width per grapheme, so a flag or an accented letter is one glyph. */
const measure = (s: string) => graphemes(s).reduce((w, g) => w + (WIDTHS[g.segment] ?? 7), 0);

const NAMES = [
  "Hypervisor S1-1 in the north campus server room, rack S1, unit 12",
  "Sala de reuniones Órion — planta 2",
  "Équipement réseau: commutateur d'accès, baie L1",
  "数据中心机房一号机柜交换机",
  "Rack 🇪🇸 Madrid ✈️ terminal 4",
  "Café e\u0301tage cinq, bureau numéro onze",
  "WWWWWWWWWWWWWWWWWWWWWWWW",
  "iiiiiiiiiiiiiiiiiiiiiiii",
];

const loneSurrogate = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/;

describe("cutLabel", () => {
  it("leaves a label that fits untouched", () => {
    expect(cutLabel("Rack S1", 200, measure)).toEqual({
      shown: "Rack S1",
      full: "Rack S1",
      cut: false,
    });
  });

  it("cuts to the longest prefix that fits with the ellipsis, keeping the full name", () => {
    const r = rng(3);
    for (const name of NAMES) {
      for (let k = 0; k < 40; k++) {
        const max = 10 + r() * measure(name);
        const c = cutLabel(name, max, measure);
        expect(c.full).toBe(name);
        expect(measure(c.shown)).toBeLessThanOrEqual(max);
        expect(c.shown).not.toMatch(loneSurrogate);
        if (!c.cut) {
          expect(c.shown).toBe(name);
          continue;
        }
        expect(c.shown.endsWith(ELLIPSIS)).toBe(true);
        const kept = c.shown.slice(0, -ELLIPSIS.length);
        expect(name.startsWith(kept)).toBe(true);
        // maximal: one more grapheme of the name would not fit
        const g = graphemes(name).map((x) => x.segment);
        const n = graphemes(kept).length;
        const longer =
          g
            .slice(0, n + 1)
            .join("")
            .trimEnd() + ELLIPSIS;
        if (n < g.length && longer !== c.shown) expect(measure(longer)).toBeGreaterThan(max);
      }
    }
  });

  it("cuts by width, never by a character count: wide letters keep fewer", () => {
    const wide = cutLabel("WWWWWWWWWWWWWWWWWWWWWWWW", 60, measure).shown;
    const narrow = cutLabel("iiiiiiiiiiiiiiiiiiiiiiii", 60, measure).shown;
    expect(wide.length).toBeLessThan(narrow.length);
  });

  it("never splits a flag, an emoji or a combining accent", () => {
    // a metric by UTF-16 unit, so half a flag or a bare "e" is narrower than the
    // whole glyph: a cut by code points or units would then take the half
    const byUnit = (t: string) => t.length * 5;
    for (let max = 0; max < 200; max++) {
      for (const name of ["Rack 🇪🇸 Madrid", "Café e\u0301tage", "Up ✈️ 4"]) {
        const shown = cutLabel(name, max, byUnit).shown.replace(ELLIPSIS, "");
        expect(name.startsWith(shown)).toBe(true);
        expect(shown.endsWith("\uD83C")).toBe(false);
        expect(shown.endsWith("e") && name[shown.length] === "\u0301").toBe(false);
        // the cut lands on a grapheme boundary of the name
        const bounds = new Set([0, ...graphemes(name).map((g) => g.index + g.segment.length)]);
        const keptEnd = shown.length;
        expect(
          bounds.has(keptEnd) || bounds.has(shown.trimEnd().length) || keptEnd === name.length,
        ).toBe(true);
      }
    }
  });

  it("shows nothing when not even the ellipsis fits, and still keeps the name", () => {
    expect(cutLabel("Rack S1", 2, measure)).toEqual({ shown: "", full: "Rack S1", cut: true });
  });

  it("drops a space before the ellipsis", () => {
    const c = cutLabel("Rack S1 north", measure("Rack ") + measure(ELLIPSIS), measure);
    expect(c.shown).toBe(`Rack${ELLIPSIS}`);
  });
});
