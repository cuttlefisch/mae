// SPDX-License-Identifier: GPL-3.0-or-later
// Where a node is and where a Home view opens (ADR-122 Amendment 5).
import { describe, expect, it } from "vitest";
import { parseModel, type FloorModel } from "../src/model";
import { AMBIGUOUS, homeFloor, isAmbiguous, whereIs, type Whereabouts } from "../src/stack";
import { randomModel, tiny } from "./inventory";

const SEEDS = Array.from({ length: 200 }, (_, i) => i + 1);

/**
 * The oracle, written apart from the code, for a model with no stacks: a node
 * with two distinct node targets, or on a placement cycle, is ambiguous; any
 * other node's path climbs single targets, root first, and stops at the first
 * container that is itself ambiguous (what lies above it is not known).
 */
function oracle(m: FloorModel, id: string): string[] | "ambiguous" | undefined {
  const ids = new Set(m.nodes.map((n) => n.id));
  if (!ids.has(id)) return undefined;
  const targets = (x: string) => [...new Set((m.anchors[x] ?? []).filter((t) => ids.has(t)))];
  const onCycle = (x: string) => {
    const seen = new Set<string>();
    for (let cur = x; ;) {
      const t = targets(cur);
      if (t.length !== 1) return false;
      cur = t[0]!;
      if (cur === x) return true;
      if (seen.has(cur)) return false;
      seen.add(cur);
    }
  };
  const ambiguous = (x: string) => targets(x).length > 1 || onCycle(x);
  if (ambiguous(id)) return "ambiguous";
  const up: string[] = [];
  for (let cur = id; targets(cur).length === 1;) {
    cur = targets(cur)[0]!;
    up.push(cur);
    if (ambiguous(cur)) break;
  }
  return up.reverse();
}

const pathIds = (w: Whereabouts | "ambiguous" | undefined) =>
  w === undefined || isAmbiguous(w) ? w : w.path.map((s) => s.id);

/** A model of racks: `[id, floor, units?]` nodes, each with a height when `units` is given. */
function racks(nodes: [string, string, number?][], order: string[] = []): FloorModel {
  const floors = [...new Set([...order, ...nodes.map((n) => n[1])])];
  return parseModel({
    schema: "floor_model/1",
    kb: "test",
    floors: floors.map((id, i) => ({ id, label: id, order: i })),
    nodes: nodes.map(([id, floor, units]) => ({
      id,
      floor,
      kind: units === undefined ? "device" : "rack",
      label: id,
      ...(units === undefined ? {} : { elevation: { units } }),
    })),
    anchors: {},
    links: [],
  });
}

describe("whereIs", () => {
  it("agrees with the oracle on every node of random models", () => {
    let ambiguous = 0;
    let deep = 0;
    for (const seed of SEEDS) {
      const m = randomModel(seed);
      for (const n of m.nodes) {
        const got = whereIs(m, n.id);
        const want = oracle(m, n.id);
        expect(pathIds(got), `seed ${seed}, ${n.id}`).toEqual(want);
        if (want === "ambiguous") ambiguous++;
        else if (want !== undefined && want.length > 1) deep++;
      }
    }
    // the models reach both cases, so the agreement is not vacuous
    expect(ambiguous).toBeGreaterThan(50);
    expect(deep).toBeGreaterThan(50);
  });

  it("is the named constant for two parents and a cycle, never a parent picked", () => {
    const m = tiny(
      [
        ["a", "f"],
        ["b", "f"],
        ["c", "f"],
        ["x", "f"],
        ["y", "f"],
        ["s", "f"],
      ],
      { a: ["b"], b: ["a"], x: ["c", "y"], s: ["s"] },
    );
    for (const id of ["a", "b", "x", "s"]) {
      expect(whereIs(m, id)).toBe(AMBIGUOUS);
      expect(isAmbiguous(whereIs(m, id))).toBe(true);
    }
    // the same target twice is one parent, not two
    const twice = tiny(
      [
        ["a", "f"],
        ["b", "f"],
      ],
      { a: ["b", "b"] },
    );
    expect(pathIds(whereIs(twice, "a"))).toEqual(["b"]);
  });

  it("stops at an ambiguous container and goes no higher", () => {
    const m = tiny(
      [
        ["leaf", "f"],
        ["box", "f"],
        ["p", "f"],
        ["q", "f"],
      ],
      { leaf: ["box"], box: ["p", "q"] },
    );
    expect(pathIds(whereIs(m, "leaf"))).toEqual(["box"]);
  });

  it("crosses floors, root first, and never names the node itself", () => {
    const m = tiny(
      [
        ["vm", "virtual"],
        ["host", "hardware"],
        ["room", "site"],
      ],
      { vm: ["host"], host: ["room"] },
    );
    const got = whereIs(m, "vm");
    expect(isAmbiguous(got) || got === undefined).toBe(false);
    expect((got as Whereabouts).path).toEqual([
      { id: "room", label: "room" },
      { id: "host", label: "host" },
    ]);
    expect(pathIds(whereIs(m, "room"))).toEqual([]);
  });

  it("puts a gathered stack's member inside the stack, and the stack where they were", () => {
    const m = {
      ...tiny(
        [
          ["room", "f", "room"],
          ["s", "f", "stack"],
          ["m1", "f"],
          ["m2", "f"],
        ],
        { m1: ["room"], m2: ["room"] },
      ),
      members: { s: ["m1", "m2"] },
    };
    expect(pathIds(whereIs(m, "m1"))).toEqual(["room", "s"]);
    expect(pathIds(whereIs(m, "s"))).toEqual(["room"]);
  });

  it("carries the rack position the model gives, and none it does not", () => {
    const m = parseModel({
      schema: "floor_model/1",
      kb: "test",
      floors: [{ id: "f", label: "f", order: 0 }],
      nodes: [
        { id: "r", floor: "f", kind: "rack", label: "r", elevation: { units: 12 } },
        { id: "a", floor: "f", kind: "device", label: "a", position: { mount: "u", u: [[3, 4]] } },
        { id: "b", floor: "f", kind: "device", label: "b" },
      ],
      anchors: { a: ["r"], b: ["r"] },
      links: [],
    });
    const a = whereIs(m, "a") as Whereabouts;
    expect(a.position).toEqual({ mount: "u", u: [[3, 4]] });
    expect(a.path.map((s) => s.id)).toEqual(["r"]);
    expect("position" in (whereIs(m, "b") as Whereabouts)).toBe(false);
  });

  it("is undefined for an id that is not a node", () => {
    const m = tiny([["a", "f"]]);
    expect(whereIs(m, "ghost")).toBeUndefined();
    expect(isAmbiguous(undefined)).toBe(false);
    expect(pathIds(whereIs(m, "a"))).toEqual([]);
  });
});

describe("homeFloor", () => {
  it("is the floor with the most racks that have a height", () => {
    const m = racks([
      ["r1", "dc", 42],
      ["r2", "dc", 42],
      ["r3", "office", 12],
      ["d1", "office"],
      ["d2", "office"],
      ["d3", "office"],
    ]);
    expect(homeFloor(m)).toBe("dc");
  });

  it("is none on a tie, and none with no rack anywhere", () => {
    expect(
      homeFloor(
        racks([
          ["r1", "a", 42],
          ["r2", "b", 42],
          ["r3", "c", 1],
          ["r4", "a", 2],
          ["r5", "b", 2],
        ]),
      ),
    ).toBeUndefined();
    expect(
      homeFloor(
        racks([
          ["d1", "a"],
          ["d2", "b"],
        ]),
      ),
    ).toBeUndefined();
  });

  it("depends on neither node order, floor order nor floor ids", () => {
    const base: [string, string, number?][] = [
      ["r1", "x", 4],
      ["r2", "y", 4],
      ["r3", "y", 4],
      ["r4", "z", 4],
    ];
    for (let k = 0; k < base.length; k++) {
      const turned = [...base.slice(k), ...base.slice(0, k)];
      expect(homeFloor(racks(turned))).toBe("y");
      expect(homeFloor(racks(turned, ["z", "y", "x"]))).toBe("y");
    }
    // and a second floor of racks that overtakes it moves Home there
    expect(homeFloor(racks([...base, ["r5", "z", 4], ["r6", "z", 4]]))).toBe("z");
  });
});
