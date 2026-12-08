// SPDX-License-Identifier: GPL-3.0-or-later
// A region too small on screen collapses to a count (ADR-122 Amendment 4, B11).
import { describe, expect, it } from "vitest";
import { cameraPose, stackBounds } from "../src/stack/batches";
import { homeCamera, pixelsPerUnit } from "../src/stack/camera-step";
import {
  NOTHING_COLLAPSED,
  SNAP_PX,
  clearance,
  collapseFloors,
  collapsedEnd,
  collapsedLinks,
  collapsedScene,
  crowdedRegions,
  FOLD_ALIKE,
  foldSeen,
  hiddenRegion,
  isFolded,
  leavesClickable,
  litCollapsed,
  type Collapse,
  type Collapsed,
} from "../src/stack/collapse";
import type { DrawnLink, P3, Role } from "../src/stack/contract";
import { paintFor } from "../src/stack/lit";
import { groupTree, type FloorTree, type TreeRegion } from "../src/stack/group-tree";
import { sceneFor } from "../src/stack/mount";
import { LEAF_COLUMNS, LEAF_PITCH } from "../src/stack/pack";
import { parseModel, type FloorModel } from "../src/model";
import { scaleEstate } from "../src/b13/estate";
import { inventory, randomModel } from "./inventory";

const HIT = 22;

/** A top-down screen map at `k` px per world unit. */
const flat =
  (k: number) =>
  (v: P3): { x: number; y: number } => ({ x: k * v[0], y: k * v[2] });

function collapseAt(
  m: FloorModel,
  screen: (v: P3) => { x: number; y: number },
  clear = clearance(HIT),
): Collapse {
  const trees = groupTree(m);
  const scene = sceneFor(m, trees);
  const sizes = new Map(scene.regions.map((r) => [`${r.floor}\u0000${r.key}`, r]));
  const bases = new Map(scene.nodes.map((n) => [n.id, n.base]));
  return collapseFloors(
    trees,
    (f, k) => sizes.get(`${f}\u0000${k}`),
    screen,
    HIT,
    (id) => bases.get(id),
    clear,
  );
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
  it("holds at half a target and a snapped pixel between neighbours, and not below", () => {
    // top-down, a leaf's neighbours sit exactly one pitch off along x and z
    const k = clearance(HIT) / LEAF_PITCH;
    expect(leavesClickable(flat(k), HIT, 8)).toBe(true);
    expect(leavesClickable(flat(k * 0.999), HIT, 8)).toBe(false);
    // exactly half a target is not enough: a browser snaps boxes to whole pixels
    expect(clearance(HIT)).toBe(HIT / 2 + SNAP_PX);
    expect(leavesClickable(flat(HIT / 2 / LEAF_PITCH), HIT, 8)).toBe(false);
    // tilted, the rows close up first: depth foreshortened to a third
    const tilted = (s: number) => (v: P3) => ({ x: s * v[0], y: (s * v[2]) / 3 });
    expect(leavesClickable(tilted(k), HIT, 8)).toBe(false);
    expect(leavesClickable(tilted(k * 3), HIT, 8)).toBe(true);
  });

  it("takes the clearance it is given, alone (the collision pass seeing no centres)", () => {
    const m = inventory();
    const trees = groupTree(m);
    const scene = sceneFor(m, trees);
    const sizes = new Map(scene.regions.map((r) => [`${r.floor}\u0000${r.key}`, r]));
    const run = (k: number, clear: number) =>
      collapseFloors(
        trees,
        (f, key) => sizes.get(`${f}\u0000${key}`),
        flat(k),
        HIT,
        () => undefined,
        clear,
      ).regions.size;
    // a scale where today's grids are clickable, and twice the clearance is not
    const k = (clearance(HIT) * 1.5) / LEAF_PITCH;
    expect(run(k, clearance(HIT))).toBe(0);
    expect(run(k, 2 * clearance(HIT))).toBeGreaterThan(0);
    expect(leavesClickable(flat(k), HIT, 8)).toBe(true);
    expect(leavesClickable(flat(k), HIT, 8, 2 * clearance(HIT))).toBe(false);
  });

  it("counts only the neighbours a grid has", () => {
    const tilted = (v: P3) => ({ x: v[0], y: v[2] / 1000 });
    const across = clearance(HIT) / LEAF_PITCH;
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
            // never inside another collapsed region, never a rack; its role is the tree's
            expect(outer, `${seed}/${k}: nested ${r.key}`).toBeUndefined();
            expect(r.elevation).toBeUndefined();
            expect(c.regions.get(end)!.role).toBe(r.role);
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

  it("leaves no two targets drawn on one floor within half a target of each other", () => {
    // the invariant the threshold keeps: a click at any visible target's centre lands on it
    const clashes = (
      m: FloorModel,
      screen: (v: P3) => { x: number; y: number },
      clear = clearance(HIT),
    ) => {
      const trees = groupTree(m);
      const scene = sceneFor(m, trees);
      const c = collapseAt(m, screen, clear);
      const out: string[] = [];
      for (const t of trees) {
        const drawn: { id: string; x: number; y: number }[] = [];
        const visit = (r: TreeRegion) => {
          if (c.regions.has(collapsedEnd(t.floor, r.key))) return;
          if (r.elevation === undefined)
            for (const id of r.members) {
              const n = scene.nodes.find((x) => x.id === id);
              if (n) drawn.push({ id, ...screen(n.base) });
            }
          r.children.forEach(visit);
        };
        [...t.regions, ...t.unplaced].forEach(visit);
        for (let i = 0; i < drawn.length; i++)
          for (let j = i + 1; j < drawn.length; j++) {
            const [a, b] = [drawn[i]!, drawn[j]!];
            if (Math.abs(a.x - b.x) < clear && Math.abs(a.y - b.y) < clear)
              out.push(`${a.id}~${b.id}`);
          }
      }
      return out;
    };
    // at today's clearance, and at the wider ones B13 tries (collapseClearance)
    for (const seed of Array.from({ length: 60 }, (_, i) => i + 1))
      for (const k of [0.5, 2, 5, 9])
        for (const clear of [clearance(HIT), 1 * HIT + SNAP_PX, 2 * HIT + SNAP_PX])
          expect(clashes(randomModel(seed), flat(k), clear), `${seed}@${k}/${clear}`).toEqual([]);
    // and on the estate under the real camera, zoomed out to a third of Home,
    // where one-leaf regions stood a header apart and covered each other
    const m = inventory();
    const scene = sceneFor(m, groupTree(m));
    const bounds = stackBounds(scene);
    const view = {
      width: 1200,
      height: 800,
      bounds,
      inset: { left: 120, right: 0, top: 0, bottom: 0 },
    };
    const cam = homeCamera(bounds, view);
    const pose = cameraPose(cam, bounds);
    const s = pixelsPerUnit(cam.zoom / 3, view);
    const dot = (a: P3, b: P3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    expect(clashes(m, (v) => ({ x: s * dot(v, pose.right), y: -s * dot(v, pose.up) }))).toEqual([]);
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

  it("collapses the innermost region that cannot open, and keeps its parent open while the chips are apart", () => {
    // the leaves are too close, so every region holding them collapses; a
    // parent stays open while its collapsed children, each one chip at its
    // centre, are apart on screen (aggregation, not culling: the owner's
    // "fold only if tiny", 2026-12-07)
    const m = inventory();
    const k = (clearance(HIT) / LEAF_PITCH) * 0.9;
    const c = collapseAt(m, flat(k));
    const keys = [...c.regions.values()].map((x) => x.key);
    // a hypervisor's VMs collapse into the hypervisor's own region; the host's
    // group around it on the hosts floor stays open, and the hypervisor is the
    // chip, not hidden
    expect(keys).toContain("r:hv:s1-1");
    expect(keys).not.toContain("g:dev:s1-1");
    expect(c.hidden.has("hv:s1-1")).toBe(false);
    for (const vm of ["vm:db-1", "vm:web-1"])
      expect(c.regions.get(c.hidden.get(vm) ?? "")?.key, vm).toBe("r:hv:s1-1");
    expect(keys).not.toContain("r:site:north");
    // an unplaced bucket's leaves are packed like any region's, so they close
    // up the same and collapse the same: a kind, counted
    const kinds = [...c.regions.values()].filter((x) => x.role === "unplaced");
    expect(kinds.map((x) => x.key)).toContain("u:vlan");
    for (const x of kinds) expect(x.key.startsWith("u:")).toBe(true);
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
    const c = collapseFloors(
      trees,
      () => tiny,
      flat(0.1),
      HIT,
      () => undefined,
    );
    // the room collapses round the rack (too small to hold a target), never the rack itself
    expect([...c.regions.values()].map((x) => x.key)).toEqual(["r:room"]);
    // inside a room big enough, the rack stays and only the chassis collapses
    const big = (_f: string, k: string) => (k === "r:chassis" ? tiny : { w: 1000, d: 1000 });
    const d = collapseFloors(trees, big, flat(0.1), HIT, () => undefined);
    expect([...d.regions.values()].map((x) => [x.key, x.count])).toEqual([["r:chassis", 6]]);
  });
});

describe("crowded rooms fold at Home", () => {
  const region = (
    key: string,
    members: string[],
    children: TreeRegion[] = [],
    role: TreeRegion["role"] = "region",
  ): TreeRegion => ({
    key,
    role,
    id: key,
    label: key,
    path: role === "unplaced" ? [] : [{ id: key, label: key }],
    members,
    children,
  });
  const n = (kind: string, count: number, tag: string) =>
    Array.from({ length: count }, (_, i) => `${kind}:${tag}${i}`);
  const kindOf = (id: string) => id.slice(0, id.indexOf(":"));
  // a room of desks inside a building; rooms that miss the rule one way each
  const desks = region("r:desks", [...n("desk", FOLD_ALIKE, "a"), ...n("person", 1, "a")]);
  const trees: FloorTree[] = [
    {
      floor: "f",
      regions: [
        region("r:building", n("desk", 2, "b"), [desks]),
        // no one kind reaches the count
        region("r:mixed", [...n("desk", FOLD_ALIKE - 1, "c"), ...n("device", FOLD_ALIKE - 1, "c")]),
        // network gear keeps the room open, however many desks
        region("r:server", [...n("desk", FOLD_ALIKE + 2, "d"), ...n("switch", 1, "d")]),
        // a rack inside keeps the room open: drawn with a height, or a region of its own
        region("r:racked", n("desk", FOLD_ALIKE + 1, "i"), [
          {
            ...region("r:elev", n("device", 2, "i")),
            elevation: {} as NonNullable<TreeRegion["elevation"]>,
          },
        ]),
        region("r:racked2", n("desk", FOLD_ALIKE + 1, "j"), [
          { ...region("r:rack:j", n("device", 2, "j")), id: "rack:j" },
        ]),
        // machines are not a crowd
        region("r:hosts", n("vm", FOLD_ALIKE + 3, "e")),
        // a group and a rack given a height never fold so
        region("g:parent", n("desk", FOLD_ALIKE + 1, "f"), [], "group"),
        {
          ...region("r:rack", n("device", FOLD_ALIKE + 1, "g")),
          elevation: {} as NonNullable<TreeRegion["elevation"]>,
        },
      ],
      unplaced: [region("u:desk", n("desk", FOLD_ALIKE + 5, "h"), [], "unplaced")],
      ambiguous: [],
    },
  ];

  it("names the rooms where a kind drawn as a component or a person reaches the count, with no gear", () => {
    expect([...crowdedRegions(trees, kindOf)]).toEqual([hiddenRegion("f", "r:desks")]);
    // the count is the rule's: one fewer folds the mixed room too, never the rest
    expect([...crowdedRegions(trees, kindOf, FOLD_ALIKE - 1)].sort()).toEqual(
      [hiddenRegion("f", "r:desks"), hiddenRegion("f", "r:mixed")].sort(),
    );
    // a node the model does not know counts for nothing
    expect([...crowdedRegions(trees, () => undefined)]).toEqual([]);
  });

  it("folds the inventory's room of desks, and nothing in B13's estate, whose rooms hold racks", () => {
    const named = (m: FloorModel) => {
      const kinds = new Map(m.nodes.map((x) => [x.id, x.kind]));
      return [...crowdedRegions(groupTree(m), (id) => kinds.get(id))];
    };
    expect(named(inventory())).toEqual([hiddenRegion("layer:physical", "r:room:open-plan")]);
    expect(named(parseModel(scaleEstate()))).toEqual([]);
  });

  it("folds what it is given whatever the grid, and leaves the room around it open", () => {
    const big = { w: 1000, d: 1000 };
    const near = flat((HIT / LEAF_PITCH) * 4);
    const free = collapseFloors(
      trees,
      () => big,
      near,
      HIT,
      () => undefined,
    );
    expect(free.regions.size).toBe(0);
    const c = collapseFloors(
      trees,
      () => big,
      near,
      HIT,
      () => undefined,
      clearance(HIT),
      crowdedRegions(trees, kindOf),
    );
    expect([...c.regions.values()].map((x) => [x.key, x.count])).toEqual([
      ["r:desks", FOLD_ALIKE + 1],
    ]);
    for (const m of desks.members) expect(c.hidden.get(m)).toBe(collapsedEnd("f", "r:desks"));
    expect(c.hidden.has("desk:b0")).toBe(false);
  });
});

describe("what a collapse draws", () => {
  const m = inventory();
  const trees = groupTree(m);
  const scene = sceneFor(m, trees);
  const c = collapseAt(m, flat((clearance(HIT) / LEAF_PITCH) * 0.9));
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
      // a region's x and z are its corner: the centre is half its size in
      // (this pinned the corner until 2026-12-07, against the test's own name)
      expect([at.floor, at.base[0], at.base[2]]).toEqual([r.floor, r.x + r.w / 2, r.z + r.d / 2]);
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

describe("which elements a collapse folds", () => {
  it("a region's own node and what it hides; never a group's parent or a kind", () => {
    const at = (key: string, id: string, role: Collapsed["role"]): [string, Collapsed] => {
      const end = collapsedEnd("f", key);
      return [end, { floor: "f", key, id, role, end, count: 2 }];
    };
    const regions = new Map([
      at("r:room", "room", "region"),
      at("g:host", "host", "group"),
      at("u:vlan", "vlan", "unplaced"),
    ]);
    const c: Collapse = { regions, hidden: new Map([["vm:1", collapsedEnd("f", "g:host")]]) };
    expect(isFolded(c, "room")).toBe(true);
    expect(isFolded(c, "vm:1")).toBe(true);
    expect(isFolded(c, "host")).toBe(false);
    expect(isFolded(c, "vlan")).toBe(false);
    expect(isFolded(c, "nope")).toBe(false);
  });

  it("for what the reader sees: any appearance shown wins, then a chip of its own, then hidden", () => {
    const end = (floor: string, key: string) => collapsedEnd(floor, key);
    const x = (floor: string, key: string, id: string, role: Collapsed["role"]) => ({
      floor,
      key,
      id,
      role,
      end: end(floor, key),
      count: 2,
    });
    // phys: room "cpd" is a chip holding rack "r1"'s node and room "lab"'s region;
    // dl: rack r1's group is open; app: host h's group is a chip
    const c: Collapse = {
      regions: new Map([
        [end("phys", "r:cpd"), x("phys", "r:cpd", "cpd", "region")],
        [end("app", "g:h"), x("app", "g:h", "h", "group")],
        [end("dl", "u:vlan"), x("dl", "u:vlan", "vlan", "unplaced")],
      ]),
      hidden: new Map([
        ["r1", end("phys", "r:cpd")],
        [hiddenRegion("phys", "r:lab"), end("phys", "r:cpd")],
        [hiddenRegion("app", "g:cpd"), end("app", "g:h")],
        ["vlan", end("phys", "r:cpd")],
      ]),
    };
    const node = (floor: string) => ({ floor });
    const region = (floor: string, key: string, role: Collapsed["role"]) => ({ floor, key, role });
    // the rack: its node hidden, its group open on another floor
    const r1 = [node("phys"), region("dl", "g:r1", "group")];
    expect(foldSeen(c, "r1", r1)).toBe(false);
    expect(foldSeen(c, "r1", r1.slice(0, 1))).toBe("inside");
    expect(foldSeen(c, "r1", r1.slice(1))).toBe(false);
    // the room drawn as a chip; with its group shown elsewhere, it is shown
    expect(foldSeen(c, "cpd", [region("phys", "r:cpd", "region")])).toBe("self");
    expect(
      foldSeen(c, "cpd", [region("phys", "r:cpd", "region"), region("dl", "g:cpd", "group")]),
    ).toBe(false);
    // a chip and a hidden appearance: the chip is what the reader sees
    expect(foldSeen(c, "cpd", [region("phys", "r:cpd", "region"), node("phys")])).toBe(false);
    // a chip and an appearance hidden elsewhere: the chip is what shows
    expect(
      foldSeen(c, "cpd", [region("app", "g:cpd", "group"), region("phys", "r:cpd", "region")]),
    ).toBe("self");
    // a region hidden inside another, and a group's chip, which names the id: shown
    expect(foldSeen(c, "lab", [region("phys", "r:lab", "region")])).toBe("inside");
    expect(foldSeen(c, "h", [region("app", "g:h", "group")])).toBe(false);
    // a bucket names a kind; nothing drawn is nothing folded
    expect(foldSeen(c, "vlan", [region("dl", "u:vlan", "unplaced")])).toBe(false);
    expect(foldSeen(c, "vlan", [node("phys"), region("dl", "u:vlan", "unplaced")])).toBe("inside");
    expect(foldSeen(c, "nope", [])).toBe(false);
  });
});

describe("links merged at a collapsed region", () => {
  it("add their ports, stay dashed only if every one is logical, and are selected if any is", () => {
    const end = collapsedEnd("f", "r:room");
    const c: Collapse = {
      regions: new Map([
        [end, { floor: "f", key: "r:room", id: "room", role: "region", end, count: 3 }],
      ]),
      hidden: new Map([
        ["a", end],
        ["b", end],
        ["c", end],
      ]),
    };
    const link = (to: string, more: Partial<DrawnLink>): DrawnLink => ({
      from: "sw",
      to,
      rel: "cabled",
      sameFloor: true,
      style: "rest",
      ports: 1,
      logical: true,
      ...more,
    });
    const floorOf = (id: string) => (id === "sw" ? "f" : undefined);
    const all = [link("a", {}), link("b", { ports: 2 }), link("c", {}), link("a", { from: "b" })];
    // every one logical and at rest: dashed, at rest; the link inside the room is not drawn
    expect(collapsedLinks(all, c, floorOf)).toEqual([
      { ...link(end, {}), ports: 4, sameFloor: true },
    ]);
    // one typed or cabled link makes it solid, wherever it comes in the list
    const solid = collapsedLinks([link("a", {}), link("c", { logical: false })], c, floorOf);
    expect(solid.map((l) => l.logical)).toEqual([false]);
    const first = collapsedLinks([link("a", { logical: false }), link("c", {})], c, floorOf);
    expect(first.map((l) => l.logical)).toEqual([false]);
    // one selected link selects it, wherever it comes
    const sel = collapsedLinks([link("a", {}), link("c", { style: "selected" })], c, floorOf);
    expect(sel.map((l) => l.style)).toEqual(["selected"]);
    // the input is not changed
    expect(all[0]!.to).toBe("a");
  });
});
