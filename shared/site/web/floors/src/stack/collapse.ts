// SPDX-License-Identifier: GPL-3.0-or-later
// A region too small on screen collapses to a count (ADR-122 Amendment 4,
// B11). Pure: a floor's group tree, each region's size and the camera's
// screen map in; the regions drawn as one node out, and what each stands for.
//
// - A leaf grid is too small to click when a click at a leaf's centre can
//   land on a neighbour: the targets are HIT px squares, so that is when a
//   neighbouring leaf (across, down or diagonal, one LEAF_PITCH away) sits
//   less than HIT/2 px, plus a pixel a browser may snap (SNAP_PX), off on
//   both screen axes. Only the neighbours a grid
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
// - Across grids the same holds: two leaves still drawn on one floor whose
//   targets are that close on both axes collapse the innermost
//   region of each, until none are (a region's only leaf has no neighbour in
//   its grid, yet stands a header's width from the next region's). Another
//   floor's target may be in front, by design, so floors are not compared.
// - A rack the model gives a height keeps B9's rule (#1163) and never
//   collapses; a region holding one collapses if the rack is too small to
//   hold a target. An unplaced bucket collapses like a region: it names a
//   kind, not a place, but its leaves are packed the same and would overlap
//   the same (the browser test found them covering each other zoomed out).
//
// - At Home and further out, a placed region (a room, never a group, an
//   unplaced bucket or a rack given a height) holding FOLD_ALIKE or more
//   leaves of one kind drawn as a component or a person (a desk, a device,
//   a person), and no network or physical gear (a rack, a switch, a rack's
//   elevation), is folded whatever its grid
//   (`crowdedRegions`): a room of desks reads as "Room · 12" rather than a
//   field of desk names, while a server room, a switch stack or a
//   hypervisor's VMs stay as they are. Zooming in past Home opens it, so
//   zooming in still only shows more.
//
// Semantic zoom, never a filter: nothing leaves the model or the selection.
// The mount draws a collapsed region as its outline and one labelled target
// with the count, ends at its centre every link of what it hides, and lights
// it when anything it hides is lit.

import { rectCentre, slabTop } from "./batches";
import {
  shapeOf,
  type DrawnLink,
  type P3,
  type Role,
  type Scene,
  type SceneRegion,
  type ShapeName,
  type SlabRect,
} from "./contract";
import { pairKey } from "./counts";
import type { FloorTree, RegionRole, TreeRegion } from "./group-tree";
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
  /** The region's node id: a region's own, or a group's parent's; an unplaced bucket's kind. */
  id: string;
  role: RegionRole;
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

/**
 * Room for a browser snapping a box to whole pixels when it hit-tests, in CSS
 * px: Chromium sent a click 0.58 px outside a target's box to that target.
 */
export const SNAP_PX = 1;

/** How far apart, on one screen axis, two targets' centres must be for a click at either's centre to land on it. */
export function clearance(hit: number): number {
  return hit / 2 + SNAP_PX;
}

/**
 * Whether two targets `v` px apart can be told apart by a click at either's
 * centre: `clear` px apart on one axis (default `clearance(hit)`; B13 tries others).
 */
export function apart(v: ScreenVec, hit: number, clear = clearance(hit)): boolean {
  return Math.max(Math.abs(v.x), Math.abs(v.y)) >= clear;
}

/**
 * Whether the neighbours in a grid of `n` leaves are apart on screen: none
 * for one leaf, those across for one row, and across, down and both
 * diagonals for more.
 */
export function leavesClickable(
  screen: (v: P3) => ScreenVec,
  hit: number,
  n: number,
  clear = clearance(hit),
): boolean {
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
  return steps.every((s) => apart(screen(s), hit, clear));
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

/** No region folded whatever its grid. */
const NONE_FOLDED: ReadonlySet<string> = new Set();

/** How many leaves of one kind a placed region holds before Home folds it. */
export const FOLD_ALIKE = 4;

/** The shapes a crowd is made of: furniture, endpoints and people. */
const CROWD: ReadonlySet<ShapeName> = new Set(["component", "person"]);

/**
 * The placed regions Home folds, as `hiddenRegion(floor, key)`, at any depth:
 * `min` or more of their own leaves share a kind drawn as a component or a
 * person, and they hold no network or physical gear: no leaf drawn as a
 * rack, and no rack among the regions directly inside them. A group (named after a parent on another floor), an unplaced bucket
 * (one kind by construction) and a rack given a height (B9) never fold so.
 */
export function crowdedRegions(
  trees: readonly FloorTree[],
  kindOf: (id: string) => string | undefined,
  min = FOLD_ALIKE,
): Set<string> {
  const out = new Set<string>();
  const visit = (floor: string, r: TreeRegion) => {
    if (r.role === "region" && r.elevation === undefined) {
      const per = new Map<string, number>();
      let gear = false;
      for (const m of r.members) {
        const k = kindOf(m);
        if (k === undefined) continue;
        const shape = shapeOf(k);
        if (shape === "rack") gear = true;
        if (CROWD.has(shape)) per.set(k, (per.get(k) ?? 0) + 1);
      }
      // a rack inside it, drawn with a height or as a region of its own
      for (const c of r.children)
        if (c.elevation !== undefined || shapeOf(kindOf(c.id) ?? "") === "rack") gear = true;
      if (!gear && [...per.values()].some((n) => n >= min)) out.add(hiddenRegion(floor, r.key));
    }
    r.children.forEach((c) => visit(floor, c));
  };
  for (const t of trees) t.regions.forEach((r) => visit(t.floor, r));
  return out;
}

/**
 * The regions a camera collapses, per floor (B11). `size` gives a region's
 * rectangle by floor and tree key (the scene's regions); `screen` maps a
 * world offset to a screen offset (linear with the orthographic camera);
 * `centre` gives a leaf's target centre in the world (a rack's items, drawn
 * as blocks, are not asked); `fold` names regions, as `hiddenRegion(floor,
 * key)`, collapsed whatever their grids (`crowdedRegions`, at Home and out).
 */
export function collapseFloors(
  trees: readonly FloorTree[],
  size: (floor: string, key: string) => { w: number; d: number } | undefined,
  screen: (v: P3) => ScreenVec,
  hit: number,
  centre: (id: string) => P3 | undefined,
  clear = clearance(hit),
  fold: ReadonlySet<string> = NONE_FOLDED,
): Collapse {
  const regions = new Map<string, Collapsed>();
  const hidden = new Map<string, string>();
  for (const t of trees) {
    // collapse what is folded and what the grids need, then what still
    // collides, until nothing does
    const forced = new Set<string>();
    const walkFold = (r: TreeRegion) => {
      if (fold.has(hiddenRegion(t.floor, r.key))) forced.add(r.key);
      r.children.forEach(walkFold);
    };
    t.regions.forEach(walkFold);
    for (;;) {
      const once = collapseFloor(t, forced, size, screen, hit, clear);
      const more = colliding(t, once, screen, clear, centre).filter((k) => !forced.has(k));
      if (more.length === 0) {
        for (const [k, v] of once.regions) regions.set(k, v);
        for (const [k, v] of once.hidden) hidden.set(k, v);
        break;
      }
      for (const k of more) forced.add(k);
    }
  }
  return { regions, hidden };
}

/** One floor's collapse, with the regions in `forced` closed whatever their grids. */
function collapseFloor(
  t: FloorTree,
  forced: ReadonlySet<string>,
  size: (floor: string, key: string) => { w: number; d: number } | undefined,
  screen: (v: P3) => ScreenVec,
  hit: number,
  clear: number,
): Collapse {
  const regions = new Map<string, Collapsed>();
  const hidden = new Map<string, string>();
  const holds = (r: TreeRegion) => {
    const s = size(t.floor, r.key);
    return s !== undefined && holdsTarget(s, screen, hit);
  };
  // SPIKE: a child that does not open stands as one chip at its centre; the
  // parent stays open while those chips are apart (aggregation, not culling).
  const centreOf = (r: TreeRegion): ScreenVec | undefined => {
    const s = size(t.floor, r.key) as { x?: number; z?: number } | undefined;
    if (s?.x === undefined || s.z === undefined) return undefined;
    return screen([s.x, 0, s.z]);
  };
  const chipsApart = (cs: readonly TreeRegion[]): boolean => {
    const at = cs.map(centreOf);
    for (let i = 0; i < at.length; i++) {
      const a = at[i];
      if (!a) return false;
      for (let j = i + 1; j < at.length; j++) {
        const b = at[j];
        if (!b || !apart({ x: a.x - b.x, y: a.y - b.y }, hit, clear)) return false;
      }
    }
    return true;
  };
  const glyph = (r: TreeRegion) => r.elevation !== undefined && !holds(r);
  const memo = new Map<string, boolean>();
  const open = (r: TreeRegion): boolean => {
    const known = memo.get(r.key);
    if (known !== undefined) return known;
    const shut = r.children.filter((c) => (c.elevation ? glyph(c) : !(open(c) || holds(c))));
    const ok =
      !forced.has(r.key) &&
      (r.elevation !== undefined || leavesClickable(screen, hit, r.members.length, clear)) &&
      chipsApart(shut);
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
    if (r.elevation === undefined ? !open(r) : glyph(r)) {
      const end = collapsedEnd(t.floor, r.key);
      const count = hide(r, end);
      regions.set(end, { floor: t.floor, key: r.key, id: r.id, role: r.role, end, count });
      return;
    }
    r.children.forEach(walk);
  };
  [...t.regions, ...t.unplaced].forEach(walk);
  return { regions, hidden };
}

/**
 * The innermost regions of the leaves still drawn on a floor whose targets
 * are less than `clear` px apart on both screen axes (a click at one's centre
 * could land on the other), by tree key, in tree order.
 */
function colliding(
  t: FloorTree,
  c: Collapse,
  screen: (v: P3) => ScreenVec,
  clear: number,
  centre: (id: string) => P3 | undefined,
): string[] {
  const half = clear;
  const cells = new Map<string, { x: number; y: number; region: string }[]>();
  const out = new Set<string>();
  const cell = (x: number, y: number) => `${Math.floor(x / half)} ${Math.floor(y / half)}`;
  const visit = (r: TreeRegion) => {
    if (c.regions.has(collapsedEnd(t.floor, r.key))) return;
    // a rack's items are blocks with their own rule (B9); its regions are not
    if (r.elevation === undefined)
      for (const m of r.members) {
        const w = centre(m);
        if (!w) continue;
        const { x, y } = screen(w);
        const [cx, cy] = [Math.floor(x / half), Math.floor(y / half)];
        for (let i = -1; i <= 1; i++)
          for (let j = -1; j <= 1; j++)
            for (const o of cells.get(`${cx + i} ${cy + j}`) ?? [])
              if (Math.abs(o.x - x) < half && Math.abs(o.y - y) < half) {
                out.add(o.region);
                out.add(r.key);
              }
        const k = cell(x, y);
        cells.set(k, [...(cells.get(k) ?? []), { x, y, region: r.key }]);
      }
    r.children.forEach(visit);
  };
  [...t.regions, ...t.unplaced].forEach(visit);
  return [...out];
}

/**
 * Whether an element is drawn as a collapsed region or hidden in one. Only a
 * region's own node is the region: a group is named after a parent drawn
 * elsewhere, and an unplaced bucket after a kind.
 */
export function isFolded(c: Collapse, id: string): boolean {
  if (c.hidden.has(id)) return true;
  for (const x of c.regions.values()) if (x.role === "region" && x.id === id) return true;
  return false;
}

/** One place an id is drawn: its node on its floor, or a region named after it (`key`). */
export interface Appearance {
  floor: string;
  key?: string;
  role?: RegionRole;
}

/**
 * How a collapse folds an id, for what the reader can see of it. An id may be
 * drawn more than once: a rack's node on its floor, and its group (B3) on
 * another. Each appearance is hidden in a collapsed region ("inside"), a
 * region of its own drawn as a chip ("self"), or shown: a node, an open
 * region, or a group's chip, which names the id and opens on double-click.
 * Any appearance shown gives false; else a chip gives "self"; else "inside".
 * No appearance gives false. An unplaced bucket names a kind, never an id.
 */
export function foldSeen(
  c: Collapse,
  id: string,
  seen: readonly Appearance[],
): "self" | "inside" | false {
  let self = false;
  let inside = false;
  for (const a of seen) {
    if (a.role === "unplaced") continue;
    if (a.key === undefined) {
      if (c.hidden.has(id)) inside = true;
      else return false;
    } else if (c.hidden.has(hiddenRegion(a.floor, a.key))) inside = true;
    else if (a.role === "region" && c.regions.has(collapsedEnd(a.floor, a.key))) self = true;
    else return false;
  }
  return self ? "self" : inside ? "inside" : false;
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
  for (const o of outer) {
    const [x, z] = rectCentre(o);
    regionEnds.set(collapsedEnd(o.floor, o.key), {
      floor: o.floor,
      base: [x, slabTop(floorY.get(o.floor) ?? 0), z],
    });
  }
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
