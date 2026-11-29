// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { ModelError, parseModel } from "../src/model";
import { example, exampleDoc } from "./fixture";

describe("parseModel", () => {
  it("admits the contract's example with every field", () => {
    const m = example();
    expect(m.floors.length).toBe(6);
    expect(m.nodes.length).toBe(30);
    expect(m.columns[0]?.members.length).toBe(3);
    expect(m.tie_links.map((t) => t.rel).sort()).toEqual([
      "covers",
      "covers",
      "links-to",
      "links-to",
    ]);
    expect(m.some_hidden).toBe(true);
  });

  it("leaves an absent optional field out, never as a key holding undefined", () => {
    const undefinedKeys: string[] = [];
    const walk = (v: unknown, at: string): void => {
      if (Array.isArray(v)) v.forEach((x, i) => walk(x, `${at}[${i}]`));
      else if (typeof v === "object" && v !== null)
        for (const [k, x] of Object.entries(v)) {
          if (x === undefined) undefinedKeys.push(`${at}.${k}`);
          walk(x, `${at}.${k}`);
        }
    };
    const m = example();
    walk(m, "model");
    expect(undefinedKeys).toEqual([]);
    // The example does leave some out, so the walk saw the case it guards.
    expect(m.nodes.some((n) => !("page" in n))).toBe(true);
    expect(m.floors.some((f) => !("page" in f))).toBe(true);
  });

  it("reads a floor's placement, and refuses one it does not know", () => {
    const m = example();
    expect(m.floors.find((f) => f.id === "f:org")?.placement).toBe("none");
    expect(m.floors.find((f) => f.id === "f:site")?.placement).toBeUndefined();
    const doc = exampleDoc();
    (doc.floors as { placement?: string }[])[0]!.placement = "floating";
    expect(() => parseModel(doc)).toThrow(ModelError);
  });

  it("refuses another schema, so an unknown version is never drawn", () => {
    for (const schema of ["floor_model/2", "floor_model/0", undefined]) {
      expect(() => parseModel({ ...exampleDoc(), schema })).toThrow(ModelError);
    }
  });

  it("refuses a reference to an id the model does not hold", () => {
    const cases: [string, (d: Record<string, unknown>) => void][] = [
      ["a node on no floor", (d) => ((d.nodes as { floor: string }[])[0]!.floor = "f:none")],
      [
        "an anchor to nothing",
        (d) => ((d.anchors as Record<string, string[]>)["i:rack-1"] = ["i:none"]),
      ],
      [
        "a link to nothing",
        (d) => (d.links as unknown[]).push({ from: "i:room-a", to: "x", rel: "r" }),
      ],
      [
        "a column through nothing",
        (d) => (d.columns as unknown[]).push({ id: "c:x", label: "x", members: ["i:room-a", "x"] }),
      ],
      [
        "an aspect about nothing",
        (d) =>
          (d.aspects as unknown[]).push({ id: "a:x", kind: "aspect", label: "x", about: ["x"] }),
      ],
      [
        "a tie from no tied node",
        (d) => (d.tie_links as unknown[]).push({ src: "x", dst: "i:room-a", rel: "covers" }),
      ],
      [
        "an id used twice",
        (d) =>
          (d.aspects as unknown[]).push({ id: "i:room-a", kind: "aspect", label: "x", about: [] }),
      ],
    ];
    for (const [name, change] of cases) {
      const d = exampleDoc();
      change(d);
      expect(() => parseModel(d), name).toThrow(ModelError);
    }
  });

  it("refuses a tie that claims more than links-to or covers", () => {
    const d = exampleDoc();
    (d.tie_links as { rel: string }[])[0]!.rel = "documents";
    expect(() => parseModel(d)).toThrow(/covers or links-to/);
  });
});
