// SPDX-License-Identifier: GPL-3.0-or-later
// A region too small on screen collapses to a count (ADR-122 Amendment 4, B11).
import { describe, expect, it } from "vitest";
import { cameraPose, stackBounds } from "../src/stack/batches";
import { homeCamera, pixelsPerUnit } from "../src/stack/camera-step";
import {
  NOTHING_COLLAPSED,
  collapseFloors,
  collapsedEnd,
  collapsedLinks,
  collapsedScene,
  hiddenRegion,
  leavesClickable,
  litCollapsed,
  type Collapse,
} from "../src/stack/collapse";
import type { P3, Role } from "../src/stack/contract";
import { paintFor } from "../src/stack/lit";
import { groupTree, type FloorTree, type TreeRegion } from "../src/stack/group-tree";
import { sceneFor } from "../src/stack/mount";
import { LEAF_COLUMNS, LEAF_PITCH } from "../src/stack/pack";
import type { FloorModel } from "../src/model";
import { inventory, randomModel } from "./inventory";

const HIT = 22;

/** A top-down screen map at `k` px per world unit. */
const flat =
  (k: number) =>
  (v: P3): { x: number; y: number } => ({ x: k * v[0], y: k * v[2] });

function collapseAt(m: FloorModel, screen: (v: P3) => { x: number; y: number }): Collapse {
  const trees = groupTree(m);
  const scene = sceneFor(m, trees);
  const sizes = new Map(scene.regions.map((r) => [`${r.floor}\u0000${r.key}`, r]));
  return collapseFloors(trees, (f, k) => sizes.get(`${f}\u0000${k}`), screen, HIT);
}

function walk(
  r: TreeRegion,
  f: (r: TreeRegion, path: TreeRegion[]) => void,
  path: TreeRegion[] = [],
) {
  f(r, path);
  r.children.forEach((c) => walk(c, f, [...path, r]));
}

function everyRegion(
  trees: FloorTree[],
  f: (t: FloorTree, r: TreeRegion, path: TreeRegion[]) => void,
) {
  for (const t of trees)
    [...t.regions, ...t.unplaced].forEach((r) => walk(r, (x, p) => f(t, x, p)));
}

describe("leavesClickable: the provisional threshold", () => {
  it("holds at half a target between neighbours, and not below", () => {
    // top-down, a leaf's neighbours sit exactly one pitch off along x and z
    const k = HIT / 2 / LEAF_PITCH;
    expect(leavesClickable(flat(k), HIT, 8)).toBe(true);
    expect(leavesClickable(flat(k * 0.999), HIT, 8)).toBe(false);
    // tilted, the rows close up first: depth foreshortened to a third
    const tilted = (s: number) => (v: P3) => ({ x: s * v[0], y: (s * v[2]) / 3 });
    expect(leavesClickable(tilted(k), HIT, 8)).toBe(false);
    expect(leavesClickable(tilted(k * 3), HIT, 8)).toBe(true);
  });

  it("counts only the neighbours a grid has", () => {
    const tilted = (v: P3) => ({ x: v[0], y: v[2] / 1000 });
    const across = HIT / 2 / LEAF_PITCH;
    const squeezed = (v: P3) => ({ x: across * v[0], y: (across * v[2]) / 1000 });
    // one leaf has no neighbour, at any scale
    expect(leavesClickable(tilted, HIT, 1)).toBe(true);
    expect(leavesClickable(tilted, HIT, 0)).toBe(true);
    // one row: only the leaves across count, so rows closing up does not matter
    expect(leavesClickable(squeezed, HIT, LEAF_COLUMNS)).toBe(true);
    // a second row: the rows' spacing counts too
    expect(leavesClickable(squeezed, HIT, LEAF_COLUMNS + 1)).toBe(false);
  });
});

describe("collapseFloors", () => {
  it("collapses nothing when the leaves are clickable", () => {
    const c = collapseAt(inventory(), flat((HIT / LEAF_PITCH) * 2));
    expect(c.regions.size).toBe(0);
    expect(c.hidden.size).toBe(0);
  });

  it("collapses whole outermost regions, each hiding what it holds and counting it", () => {
    for (const seed of Array.from({ length: 120 }, (_, i) => i + 1)) {
      const m = randomModel(seed);
      const trees = groupTree(m);
      for (const k of [0.5, 2, 5, 9, 14]) {
        const c = collapseAt(m, flat(k));
        const ends = new Set(c.regions.keys());
        everyRegion(trees, (t, r, path) => {
          const end = collapsedEnd(t.floor, r.key);
          const outer = path.find((p) => c.regions.has(collapsedEnd(t.floor, p.key)));
          if (c.regions.has(end)) {
            // never inside another collapsed region, never a kind, never a rack
            expect(outer, `${seed}/${k}: nested ${r.key}`).toBeUndefined();
            expect(r.role).not.toBe("unplaced");
            expect(r.elevation).toBeUndefined();
          }
          const by = outer ? collapsedEnd(t.floor, outer.key) : undefined;
          // everything under a collapsed region stands for it, and nothing else is hidden
          expect(c.hidden.get(hiddenRegion(t.floor, r.key))).toBe(by);
          for (const leaf of r.members) expect(c.hidden.get(leaf)).toBe(ends.has(end) ? end : by);
        });
        // a region's count is the map nodes it hides on its floor
        for (const [end, x] of c.regions) {
          const ids = [...c.hidden]
            .filter(([k2, v]) => v === end && !k2.includes("\u0000"))
            .map(([k2]) => k2);
          expect(x.count, end).toBe(ids.length);
        }
      }
    }
  });

  it("only hides more as the view zooms out, never less", () => {
    for (const seed of Array.from({ length: 80 }, (_, i) => i + 1)) {
      const m = randomModel(seed);
      let wider = new Set<string>();
      for (const k of [20, 12, 8, 5, 3, 1.5, 0.7, 0.3]) {
        const hidden = new Set(collapseAt(m, flat(k)).hidden.keys());
        for (const id of wider) expect(hidden.has(id), `${seed}@${k}: ${id} reappeared`).toBe(true);
        wider = hidden;
      }
    }
  });

  it("keeps a region open while a collapsed region inside it can hold a target", () => {
    // the leaves are too close, so every region holding them collapses; their
    // parents stay open while each collapsed child is a target's size on screen
    const m = inventory();
    const k = (HIT / 2 / LEAF_PITCH) * 0.9;
    const c = collapseAt(m, flat(k));
    const keys = [...c.regions.values()].map((x) => x.key);
    // a host's hypervisor and its VMs collapse into the host's group on the
    // hosts floor; the physical site itself stays open
    expect(keys).toContain("g:dev:s1-1");
    const hv = c.hidden.get("hv:s1-1");
    expect(hv && c.regions.get(hv)?.key).toBe("g:dev:s1-1");
    expect(keys).not.toContain("r:site:north");
    // a region of one leaf has no neighbour to mistake it for: never a count of one
    for (const x of c.regions.values()) expect(x.count, x.key).toBeGreaterThan(1);
    // rack elevations keep their own rule and never collapse
    const racks = groupTree(m).flatMap((t) => [...t.regions, ...t.unplaced]);
    const elevated: string[] = [];
    racks.forEach((r) => walk(r, (x) => x.elevation && elevated.push(x.key)));
    expect(elevated.length).toBeGreaterThan(0);
    for (const key of elevated) expect(keys).not.toContain(key);
  });

  it("collapses the estate's leaf regions at a 1200 px Home only below the threshold", () => {
    // what the camera measures: at Home in a 1200 by 800 canvas the rows of
    // a grid stand 17.5 px apart, over half a target: nothing collapses
    const m = inventory();
    const scene = sceneFor(m, groupTree(m));
    const bounds = stackBounds(scene);
    const view = {
      width: 1200,
      height: 800,
      bounds,
      inset: { left: 120, right: 0, top: 0, bottom: 0 },
    };
    const screenAt = (zoom: number) => {
      const cam = { ...homeCamera(bounds, view), zoom };
      const s = pixelsPerUnit(zoom, view);
      const pose = cameraPose(cam, bounds);
      const dot = (a: P3, b: P3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
      return (v: P3) => ({ x: s * dot(v, pose.right), y: -s * dot(v, pose.up) });
    };
    const home = homeCamera(bounds, view).zoom;
    expect(collapseAt(m, screenAt(home)).regions.size).toBe(0);
    // zoomed out to a third, the rows close up past half a target
    expect(collapseAt(m, screenAt(home / 3)).regions.size).toBeGreaterThan(0);
  });

  it("never collapses a rack given a height, even one holding a region that collapses", () => {
    const region = (key: string, members: string[], children: TreeRegion[] = []): TreeRegion => ({
      key: `r:${key}`,
      role: "region",
      id: key,
      label: key,
      path: [{ id: key, label: key }],
      members,
      children,
    });
    // a chassis of six blades, in a rack the model gives a height
    const chassis = region("chassis", ["b1", "b2", "b3", "b4", "b5", "b6"]);
    const rack: TreeRegion = {
      ...region("rack", [], [chassis]),
      elevation: {} as NonNullable<TreeRegion["elevation"]>,
    };
    const trees: FloorTree[] = [
      { floor: "f", regions: [region("room", [], [rack])], unplaced: [], ambiguous: [] },
    ];
    const tiny = { w: 0.01, d: 0.01 };
    const c = collapseFloors(trees, () => tiny, flat(0.1), HIT);
    // the room collapses round the rack (too small to hold a target), never the rack itself
    expect([...c.regions.values()].map((x) => x.key)).toEqual(["r:room"]);
    // inside a room big enough, the rack stays and only the chassis collapses
    const big = (_f: string, k: string) => (k === "r:chassis" ? tiny : { w: 1000, d: 1000 });
    const d = collapseFloors(trees, big, flat(0.1), HIT);
    expect([...d.regions.values()].map((x) => [x.key, x.count])).toEqual([["r:chassis", 6]]);
  });
});

describe("what a collapse draws", () => {
  const m = inventory();
  const trees = groupTree(m);
  const scene = sceneFor(m, trees);
  const c = collapseAt(m, flat((HIT / 2 / LEAF_PITCH) * 0.9));
  const shown = collapsedScene(scene, c);

  it("drops what it hides and ends each collapsed region at its centre", () => {
    expect(c.regions.size).toBeGreaterThan(0);
    for (const n of shown.nodes) expect(c.hidden.has(n.id), n.id).toBe(false);
    expect(shown.nodes.length).toBe(scene.nodes.filter((n) => !c.hidden.has(n.id)).length);
    for (const r of shown.regions)
      expect(c.hidden.has(hiddenRegion(r.floor, r.key)), r.key).toBe(false);
    for (const [end, x] of c.regions) {
      const r = scene.regions.find((s) => s.floor === x.floor && s.key === x.key)!;
      // the region itself is still drawn, its outline round nothing
      expect(shown.regions).toContain(r);
      const at = shown.regionEnds.get(end)!;
      expect([at.floor, at.base[0], at.base[2]]).toEqual([r.floor, r.x, r.z]);
    }
    // a rack inside a collapsed room loses its column and marks; others keep theirs
    expect(shown.rackColumns.length).toBeLessThan(scene.rackColumns.length);
    expect(collapsedScene(scene, NOTHING_COLLAPSED)).toBe(scene);
  });

  it("ends every link at something drawn, once per pair, and keeps every port but those inside one region", () => {
    const base = paintFor(m, trees, null, null);
    const floorOf = (id: string) =>
      scene.nodes.find((n) => n.id === id)?.floor ?? scene.regionEnds.get(id)?.floor;
    const links = collapsedLinks(base.links, c, floorOf);
    const drawn = new Set([...shown.nodes.map((n) => n.id), ...shown.regionEnds.keys()]);
    const pairs = new Set<string>();
    for (const l of links) {
      expect(drawn.has(l.from) && drawn.has(l.to), `${l.from} ${l.to}`).toBe(true);
      expect(l.from).not.toBe(l.to);
      const k = [l.from, l.to].sort().join(" ");
      expect(pairs.has(k), k).toBe(false);
      pairs.add(k);
    }
    const endOf = (id: string) => c.hidden.get(id) ?? id;
    const within = base.links.filter((l) => endOf(l.from) === endOf(l.to));
    const sum = (ls: readonly { ports?: number }[]) => ls.reduce((s, l) => s + (l.ports ?? 0), 0);
    expect(sum(links)).toBe(sum(base.links) - sum(within));
    // some links really did move to a region's end
    expect(links.some((l) => c.regions.has(l.from) || c.regions.has(l.to))).toBe(true);
  });

  it("lights a collapsed region when what it hides is selected or tied", () => {
    const [end, x] = [...c.regions].find(
      ([e]) => [...c.hidden].filter(([id, h]) => h === e && !id.includes("\u0000")).length > 1,
    )!;
    const member = [...c.hidden].find(([id, e]) => e === end && !id.includes("\u0000"))![0];
    const roles = new Map<string, Role>([[member, "tied"]]);
    expect(litCollapsed(c, roles).get(end)).toBe("tied");
    roles.set(member, "selected");
    expect(litCollapsed(c, roles).get(end)).toBe("selected");
    // the strongest wins, whichever comes first
    const members = [...c.hidden].filter(([id, e]) => e === end && !id.includes("\u0000"));
    expect(members.length).toBeGreaterThan(1);
    const [first, last] = [members[0]![0], members[members.length - 1]![0]];
    const both = new Map<string, Role>([
      [first, "selected"],
      [last, "tied"],
    ]);
    expect(litCollapsed(c, both).get(end)).toBe("selected");
    // the region's own role, or one at rest, lights nothing
    expect(
      litCollapsed(
        c,
        new Map([
          [x.id, "selected"],
          [member, "rest"],
        ]),
      ).has(end),
    ).toBe(false);
  });
});
