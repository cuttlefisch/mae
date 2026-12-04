// SPDX-License-Identifier: GPL-3.0-or-later
// Rack elevations (ADR-122 Amendment 3, B9): the rows and lists as data, on a
// hand-written rack and on the inventory estate; a seeded property over random
// racks; and the packing's column.
import { describe, expect, it } from "vitest";
import { parseModel, type FloorModel, type Position } from "../src/model";
import { belowColumn, type ElevationRow } from "../src/stack/elevation";
import { groupTree, type FloorTree, type TreeRegion } from "../src/stack/group-tree";
import { BLOCK_INSET, U_PITCH, packFloor } from "../src/stack/pack";
import { inventory, rng } from "./inventory";

const PHYS = "f:phys";
const DL = "f:dl";

/** A rack on `PHYS` and its contents; each item `[id, floor, position?]`. */
function rackModel(
  units: number,
  items: [string, string, Position | undefined][],
  extra: Record<string, unknown> = {},
): FloorModel {
  return parseModel({
    schema: "floor_model/1",
    kb: "t",
    floors: [
      { id: PHYS, label: "Physical", order: 1 },
      { id: DL, label: "Data link", order: 2 },
    ],
    nodes: [
      { id: "rack", kind: "rack", label: "Rack", floor: PHYS, elevation: { units } },
      ...items.map(([id, floor, position]) => ({
        id,
        kind: floor === PHYS ? "device" : "switch",
        label: id,
        floor,
        ...(position ? { position } : {}),
      })),
    ],
    anchors: Object.fromEntries(items.map(([id]) => [id, ["rack"]])),
    ...extra,
  });
}

const u = (...spans: [number, number][]): Position => ({ mount: "u", u: spans });

/** The hand-written rack: every kind of row and every list. */
function handRack(): FloorModel {
  return rackModel(
    12,
    [
      ["sw:1", DL, u([12, 12])],
      ["dev:s1", PHYS, { mount: "shelf", u: [[11, 11]] }],
      ["dev:s2", PHYS, { mount: "shelf", u: [[11, 11]] }],
      ["dev:a", PHYS, u([9, 10])],
      ["dev:set", PHYS, u([3, 3], [7, 7])],
      ["dev:b", PHYS, u([4, 5])],
      ["dev:c", PHYS, u([5, 5])],
      ["dev:bare", PHYS, { mount: "shelf" }],
      ["dev:tower", PHYS, { mount: "free-standing" }],
      ["dev:kvm", PHYS, undefined],
      ["dev:err", PHYS, undefined],
    ],
    {
      position_conflicts: [{ in: "rack", u: [5, 5], claims: ["dev:b", "dev:c"] }],
      position_errors: [{ node: "dev:err", reason: "unreadable" }],
    },
  );
}

/** The region or group named after `id` on `floor`, at any depth. */
function regionOf(trees: readonly FloorTree[], floor: string, id: string): TreeRegion {
  const walk = (rs: readonly TreeRegion[]): TreeRegion | undefined => {
    for (const r of rs) {
      if (r.id === id) return r;
      const hit = walk(r.children);
      if (hit) return hit;
    }
    return undefined;
  };
  const t = trees.find((x) => x.floor === floor)!;
  return walk([...t.regions, ...t.unplaced])!;
}

describe("elevationOf on a hand-written rack", () => {
  const m = handRack();
  const trees = groupTree(m);

  it("lists every U top-down: items, a shared shelf, a ghost, conflicts and free runs", () => {
    const e = regionOf(trees, PHYS, "rack").elevation!;
    expect(e.units).toBe(12);
    expect(e.rows).toEqual<ElevationRow[]>([
      { kind: "ghost", u: [12, 12], ids: ["sw:1"], floors: [DL] },
      { kind: "shelf", u: [11, 11], ids: ["dev:s1", "dev:s2"] },
      { kind: "item", u: [9, 10], id: "dev:a" },
      { kind: "free", u: [8, 8] },
      { kind: "item", u: [7, 7], id: "dev:set" },
      { kind: "free", u: [6, 6] },
      // the contested U, and the rest of a conflicted item's Us: drawn at no U
      { kind: "conflict", u: [5, 5], ids: ["dev:b", "dev:c"] },
      { kind: "conflict", u: [4, 4], ids: ["dev:b"] },
      { kind: "item", u: [3, 3], id: "dev:set" },
      { kind: "free", u: [1, 2] },
    ]);
  });

  it("puts the conflicted first under the column, then shelf, free-standing and unstated", () => {
    const e = regionOf(trees, PHYS, "rack").elevation!;
    expect(e.conflicts).toEqual([{ u: [5, 5], claims: ["dev:b", "dev:c"] }]);
    expect(e.conflicted).toEqual(["dev:b", "dev:c"]);
    expect(e.shelf).toEqual(["dev:bare"]);
    expect(e.freeStanding).toEqual(["dev:tower"]);
    expect(e.unstated).toEqual(["dev:err", "dev:kvm"]);
    expect(e.errors).toEqual({ "dev:err": "unreadable" });
    expect(belowColumn(e)).toEqual([
      "dev:b",
      "dev:c",
      "dev:bare",
      "dev:tower",
      "dev:err",
      "dev:kvm",
    ]);
  });

  it("draws the same rack on an upper floor, with this floor's items solid and the rest ghosts", () => {
    const g = regionOf(trees, DL, "rack");
    expect(g.role).toBe("group");
    const e = g.elevation!;
    expect(e.rows.slice(0, 3)).toEqual<ElevationRow[]>([
      { kind: "item", u: [12, 12], id: "sw:1" },
      { kind: "ghost", u: [11, 11], ids: ["dev:s1", "dev:s2"], floors: [PHYS] },
      { kind: "ghost", u: [9, 10], ids: ["dev:a"], floors: [PHYS] },
    ]);
    // a conflict is a conflict on every floor, and its items are listed only where they are
    expect(e.rows.filter((r) => r.kind === "conflict").map((r) => r.u)).toEqual([
      [5, 5],
      [4, 4],
    ]);
    expect(belowColumn(e)).toEqual([]);
  });

  it("draws two holders of one U as a conflict even when the model lists none", () => {
    const m2 = rackModel(6, [
      ["dev:p", PHYS, u([2, 3])],
      ["dev:q", PHYS, u([3, 4])],
      ["dev:r", PHYS, u([6, 6])],
    ]);
    const e = regionOf(groupTree(m2), PHYS, "rack").elevation!;
    expect(e.rows).toEqual<ElevationRow[]>([
      { kind: "item", u: [6, 6], id: "dev:r" },
      { kind: "free", u: [5, 5] },
      { kind: "conflict", u: [4, 4], ids: ["dev:q"] },
      { kind: "conflict", u: [3, 3], ids: ["dev:p", "dev:q"] },
      { kind: "conflict", u: [2, 2], ids: ["dev:p"] },
      { kind: "free", u: [1, 1] },
    ]);
    expect(e.conflicted).toEqual(["dev:p", "dev:q"]);
  });

  it("never loses an item whose span is past the top", () => {
    const m2 = rackModel(4, [["dev:high", PHYS, u([4, 6])]]);
    const e = regionOf(groupTree(m2), PHYS, "rack").elevation!;
    expect(e.unstated).toEqual(["dev:high"]);
    expect(e.rows).toEqual([{ kind: "free", u: [1, 4] }]);
  });

  it("is no elevation for a rack the model gives no height", () => {
    const m2 = parseModel({
      ...JSON.parse(JSON.stringify(handRack())),
      nodes: handRack().nodes.map((n) => (n.id === "rack" ? { ...n, elevation: undefined } : n)),
    });
    expect(regionOf(groupTree(m2), PHYS, "rack").elevation).toBeUndefined();
  });
});

describe("elevations on the inventory estate", () => {
  const m = inventory();
  const trees = groupTree(m);

  it("draws rack L4's overlap as a conflict and its four-U set as four rows", () => {
    const e = regionOf(trees, "layer:physical", "rack:l4").elevation!;
    expect(e.units).toBe(42);
    const rows = e.rows.filter((r) => r.kind !== "free");
    expect(rows).toEqual<ElevationRow[]>([
      { kind: "item", u: [28, 28], id: "dev:panels-l4" },
      { kind: "item", u: [25, 25], id: "dev:panels-l4" },
      { kind: "item", u: [22, 22], id: "dev:panels-l4" },
      { kind: "item", u: [14, 14], id: "dev:panels-l4" },
      { kind: "conflict", u: [4, 5], ids: ["dev:array-l4", "ups:l4"] },
    ]);
    // in the tree's order: by label, "Battery pack L4" before "Disk array L4"
    expect(e.conflicted).toEqual(["ups:l4", "dev:array-l4"]);
    expect(e.freeStanding).toEqual(["dev:tower-l4"]);
    expect(e.unstated).toEqual(["dev:kvm-l4"]);
  });

  it("shows rack S1's switch and firewall as ghosts on the physical floor, and solid on their own", () => {
    const e = regionOf(trees, "layer:physical", "rack:s1").elevation!;
    expect(e.rows.slice(0, 2)).toEqual<ElevationRow[]>([
      { kind: "ghost", u: [42, 42], ids: ["sw:s1"], floors: ["layer:datalink"] },
      { kind: "ghost", u: [41, 41], ids: ["fw:edge"], floors: ["layer:network"] },
    ]);
    const dl = regionOf(trees, "layer:datalink", "rack:s1").elevation!;
    expect(dl.rows[0]).toEqual({ kind: "item", u: [42, 42], id: "sw:s1" });
  });

  it("puts two items on one shelf span in one shelf row, side by side", () => {
    const e = regionOf(trees, "layer:physical", "rack:s2").elevation!;
    expect(e.rows.find((r) => r.kind === "shelf")).toEqual({
      kind: "shelf",
      u: [9, 10],
      ids: ["dev:media-1", "dev:media-2"],
    });
    expect(e.shelf).toEqual(["dev:modem-s2"]);
  });

  it("gives a 24U rack 24 Us", () => {
    const e = regionOf(trees, "layer:physical", "rack:l2").elevation!;
    expect(e.units).toBe(24);
    expect(e.rows[0]!.u[1]).toBe(24);
  });
});

describe("elevationOf: properties over seeded random racks", () => {
  it("holds every U once, top-down, each member once, and a gap only where nothing is", () => {
    for (let seed = 1; seed <= 200; seed++) {
      const r = rng(seed);
      const units = 1 + Math.floor(r() * 48);
      const items: [string, string, Position | undefined][] = [];
      const taken = new Map<number, string[]>();
      for (let i = 0; i < Math.floor(r() * 14); i++) {
        const id = `n:${i}`;
        const floor = r() < 0.7 ? PHYS : DL;
        const pick = r();
        let pos: Position | undefined;
        if (pick < 0.55) {
          const lo = 1 + Math.floor(r() * units);
          const hi = Math.min(units, lo + Math.floor(r() * 3));
          pos = u([lo, hi]);
        } else if (pick < 0.7) pos = { mount: "shelf" };
        else if (pick < 0.8) pos = { mount: "free-standing" };
        items.push([id, floor, pos]);
        if (pos?.mount === "u")
          for (let x = pos.u[0]![0]; x <= pos.u[0]![1]; x++)
            taken.set(x, [...(taken.get(x) ?? []), id]);
      }
      // the model's conflicts, as mae-kb derives them (maximal runs of one claimant set)
      const conflicts: { in: string; u: [number, number]; claims: string[] }[] = [];
      for (let x = 1; x <= units; x++) {
        const who = (taken.get(x) ?? []).sort();
        if (who.length < 2) continue;
        const last = conflicts.at(-1);
        if (last && last.u[1] === x - 1 && last.claims.join() === who.join()) last.u[1] = x;
        else conflicts.push({ in: "rack", u: [x, x], claims: who });
      }
      const m = rackModel(units, items, { position_conflicts: conflicts });
      const trees = groupTree(m);
      for (const floor of [PHYS, DL]) {
        const t = trees.find((x) => x.floor === floor)!;
        // the rack is a region (or a group) only where it holds something;
        // "rack" is also the kind of its unplaced bucket, which is not it
        const hit = t.regions.find((x) => x.id === "rack" && x.role !== "unplaced");
        if (!hit) continue;
        const e = hit.elevation!;
        // every U once, top-down, contiguous
        let next = units;
        for (const row of e.rows) {
          expect(row.u[1], `seed ${seed}`).toBe(next);
          expect(row.u[0]).toBeLessThanOrEqual(row.u[1]);
          next = row.u[0] - 1;
        }
        expect(next, `seed ${seed}`).toBe(0);
        // a free U is held by nothing
        for (const row of e.rows)
          for (let x = row.u[0]; x <= row.u[1]; x++)
            expect(row.kind === "free", `seed ${seed} U${x}`).toBe(!taken.has(x));
        // each member of this floor exactly once: in a row or under the column
        const placed = e.rows.flatMap((row) =>
          row.kind === "item" ? [row.id] : row.kind === "shelf" ? row.ids : [],
        );
        const once = [...new Set(placed), ...belowColumn(e)].sort();
        expect(once, `seed ${seed}`).toEqual([...hit.members].sort());
        expect(new Set(belowColumn(e)).size).toBe(belowColumn(e).length);
        for (const id of new Set(placed)) expect(belowColumn(e)).not.toContain(id);
      }
    }
  });
});

describe("the packed column", () => {
  const m = handRack();
  const pack = packFloor(groupTree(m).find((t) => t.floor === PHYS)!);

  it("is as deep as the rack, each block as deep as its Us, the top U at the back", () => {
    const col = pack.columns.get("r:rack")!;
    expect(col.d).toBeCloseTo(12 * U_PITCH, 9);
    const a = pack.blocks.get("dev:a")!;
    expect(a).toHaveLength(1);
    expect(a[0]!.d + 2 * BLOCK_INSET).toBeCloseTo(2 * U_PITCH, 9);
    // U10's top edge is two Us below the column's back edge (U12, U11 above it)
    expect(a[0]!.z - BLOCK_INSET).toBeCloseTo(col.z + 2 * U_PITCH, 9);
    const set = pack.blocks.get("dev:set")!;
    expect(set).toHaveLength(2);
    expect(set[0]!.z).toBeLessThan(set[1]!.z); // U7 behind U3
    // the shelf's two items share its row, side by side
    const [s1, s2] = [pack.blocks.get("dev:s1")![0]!, pack.blocks.get("dev:s2")![0]!];
    expect(s1.z).toBeCloseTo(s2.z, 9);
    expect(s1.x + s1.w).toBeLessThanOrEqual(s2.x);
    // marks, not solids, for the ghost and the conflicts
    expect(pack.rackRows.map((r) => `${r.kind}:${r.u.join("-")}`)).toEqual([
      "ghost:12-12",
      "conflict:5-5",
      "conflict:4-4",
    ]);
    // the conflicted items stand under the column, not in it
    for (const id of ["dev:b", "dev:c"]) {
      expect(pack.blocks.has(id)).toBe(false);
      expect(pack.leaves.get(id)!.z).toBeGreaterThan(col.z + col.d);
    }
  });

  it("stands a top-U item no nearer its rack's label than a grid's first leaf", () => {
    // on the data link floor: rack L1's switch in the top U, and the access
    // point in its room's grid, each the first thing under its group's label
    const dl = packFloor(groupTree(inventory()).find((t) => t.floor === "layer:datalink")!);
    const below = (leaf: string, key: string) => dl.leaves.get(leaf)!.z - dl.regions.get(key)!.z;
    expect(below("sw:l1", "g:rack:l1")).toBeGreaterThanOrEqual(
      below("ap:orion", "g:room:orion") - 1e-9,
    );
  });

  it("moves nothing when an item fills a free U", () => {
    const before = packFloor(groupTree(handRack()).find((t) => t.floor === PHYS)!);
    const m2 = rackModel(
      12,
      [
        ...handRackItems(),
        ["dev:new", PHYS, u([8, 8])], // U8 was free
      ],
      {
        position_conflicts: [{ in: "rack", u: [5, 5], claims: ["dev:b", "dev:c"] }],
        position_errors: [{ node: "dev:err", reason: "unreadable" }],
      },
    );
    const after = packFloor(groupTree(m2).find((t) => t.floor === PHYS)!);
    for (const [id, p] of before.leaves) expect(after.leaves.get(id), id).toEqual(p);
    for (const [k, r] of before.regions) expect(after.regions.get(k), k).toEqual(r);
    expect(after.width).toBe(before.width);
    expect(after.depth).toBe(before.depth);
  });
});

/** handRack's items, for variations of it. */
function handRackItems(): [string, string, Position | undefined][] {
  return handRack()
    .nodes.filter((n) => n.id !== "rack")
    .map((n) => [n.id, n.floor, n.position]);
}
