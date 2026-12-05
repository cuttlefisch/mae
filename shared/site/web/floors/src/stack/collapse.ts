// SPDX-License-Identifier: GPL-3.0-or-later
// A region too small on screen collapses to a count (ADR-122 Amendment 4,
// B11). Pure: a floor's group tree, each region's size and the camera's
// screen map in; the regions drawn as one node out, and what each stands for.
//
// - A leaf grid is too small to click when a click at a leaf's centre can
//   land on a neighbour: the targets are HIT px squares, so that is when a
//   neighbouring leaf (across, down or diagonal, one LEAF_PITCH away) sits
//   less than HIT/2 px off on both screen axes. Only the neighbours a grid
//   has count: one leaf has none, and a single row (up to LEAF_COLUMNS) has
//   only those across. With the orthographic camera that depends on the
//   camera and the grid's size only.
//   PROVISIONAL: B13's check fixes the threshold; this is the browser test's
//   invariant (a click at any visible target's centre lands on it), kept as
//   the view zooms out.
// - A region is open when its leaves are clickable and each region inside it
//   is open or, collapsed, is big enough on screen to hold one target (HIT px
//   both ways). Otherwise it collapses. Only the outermost collapsed region
//   is drawn; what is inside it is hidden and stands for it.
// - A rack the model gives a height keeps B9's rule (#1163) and never
//   collapses; a region holding one collapses if the rack is too small to
//   hold a target. An unplaced bucket names a kind, not a place, and never
//   collapses; a region inside one still can.
//
// Semantic zoom, never a filter: nothing leaves the model or the selection.
// The mount draws a collapsed region as its outline and one labelled target
// with the count, ends at its centre every link of what it hides, and lights
// it when anything it hides is lit.

import { slabTop } from "./batches";
import type { DrawnLink, P3, Role, Scene, SceneRegion, SlabRect } from "./contract";
import { pairKey } from "./counts";
import type { FloorTree, TreeRegion } from "./group-tree";
import { LEAF_COLUMNS, LEAF_PITCH } from "./pack";

/** A point or offset on screen, in CSS px. */
export interface ScreenVec {
  x: number;
  y: number;
}

/** A collapsed region. */
export interface Collapsed {
  floor: string;
  /** The tree key ("r:…" or "g:…"). */
  key: string;
  /** The region's node id: a region's own, or a group's parent's. */
  id: string;
  /** The id its hidden contents' links end at (`collapsedEnd`). */
  end: string;
  /** The map nodes it hides on its floor: leaves and the regions inside it. */
  count: number;
}

/** What a camera collapses. */
export interface Collapse {
  /** By `collapsedEnd(floor, key)`, in floor and tree order. */
  regions: Map<string, Collapsed>;
  /** Every hidden node id, and every hidden region's tree key on its floor, to its region's `end`. */
  hidden: Map<string, string>;
}

/** The internal id a collapsed region's links end at: never a node id (it starts with NUL). */
export function collapsedEnd(floor: string, key: string): string {
  return `\u0000${floor}\u0000${key}`;
}

/** The key `Collapse.hidden` holds a hidden region under. */
export function hiddenRegion(floor: string, key: string): string {
  return `${floor}\u0000${key}`;
}

/** Whether two targets `v` px apart can be told apart by a click at either's centre. */
export function apart(v: ScreenVec, hit: number): boolean {
  return Math.max(Math.abs(v.x), Math.abs(v.y)) >= hit / 2;
}

/**
 * Whether the neighbours in a grid of `n` leaves are apart on screen: none
 * for one leaf, those across for one row, and across, down and both
 * diagonals for more.
 */
export function leavesClickable(screen: (v: P3) => ScreenVec, hit: number, n: number): boolean {
  const p = LEAF_PITCH;
  const steps: P3[] =
    n <= 1
      ? []
      : n <= LEAF_COLUMNS
        ? [[p, 0, 0]]
        : [
            [p, 0, 0],
            [0, 0, p],
            [p, 0, p],
            [p, 0, -p],
          ];
  return steps.every((s) => apart(screen(s), hit));
}

/** Whether a w by d rectangle's screen box holds a whole target. */
export function holdsTarget(
  size: { w: number; d: number },
  screen: (v: P3) => ScreenVec,
  hit: number,
): boolean {
  const a = screen([size.w, 0, 0]);
  const b = screen([0, 0, size.d]);
  return Math.abs(a.x) + Math.abs(b.x) >= hit && Math.abs(a.y) + Math.abs(b.y) >= hit;
}

/**
 * The regions a camera collapses, per floor (B11). `size` gives a region's
 * rectangle by floor and tree key (the scene's regions); `screen` maps a
 * world offset to a screen offset (linear with the orthographic camera).
 */
export function collapseFloors(
  trees: readonly FloorTree[],
  size: (floor: string, key: string) => { w: number; d: number } | undefined,
  screen: (v: P3) => ScreenVec,
  hit: number,
): Collapse {
  const leaves = (n: number) => leavesClickable(screen, hit, n);
  const regions = new Map<string, Collapsed>();
  const hidden = new Map<string, string>();
  for (const t of trees) {
    const holds = (r: TreeRegion) => {
      const s = size(t.floor, r.key);
      return s !== undefined && holdsTarget(s, screen, hit);
    };
    const memo = new Map<string, boolean>();
    const open = (r: TreeRegion): boolean => {
      const known = memo.get(r.key);
      if (known !== undefined) return known;
      const ok =
        (r.elevation !== undefined || leaves(r.members.length)) &&
        r.children.every((c) => (c.elevation ? holds(c) : open(c) || holds(c)));
      memo.set(r.key, ok);
      return ok;
    };
    const hide = (r: TreeRegion, end: string): number => {
      let n = 0;
      for (const m of r.members) {
        hidden.set(m, end);
        n++;
      }
      // a region's children are regions (only a floor's top level holds groups)
      for (const c of r.children) {
        hidden.set(hiddenRegion(t.floor, c.key), end);
        hidden.set(c.id, end);
        n += 1 + hide(c, end);
      }
      return n;
    };
    const walk = (r: TreeRegion) => {
      if (r.role !== "unplaced" && r.elevation === undefined && !open(r)) {
        const end = collapsedEnd(t.floor, r.key);
        regions.set(end, { floor: t.floor, key: r.key, id: r.id, end, count: hide(r, end) });
        return;
      }
      r.children.forEach(walk);
    };
    [...t.regions, ...t.unplaced].forEach(walk);
  }
  return { regions, hidden };
}

/** No region collapsed. */
export const NOTHING_COLLAPSED: Collapse = { regions: new Map(), hidden: new Map() };

/** Whether two collapses hide the same regions (the scene need not be rebuilt). */
export function sameCollapse(a: Collapse, b: Collapse): boolean {
  if (a.regions.size !== b.regions.size) return false;
  for (const k of a.regions.keys()) if (!b.regions.has(k)) return false;
  return true;
}

const inside = (r: SlabRect, o: SlabRect) =>
  r.floor === o.floor &&
  r.x - r.w / 2 >= o.x - o.w / 2 - 1e-9 &&
  r.x + r.w / 2 <= o.x + o.w / 2 + 1e-9 &&
  r.z - r.d / 2 >= o.z - o.d / 2 - 1e-9 &&
  r.z + r.d / 2 <= o.z + o.d / 2 + 1e-9;

/**
 * The scene a collapse draws: what it hides removed (nodes, regions, and the
 * rack columns and marks inside a collapsed region), and each collapsed
 * region's centre added as the end of the links it now stands for.
 */
export function collapsedScene(scene: Scene, c: Collapse): Scene {
  if (c.regions.size === 0) return scene;
  const hiddenKey = (r: SceneRegion) => c.hidden.has(hiddenRegion(r.floor, r.key));
  const outer = scene.regions.filter((r) => c.regions.has(collapsedEnd(r.floor, r.key)));
  const under = (x: SlabRect) => outer.some((o) => inside(x, o));
  const regionEnds = new Map(scene.regionEnds);
  const floorY = new Map(scene.floors.map((f) => [f.id, f.y]));
  for (const o of outer)
    regionEnds.set(collapsedEnd(o.floor, o.key), {
      floor: o.floor,
      base: [o.x, slabTop(floorY.get(o.floor) ?? 0), o.z],
    });
  return {
    ...scene,
    nodes: scene.nodes.filter((n) => !c.hidden.has(n.id)),
    regions: scene.regions.filter((r) => !hiddenKey(r)),
    regionEnds,
    rackColumns: scene.rackColumns.filter((x) => !under(x)),
    rackRows: scene.rackRows.filter((x) => !under(x)),
  };
}

/**
 * The links a collapse draws: an end it hides moves to its region's centre;
 * a link both of whose ends land in one region is not drawn; links that now
 * join the same two ends are one, merged as lit.ts merges a pair (ports add,
 * dashed only if every one is logical, selected if any is).
 */
export function collapsedLinks(
  links: readonly DrawnLink[],
  c: Collapse,
  floorOf: (id: string) => string | undefined,
): DrawnLink[] {
  if (c.regions.size === 0) return [...links];
  const endOf = (id: string) => c.hidden.get(id) ?? id;
  const floor = (id: string) => c.regions.get(id)?.floor ?? floorOf(id);
  const byKey = new Map<string, DrawnLink>();
  for (const l of links) {
    const [from, to] = [endOf(l.from), endOf(l.to)];
    if (from === to) continue;
    const key = pairKey(from, to);
    const had = byKey.get(key);
    if (had) {
      if (l.style === "selected") had.style = "selected";
      had.ports = (had.ports ?? 0) + (l.ports ?? 0);
      had.logical = had.logical === true && l.logical === true;
      continue;
    }
    const fa = floor(from);
    byKey.set(key, { ...l, from, to, sameFloor: fa !== undefined && fa === floor(to) });
  }
  return [...byKey.values()];
}

const STRENGTH: Record<Role, number> = { filtered: 0, faded: 1, rest: 2, tied: 3, selected: 4 };

/**
 * What lights each collapsed region (B11: semantic zoom, never a filter): the
 * strongest of "selected" and "tied" among what it hides, by its end.
 */
export function litCollapsed(c: Collapse, roles: ReadonlyMap<string, Role>): Map<string, Role> {
  const out = new Map<string, Role>();
  for (const [id, end] of c.hidden) {
    const role = roles.get(id);
    if (role !== "selected" && role !== "tied") continue;
    const had = out.get(end);
    if (!had || STRENGTH[role] > STRENGTH[had]) out.set(end, role);
  }
  return out;
}
