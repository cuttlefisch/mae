// SPDX-License-Identifier: GPL-3.0-or-later
// Nested-rectangle packing (ADR-122 Amendment 2, B4): its four properties on
// seeded random models, the leaf grid, and the slab extents.
import { describe, expect, it } from "vitest";
import type { FloorModel, MapNode } from "../src/model";
import { groupTree, type FloorTree, type TreeRegion } from "../src/stack/group-tree";
import {
  LEAF_COLUMNS,
  LEAF_PITCH,
  REGIONS_PER_SHELF,
  SLAB_MARGIN,
  packFloor,
  packFloors,
  type FloorPack,
  type Rect,
} from "../src/stack/pack";
import { inventory, randomModel, rng, tiny } from "./inventory";

const SEEDS = Array.from({ length: 150 }, (_, i) => i + 1);
const EPS = 1e-9;

const tops = (t: FloorTree) => [...t.regions, ...t.unplaced];

function inside(a: Rect, outer: Rect): boolean {
  return (
    a.x >= outer.x - EPS &&
    a.z >= outer.z - EPS &&
    a.x + a.w <= outer.x + outer.w + EPS &&
    a.z + a.d <= outer.z + outer.d + EPS
  );
}

function overlap(a: Rect, b: Rect): boolean {
  return (
    a.x < b.x + b.w - EPS && b.x < a.x + a.w - EPS && a.z < b.z + b.d - EPS && b.z < a.z + a.d - EPS
  );
}

/** The rects a region's own children occupy: each child region and each leaf cell. */
function childRects(r: TreeRegion, p: FloorPack): Rect[] {
  return [
    ...r.children.map((c) => p.regions.get(c.key)!),
    ...r.members.map((m) => p.cells.get(m)!),
  ];
}

/** Every rect inside a top-level entry, keyed, so moves can be compared. */
function subtree(r: TreeRegion, p: FloorPack, out = new Map<string, Rect>()): Map<string, Rect> {
  out.set(r.key, p.regions.get(r.key)!);
  r.members.forEach((m) => out.set(`leaf:${m}`, p.cells.get(m)!));
  r.children.forEach((c) => subtree(c, p, out));
  return out;
}

function eachRegion(t: FloorTree, f: (r: TreeRegion) => void): void {
  const walk = (r: TreeRegion) => (f(r), r.children.forEach(walk));
  tops(t).forEach(walk);
}

/** The model with one more node: a leaf of `label` resting on `parent` (or on nothing). */
function plusOne(m: FloorModel, floor: string, kind: string, label: string, parent?: string) {
  const n: MapNode = { id: "zz-new", kind, label, floor };
  const anchors = parent === undefined ? m.anchors : { ...m.anchors, [n.id]: [parent] };
  return { ...m, nodes: [...m.nodes, n], anchors };
}

describe("packFloor: B4's four properties on random models", () => {
  it("puts every child inside its parent, and everything inside the slab's margin", () => {
    for (const seed of SEEDS) {
      for (const t of groupTree(randomModel(seed))) {
        const p = packFloor(t);
        const slab = { x: 0, z: 0, w: p.width, d: p.depth };
        const content = {
          x: SLAB_MARGIN,
          z: SLAB_MARGIN,
          w: p.width - 2 * SLAB_MARGIN,
          d: p.depth - 2 * SLAB_MARGIN,
        };
        tops(t).forEach((r) => expect(inside(p.regions.get(r.key)!, content)).toBe(true));
        eachRegion(t, (r) => {
          const outer = p.regions.get(r.key)!;
          expect(inside(outer, slab), `seed ${seed} ${r.key}`).toBe(true);
          for (const c of childRects(r, p)) expect(inside(c, outer), `seed ${seed}`).toBe(true);
        });
      }
    }
  });

  it("never overlaps two siblings", () => {
    for (const seed of SEEDS) {
      for (const t of groupTree(randomModel(seed))) {
        const p = packFloor(t);
        const groups = [tops(t).map((r) => p.regions.get(r.key)!)];
        eachRegion(t, (r) => groups.push(childRects(r, p)));
        for (const g of groups)
          for (let i = 0; i < g.length; i++)
            for (let j = i + 1; j < g.length; j++)
              expect(overlap(g[i]!, g[j]!), `seed ${seed}`).toBe(false);
      }
    }
  });

  it("is deterministic: the same tree packs to the same numbers", () => {
    for (const seed of SEEDS.slice(0, 40)) {
      const trees = groupTree(randomModel(seed));
      expect(packFloors(trees)).toEqual(packFloors(groupTree(randomModel(seed))));
    }
  });

  it("adding a leaf to a region moves nothing elsewhere, and later entries by at most its growth", () => {
    let checked = 0;
    for (const seed of SEEDS) {
      const m = randomModel(seed);
      const before = groupTree(m);
      const r = rng(seed * 31);
      const t = before[Math.floor(r() * before.length)]!;
      const regs: TreeRegion[] = [];
      eachRegion(t, (x) => x.role !== "unplaced" && regs.push(x));
      if (regs.length === 0) continue;
      const host = regs[Math.floor(r() * regs.length)]!;
      const label = ["A", "Zz", "Ñ", "m"][Math.floor(r() * 4)]!;
      const after = groupTree(plusOne(m, t.floor, "device", label, host.id));
      expectBoundedMove(before, after, t.floor);
      checked++;
    }
    expect(checked).toBeGreaterThan(SEEDS.length / 2);
  });

  it("adding an unplaced leaf of a known kind obeys the same bound", () => {
    for (const seed of SEEDS) {
      const m = randomModel(seed);
      const before = groupTree(m);
      const t = before.find((x) => x.unplaced.length > 0);
      if (!t) continue;
      const kind = t.unplaced[0]!.id;
      expectBoundedMove(before, groupTree(plusOne(m, t.floor, kind, "Q")), t.floor);
    }
  });

  it("a node opening a new top-level group moves nothing before it and nothing on other floors", () => {
    for (const seed of SEEDS) {
      const m = randomModel(seed);
      const before = groupTree(m);
      const t = before[0]!;
      const after = groupTree(plusOne(m, t.floor, "a-kind-of-its-own", "New"));
      otherFloorsUnmoved(before, after, t.floor);
      const pb = packFloor(t);
      const ta = after.find((x) => x.floor === t.floor)!;
      const pa = packFloor(ta);
      const i = tops(ta).findIndex((x) => x.key === "u:a-kind-of-its-own");
      for (const r of tops(t).slice(0, i)) expect(subtree(r, pa)).toEqual(subtree(r, pb));
    }
  });
});

function otherFloorsUnmoved(before: FloorTree[], after: FloorTree[], floor: string): void {
  const a = packFloors(after);
  for (const [f, p] of packFloors(before)) if (f !== floor) expect(a.get(f)).toEqual(p);
}

/**
 * B4's stability bound: the top-level entry holding the new node grows by
 * (gw, gd); entries before it do not move; entries after it move rigidly, by
 * at most gw across and gd down, and not down at all in its own shelf.
 */
function expectBoundedMove(before: FloorTree[], after: FloorTree[], floor: string): void {
  otherFloorsUnmoved(before, after, floor);
  const tb = before.find((x) => x.floor === floor)!;
  const ta = after.find((x) => x.floor === floor)!;
  const pb = packFloor(tb);
  const pa = packFloor(ta);
  const own = tops(ta).findIndex((x) => subtree(x, pa).has("leaf:zz-new") || x.id === "zz-new");
  expect(tops(ta).map((x) => x.key)).toEqual(tops(tb).map((x) => x.key));
  const ob = pb.regions.get(tops(tb)[own]!.key)!;
  const oa = pa.regions.get(tops(ta)[own]!.key)!;
  const gw = oa.w - ob.w;
  const gd = oa.d - ob.d;
  expect(gw).toBeGreaterThanOrEqual(-EPS);
  expect(gd).toBeGreaterThanOrEqual(-EPS);
  tops(tb).forEach((r, i) => {
    if (i === own) return;
    const sb = subtree(r, pb);
    const sa = subtree(r, pa);
    const dx = sa.get(r.key)!.x - sb.get(r.key)!.x;
    const dz = sa.get(r.key)!.z - sb.get(r.key)!.z;
    if (i < own) expect([dx, dz]).toEqual([0, 0]);
    expect(dx).toBeLessThanOrEqual(gw + EPS);
    expect(dz).toBeLessThanOrEqual(gd + EPS);
    expect(dx).toBeGreaterThanOrEqual(-EPS);
    expect(dz).toBeGreaterThanOrEqual(-EPS);
    const sameShelf = Math.floor(i / REGIONS_PER_SHELF) === Math.floor(own / REGIONS_PER_SHELF);
    if (sameShelf) expect(Math.abs(dz)).toBeLessThan(EPS);
    for (const [k, rb] of sb) {
      const ra = sa.get(k)!;
      expect(ra.x - rb.x).toBeCloseTo(dx, 9);
      expect(ra.z - rb.z).toBeCloseTo(dz, 9);
      expect([ra.w, ra.d]).toEqual([rb.w, rb.d]);
    }
  });
}

describe("packFloor: the leaf grid (the owner's addition)", () => {
  const m = inventory();
  const trees = groupTree(m);
  const phys = trees.find((t) => t.floor === "layer:physical")!;
  const p = packFloor(phys);
  let office: TreeRegion | undefined;
  const find = (r: TreeRegion): void => {
    if (r.id === "room:open-plan") office = r;
    r.children.forEach(find);
  };
  tops(phys).forEach(find);

  it("lays a region's leaves in rows and columns at one pitch, in the tree's order", () => {
    const ids = office!.members;
    expect(ids).toEqual(["desk:1", "desk:2", "desk:3", "desk:4"]);
    // ten desks in one room: more than one row
    const desks = Array.from({ length: 10 }, (_, i) => `d${i}`);
    const roomy = tiny(
      [["room", "p", "room"], ...desks.map((d): [string, string] => [d, "p"])],
      Object.fromEntries(desks.map((d) => [d, ["room"]])),
    );
    const bt = groupTree(roomy)[0]!;
    const br = bt.regions[0]!;
    expect(br.members).toEqual(["d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "d8", "d9"]);
    const bp = packFloor(bt);
    const pts = br.members.map((id) => bp.leaves.get(id)!);
    const x0 = pts[0]!.x;
    const z0 = pts[0]!.z;
    pts.forEach((pt, i) => {
      expect(pt.x).toBeCloseTo(x0 + (i % LEAF_COLUMNS) * LEAF_PITCH, 9);
      expect(pt.z).toBeCloseTo(z0 + Math.floor(i / LEAF_COLUMNS) * LEAF_PITCH, 9);
    });
    const rows = new Set(pts.map((pt) => pt.z.toFixed(9)));
    const cols = new Set(pts.map((pt) => pt.x.toFixed(9)));
    expect(rows.size).toBe(Math.ceil(pts.length / LEAF_COLUMNS));
    expect(cols.size).toBe(LEAF_COLUMNS);
  });

  it("appends a leaf that sorts last without moving the others in its region", () => {
    const desk = { id: "desk:5", kind: "desk", label: "Desk 5", floor: "layer:physical" };
    const grown: FloorModel = {
      ...m,
      nodes: [...m.nodes, desk],
      anchors: { ...m.anchors, "desk:5": ["room:open-plan"] },
    };
    const pg = packFloor(groupTree(grown).find((t) => t.floor === "layer:physical")!);
    const shift = (id: string) => {
      const a = pg.leaves.get(id)!;
      const b = p.leaves.get(id)!;
      return [a.x - b.x, a.z - b.z];
    };
    const ref = shift("desk:1");
    for (const id of ["desk:2", "desk:3", "desk:4"]) expect(shift(id)).toEqual(ref);
    // and the new desk is the next cell: the next row's first column
    const d1 = pg.leaves.get("desk:1")!;
    expect(pg.leaves.get("desk:5")).toEqual({ x: d1.x, z: d1.z + LEAF_PITCH });
  });

  it("keeps the order stable when the input order changes", () => {
    const reversed = { ...m, nodes: [...m.nodes].reverse() };
    const pr = packFloor(groupTree(reversed).find((t) => t.floor === "layer:physical")!);
    expect(pr).toEqual(p);
  });
});

describe("packFloor: slab extents", () => {
  it("is the packed extent plus the margin, width and depth apart, so slabs differ", () => {
    const packs = [...packFloors(groupTree(inventory())).values()];
    for (const p of packs) {
      const rs = [...p.regions.values()];
      const maxX = Math.max(...rs.map((r) => r.x + r.w));
      const maxZ = Math.max(...rs.map((r) => r.z + r.d));
      const minX = Math.min(...rs.map((r) => r.x));
      const minZ = Math.min(...rs.map((r) => r.z));
      expect(minX).toBeCloseTo(SLAB_MARGIN, 9);
      expect(minZ).toBeCloseTo(SLAB_MARGIN, 9);
      expect(p.width).toBeCloseTo(maxX + SLAB_MARGIN, 9);
      expect(p.depth).toBeCloseTo(maxZ + SLAB_MARGIN, 9);
    }
    const sizes = new Set(packs.map((p) => `${p.width.toFixed(3)}x${p.depth.toFixed(3)}`));
    expect(sizes.size).toBeGreaterThan(1);
    expect(packs.some((p) => Math.abs(p.width - p.depth) > 1)).toBe(true);
  });

  it("gives an empty floor a margin-only slab", () => {
    const p = packFloor({ floor: "f", regions: [], unplaced: [], ambiguous: [] });
    expect([p.width, p.depth]).toEqual([2 * SLAB_MARGIN, 2 * SLAB_MARGIN]);
  });
});
