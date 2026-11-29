// SPDX-License-Identifier: GPL-3.0-or-later
// The three per-floor layouts (ADR-122 Amendment 1, A2), as properties over
// seeded synthetic models of every floor size, plus the shipped example.
import { describe, expect, it } from "vitest";
import { parseModel, type FloorModel } from "../src/model";
import { NODE_SPACING, SLAB_RADIUS, type FloorPlan, type LayoutName } from "../src/stack/contract";
import { groupsOf, layoutFor, nodeScaleFor } from "../src/stack/layouts";
import { example } from "./fixture";

const NAMES: LayoutName[] = ["chords", "rings", "bubbles"];

function rng(seed: number) {
  let s = seed >>> 0 || 1;
  return () => (s = (s * 1664525 + 1013904223) >>> 0) / 2 ** 32;
}

/** A model of `floors` floors with the given sizes, random kinds, labels and anchors one floor down. */
function synthetic(seed: number, sizes: number[]): FloorModel {
  const r = rng(seed);
  const kinds = ["service", "component", "machine", "role", "rack", "site", "weird-kind"];
  const floors = sizes.map((_, i) => ({ id: `f${i}`, label: `F${i}`, order: i }));
  const nodes: { id: string; kind: string; label: string; floor: string }[] = [];
  const byFloor: string[][] = sizes.map(() => []);
  sizes.forEach((n, f) => {
    for (let i = 0; i < n; i++) {
      const id = `n${f}-${i}-${Math.floor(r() * 1e6)}`;
      // labels collide on purpose: ordering must fall back to the id
      nodes.push({
        id,
        kind: kinds[Math.floor(r() * kinds.length)]!,
        label: `L${Math.floor(r() * 7)}`,
        floor: `f${f}`,
      });
      byFloor[f]!.push(id);
    }
  });
  const anchors: Record<string, string[]> = {};
  sizes.forEach((_, f) => {
    if (f === 0) return;
    for (const id of byFloor[f]!) {
      const below = byFloor[f - 1]!;
      if (below.length && r() < 0.6) anchors[id] = [below[Math.floor(r() * below.length)]!];
    }
  });
  return parseModel({
    schema: "floor_model/1",
    kb: "t",
    floors,
    nodes,
    links: [],
    anchors,
    regions: [],
    columns: [],
    aspects: [],
    tied: [],
    tie_links: [],
    unanchored: [],
  });
}

function models(): FloorModel[] {
  const out = [example()];
  const r = rng(99);
  for (let s = 1; s <= 24; s++) {
    const floors = 1 + Math.floor(r() * 7);
    out.push(
      synthetic(
        s,
        Array.from({ length: floors }, () => Math.floor(r() * 121)),
      ),
    );
  }
  out.push(synthetic(500, [0, 1, 2, 0, 120]));
  return out;
}

const plain = (plans: Map<string, FloorPlan>) =>
  JSON.stringify([...plans].map(([k, p]) => [k, [...p.positions], p.decos, p.bend, p.nodeScale]));

describe.each(NAMES)("layout %s", (name) => {
  const layout = layoutFor(name);

  it("is deterministic", () => {
    for (const m of models()) expect(plain(layout(m))).toBe(plain(layout(m)));
  });

  it("places every node of each floor exactly once, inside the slab, with no NaN", () => {
    for (const m of models()) {
      const plans = layout(m);
      expect([...plans.keys()]).toEqual(m.floors.map((f) => f.id));
      for (const f of m.floors) {
        const plan = plans.get(f.id)!;
        const want = m.nodes
          .filter((n) => n.floor === f.id)
          .map((n) => n.id)
          .sort();
        expect([...plan.positions.keys()].sort()).toEqual(want);
        for (const p of plan.positions.values()) {
          expect(Number.isFinite(p.x) && Number.isFinite(p.z)).toBe(true);
          expect(Math.hypot(p.x, p.z)).toBeLessThanOrEqual(0.95 * SLAB_RADIUS + 1e-9);
        }
        expect(plan.nodeScale).toBeGreaterThan(0);
        expect(plan.nodeScale).toBeLessThanOrEqual(1);
        // The groups account for every node once: Globos' circles, Cuerdas'
        // arcs, Anillos' inner ring (its middle ring nests inside it).
        const groups = plan.decos.filter((d) =>
          name === "bubbles"
            ? d.type === "circle"
            : d.type === "arc" && (name === "chords" || !d.key.includes("/")),
        );
        expect(groups.reduce((s, d) => s + d.size, 0)).toBe(want.length);
      }
    }
  });

  it("scales its solids so no two overlap", () => {
    for (const m of models()) {
      for (const plan of layout(m).values()) {
        const pts = [...plan.positions.values()];
        for (let i = 0; i < pts.length; i++)
          for (let j = i + 1; j < pts.length; j++) {
            const d = Math.hypot(pts[i]!.x - pts[j]!.x, pts[i]!.z - pts[j]!.z);
            expect(d).toBeGreaterThanOrEqual(NODE_SPACING * plan.nodeScale - 1e-9);
          }
      }
    }
  });

  it("moves nothing on another floor when a node is added", () => {
    for (let s = 1; s <= 12; s++) {
      const sizes = [5 + s, 20, 3 * s, 0, 7];
      const before = synthetic(s, sizes);
      const target = s % sizes.length;
      const added = parseModel({
        ...JSON.parse(JSON.stringify(before)),
        nodes: [
          ...before.nodes,
          { id: "zz-new", kind: "service", label: "New", floor: `f${target}` },
        ],
      });
      const a = layout(before);
      const b = layout(added);
      for (const f of before.floors) {
        if (f.id === `f${target}`) continue;
        expect(plain(new Map([[f.id, b.get(f.id)!]]))).toBe(plain(new Map([[f.id, a.get(f.id)!]])));
      }
    }
  });
});

describe("stability on the floor a node joins", () => {
  // A ring has n equal slots; one more node re-divides it into n + 1, so a
  // node moves at most one slot's angle plus the re-division's drift, which
  // together stay under 2π/n: a chord of 2·r·sin(π/n) at the ring's radius.
  const RING_BOUND = (n: number, r: number) => 2 * r * Math.sin(Math.PI / n) + 1e-9;

  it.each([
    ["chords", 0.8 * SLAB_RADIUS],
    ["rings", 0.83 * SLAB_RADIUS],
  ] as const)("%s moves an existing node by at most one slot", (name, radius) => {
    let moved = false;
    for (let s = 1; s <= 30; s++) {
      const n = 3 + s * 2;
      const before = synthetic(s, [n]);
      const added = parseModel({
        ...JSON.parse(JSON.stringify(before)),
        nodes: [
          ...before.nodes,
          { id: `zz-${s}`, kind: "machine", label: `L${s % 7}`, floor: "f0" },
        ],
      });
      const a = layoutFor(name)(before).get("f0")!.positions;
      const b = layoutFor(name)(added).get("f0")!.positions;
      for (const [id, p] of a) {
        const q = b.get(id)!;
        const d = Math.hypot(p.x - q.x, p.z - q.z);
        expect(d).toBeLessThanOrEqual(RING_BOUND(n, radius));
        if (d > 1e-6) moved = true;
      }
    }
    expect(moved).toBe(true); // not vacuous: the ring really re-divides
  });

  // Globos promises no bound on its own floor: a new member grows its group's
  // disc, and the packing and its fill-the-slab scale can move every disc.
  // What it does promise, the other floors standing still, is tested above.
});

describe("groupsOf", () => {
  it("groups by first anchor, else kind; largest first, then key; members by label, then id", () => {
    const m = synthetic(7, [6, 40]);
    const gs = groupsOf(m, "f1");
    for (let i = 1; i < gs.length; i++) {
      const [a, b] = [gs[i - 1]!, gs[i]!];
      expect(
        a.members.length > b.members.length ||
          (a.members.length === b.members.length && a.key < b.key),
      ).toBe(true);
    }
    for (const g of gs) {
      for (const n of g.members) {
        const anchor = m.anchors[n.id]?.[0];
        expect(g.key).toBe(anchor !== undefined ? `a:${anchor}` : `k:${n.kind}`);
      }
      for (let i = 1; i < g.members.length; i++) {
        const [a, b] = [g.members[i - 1]!, g.members[i]!];
        expect(a.label < b.label || (a.label === b.label && a.id < b.id)).toBe(true);
      }
    }
  });
});

describe("nodeScaleFor", () => {
  it("is 1 when the points are far enough apart, and the closest pair's share of NODE_SPACING when not", () => {
    expect(
      nodeScaleFor([
        { x: 0, z: 0 },
        { x: NODE_SPACING * 2, z: 0 },
      ]),
    ).toBe(1);
    expect(
      nodeScaleFor([
        { x: 0, z: 0 },
        { x: NODE_SPACING / 2, z: 0 },
        { x: 9, z: 9 },
      ]),
    ).toBeCloseTo(0.5);
    // the grid must not miss a close pair that straddles a cell boundary
    const c = NODE_SPACING;
    expect(
      nodeScaleFor([
        { x: c - 0.01, z: c - 0.01 },
        { x: c + 0.01, z: c + 0.01 },
      ]),
    ).toBeLessThan(0.1);
  });
});

describe("Cuerdas and Anillos draw different pictures (the owner's finding)", () => {
  /** Two hosts with services, one service on each linked to services on the other. */
  function linked(): FloorModel {
    const nodes = [
      { id: "h1", kind: "machine", label: "Host 1", floor: "f0" },
      { id: "h2", kind: "machine", label: "Host 2", floor: "f0" },
      ...["a", "b", "c"].map((x) => ({
        id: `s1${x}`,
        kind: "service",
        label: `One ${x}`,
        floor: "f1",
      })),
      ...["a", "b"].map((x) => ({ id: `s2${x}`, kind: "service", label: `Two ${x}`, floor: "f1" })),
      { id: "free", kind: "component", label: "Free", floor: "f1" },
    ];
    return parseModel({
      schema: "floor_model/1",
      kb: "t",
      floors: [
        { id: "f0", label: "F0", order: 0 },
        { id: "f1", label: "F1", order: 1 },
      ],
      nodes,
      links: [
        { from: "s1a", to: "s2a", rel: "connects-to" },
        { from: "s1b", to: "s2a", rel: "connects-to" },
        { from: "s1c", to: "s2b", rel: "connects-to" },
        { from: "s1a", to: "s1b", rel: "connects-to" }, // inside one group: no ribbon
        { from: "free", to: "s2b", rel: "connects-to" },
      ],
      anchors: { s1a: ["h1"], s1b: ["h1"], s1c: ["h1"], s2a: ["h2"], s2b: ["h2"] },
      regions: [],
      columns: [],
      aspects: [],
      tied: [],
      tie_links: [],
      unanchored: [],
    });
  }

  it("Cuerdas joins groups by ribbons as wide as their links, none inside a group", () => {
    const plan = layoutFor("chords")(linked()).get("f1")!;
    const ribbons = plan.decos.filter((d) => d.type === "ribbon");
    const byPair = Object.fromEntries(
      ribbons.map((r) => [r.key.split("\u0000").sort().join("+"), r.size]),
    );
    expect(byPair).toEqual({ "a:h1+a:h2": 3, "a:h2+k:component": 1 });
    // each group's arc is shared among its ribbons, never overrun
    for (const d of plan.decos) {
      if (d.type !== "arc") continue;
      for (const r of ribbons) {
        if (r.type !== "ribbon") continue;
        for (const [lo, hi] of [r.a, r.b])
          if (lo >= d.a0 - 1e-9 && lo <= d.a1 + 1e-9) expect(hi).toBeLessThanOrEqual(d.a1 + 1e-9);
      }
    }
  });

  it("Anillos draws the hierarchy as rings: kind inside, what it rests on in the middle", () => {
    const plan = layoutFor("rings")(linked()).get("f1")!;
    const arcs = plan.decos.filter((d) => d.type === "arc");
    const inner = arcs
      .filter((d) => !d.key.includes("/"))
      .map((d) => d.key)
      .sort();
    const middle = arcs
      .filter((d) => d.key.includes("/"))
      .map((d) => d.key)
      .sort();
    expect(inner).toEqual(["k:component", "k:service"]);
    expect(middle).toEqual(["k:service/a:h1", "k:service/a:h2"]); // the free component rests on nothing
    expect(plan.decos.some((d) => d.type === "ribbon")).toBe(false);
    // the middle ring nests inside the inner ring's wedge, at a larger radius
    for (const m of arcs.filter((d) => d.key.includes("/"))) {
      const parent = arcs.find((d) => d.key === m.key.split("/")[0])!;
      if (m.type !== "arc" || parent.type !== "arc") throw new Error("arcs");
      expect(m.a0).toBeGreaterThanOrEqual(parent.a0 - 1e-9);
      expect(m.a1).toBeLessThanOrEqual(parent.a1 + 1e-9);
      expect(m.r0).toBeGreaterThan(parent.r1);
    }
  });

  it("a declared region groups both: Cuerdas' arc and Anillos' inner ring", () => {
    const m = linked();
    m.regions.push({
      id: "web",
      kind: "region",
      label: "Web",
      floor: "f1",
      members: ["s1a", "s2a"],
    });
    const chordKeys = layoutFor("chords")(m)
      .get("f1")!
      .decos.filter((d) => d.type === "arc")
      .map((d) => d.key);
    expect(chordKeys).toContain("r:web");
    const ringKeys = layoutFor("rings")(m)
      .get("f1")!
      .decos.filter((d) => d.type === "arc")
      .map((d) => d.key);
    expect(ringKeys).toContain("r:web");
    expect(ringKeys).toContain("r:web/a:h1");
  });
});
