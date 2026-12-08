// SPDX-License-Identifier: GPL-3.0-or-later
// What reveal(id) frames (ADR-122 Amendment 6), as data. The handle's use of
// it (focus, select, frame, zoom) is tested in stack-mount.
import { describe, expect, it } from "vitest";
import type { P3, SceneRegion } from "../src/stack/contract";
import { revealRegion } from "../src/stack/reveal";
import { rectCorners } from "../src/stack/batches";
import { sceneFor } from "../src/stack/mount";
import { groupTree } from "../src/stack/group-tree";
import { DEFAULT_MERGE, mergeLayers } from "../src/stack/l2merge";
import { parseModel } from "../src/model";
import { exampleDoc } from "./fixture";
import { inventory } from "./inventory";

const region = (
  id: string,
  x: number,
  z: number,
  w: number,
  d: number,
  more: Partial<SceneRegion> = {},
): SceneRegion => ({
  key: `r:${id}`,
  floor: "f",
  role: "region",
  id,
  label: id,
  x,
  z,
  w,
  d,
  ...more,
});

const at = (x: number, z: number): P3 => [x, 0, z];

describe("revealRegion", () => {
  const building = region("building", 0, 0, 100, 100);
  const room = region("room", 10, 10, 40, 40);
  const rack = region("rack", 20, 20, 5, 5);
  const regions = [building, room, rack];

  it("frames the innermost region around where the element stands", () => {
    expect(revealRegion(regions, "f", "host", at(22, 22))?.id).toBe("rack");
    expect(revealRegion(regions, "f", "host", at(30, 30))?.id).toBe("room");
    expect(revealRegion(regions, "f", "host", at(80, 80))?.id).toBe("building");
  });

  it("frames an element's own region before a smaller one inside it", () => {
    // the room's centre lies inside the rack here: its own region still wins
    expect(revealRegion(regions, "f", "room", at(22, 22))?.id).toBe("room");
  });

  it("is order-independent", () => {
    for (const order of [regions, [...regions].reverse(), [room, rack, building]])
      expect(revealRegion(order, "f", "host", at(22, 22))?.id).toBe("rack");
  });

  it("looks on the element's floor only, and finds nothing outside every region", () => {
    const other = region("other", 0, 0, 1000, 1000, { floor: "g" });
    expect(revealRegion([other], "f", "host", at(5, 5))).toBeUndefined();
    expect(revealRegion([...regions, other], "f", "host", at(500, 500))).toBeUndefined();
    // an own region on another floor is not the element's
    expect(
      revealRegion([region("room", 0, 0, 9, 9, { floor: "g" }), building], "f", "room", at(5, 5))
        ?.id,
    ).toBe("building");
  });

  it("never frames an unplaced bucket as the element's own region", () => {
    const bucket = region("vlan", 60, 60, 10, 10, { role: "unplaced" });
    expect(revealRegion([bucket, building], "f", "vlan", at(1, 1))?.id).toBe("building");
  });

  it("includes the rim: a point on an edge is inside", () => {
    expect(revealRegion([rack], "f", "host", at(25, 20))?.id).toBe("rack");
  });
});

describe("the scenes the view draws", () => {
  const models = [
    ["inventory", inventory()],
    ["inventory merged", mergeLayers(inventory(), DEFAULT_MERGE)],
    ["example", parseModel(exampleDoc())],
    ["example merged", mergeLayers(parseModel(exampleDoc()), DEFAULT_MERGE)],
  ] as const;

  // "the smallest holding it is the innermost" rests on this
  it.each(models)("%s: two regions on one floor are nested or apart, never crossing", (_, m) => {
    const scene = sceneFor(m, groupTree(m));
    const eps = 1e-9;
    const within = (a: SceneRegion, b: SceneRegion) =>
      a.x >= b.x - eps &&
      a.z >= b.z - eps &&
      a.x + a.w <= b.x + b.w + eps &&
      a.z + a.d <= b.z + b.d + eps;
    const apart = (a: SceneRegion, b: SceneRegion) =>
      a.x + a.w <= b.x + eps ||
      b.x + b.w <= a.x + eps ||
      a.z + a.d <= b.z + eps ||
      b.z + b.d <= a.z + eps;
    let pairs = 0;
    for (const a of scene.regions)
      for (const b of scene.regions) {
        if (a === b || a.floor !== b.floor) continue;
        pairs++;
        expect(within(a, b) || within(b, a) || apart(a, b), `${a.key} / ${b.key}`).toBe(true);
      }
    expect(pairs).toBeGreaterThan(0);
  });

  it.each(models)("%s: every drawn node frames a region holding it, on its floor", (_, m) => {
    const scene = sceneFor(m, groupTree(m));
    for (const n of scene.nodes) {
      const r = revealRegion(scene.regions, n.floor, n.id, n.base);
      if (!r) continue; // standing on the open slab: the handle keeps the floor's framing
      expect(r.floor).toBe(n.floor);
      if (r.id !== n.id) {
        expect(n.base[0]).toBeGreaterThanOrEqual(r.x);
        expect(n.base[0]).toBeLessThanOrEqual(r.x + r.w);
      }
    }
  });
});

describe("rectCorners", () => {
  it("spans the rectangle, from under the slab to above it", () => {
    const c = rectCorners(4, { x: 1, z: 2, w: 3, d: 5 });
    expect(c).toHaveLength(8);
    expect(new Set(c.map((p) => p[0]))).toEqual(new Set([1, 4]));
    expect(new Set(c.map((p) => p[2]))).toEqual(new Set([2, 7]));
    const ys = [...new Set(c.map((p) => p[1]))].sort((a, b) => a - b);
    expect(ys).toHaveLength(2);
    expect(ys[0]).toBeLessThan(4);
    expect(ys[1]).toBeGreaterThan(4);
  });
});
